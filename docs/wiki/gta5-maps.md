# Add a GTA 5 map mod to GTA 6

Put the place from a GTA V map mod, such as a garage or a house, at a spot you pick in GTA VI. The game's own places stay as they are. This is early, so check [what to expect](#what-to-expect) first.

Don't want to type commands? [The window](gta5-window.md#maps) can do it with one button, but it refuses most downloaded maps in this version. Since 0.12.0.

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

- **A map mod that places its own models.** It has the files in the table below, or an `.rpf` with them inside.
- **The version for GTA V Legacy.** Models made for GTA V Enhanced don't work.
- **About 40 MB of free space** on the drive with your mods folder for a small map. The game files that vicerpf copies for it are 35 MB. The rest is the map itself.
- **No other converted map in the game.** Only one can be in at a time. If you copy a second one in, it replaces the first one's files. So [take the old one out](#take-it-out-again) first.

| File | What it is |
|---|---|
| `.ymap` | The map. It says what stands where. You need at least one. |
| `.ydr` | A model, such as a wall or a door. You need at least one, or a `.yft`. |
| `.yft` | A model that can break, such as a barrier. It stands still in GTA VI. |
| `.ytyp` | The list that describes the models and the rooms. |
| `.ytd` | The pictures on the models, called textures. |
| `.ybn` | The collision. That is what you stand on and bump into. |

These don't work this way:

- A mod with only an `.xml` file. vicerpf doesn't read those.
- A mod with only `.ydr` and `.ytyp` files. That is a prop, and nothing says where it stands. [Props from GTA V](gta5-props.md) has another way.
- Models in `.ydd` files. The rest of the map still converts, and the command names the ones it left out.

Look at the mod's license first. Many authors don't allow you to share a converted copy.

## 1. Put the mod's files in one folder

1. In File Explorer, make a new folder called `my-map` next to `vicerpf.exe`.
2. Double-click the mod you downloaded. Windows opens a `.zip`, and an up-to-date Windows 11 also opens a `.rar` or `.7z`. If yours doesn't, use [7-Zip](https://www.7-zip.org).
3. Copy the files of those six kinds to `my-map`. Folders inside it are fine.

If you only find an `.rpf`, the files are inside it. An `.rpf` is an archive, one file with many files in it. Open it with OpenIV, a program for GTA V mods. Take out every `.ymap`, `.ytyp`, `.ydr`, `.yft`, `.ytd` and `.ybn` and put them in `my-map`. Keep them as they are. A copy saved as `.xml` is not read.

Now go to the black window and check:

```bat
vicerpf gta5 ls my-map
```

You should see one line for each file, like these:

```
garage_door.ydr  resource version 165, virtual 147456 bytes, physical 0 bytes
garage_floor.ybn  resource version 43, virtual 8192 bytes, physical 0 bytes
garage.ymap  resource version 2, virtual 8192 bytes, physical 0 bytes
garage.ytd  resource version 13, virtual 8192 bytes, physical 4194304 bytes
garage.ytyp  resource version 2, virtual 32768 bytes, physical 0 bytes
```

Each `.ydr` has to say `resource version 165`, and each `.yft` 162. That is GTA V Legacy.

## 2. Pick a spot

You need three numbers: x, y and z. The first two say where on the map, and z is the height.

A menu called ViceMenu shows them. It comes with [ViceHook](https://github.com/0x000NULL/vicehook/wiki). Its installer asks which menu you want. Pick ViceMenu there. F4 opens it in the game.

1. Go to the spot in the game, in story mode. Stand where the middle of the map should be.
2. In ViceMenu, open **Misc** and turn on **Show position**. The top of the screen shows a line like `X -2436.0  Y -5771.0  Z 4.2`.
3. Write the three numbers down.
4. Open **Teleport**, then **Saved positions**, and pick **Save this position now**. Now you can get back here later.
5. Take about 1 off the z. The menu's height is about 1 m above your feet. So `4.2` becomes `3.2`.

A good spot is flat, empty and larger than the map. The game's trees and grass stay, also inside a house. Its buildings stay too. Keep off the roads. The game's traffic still drives there, and in one run a truck stood in the living room. A map over a road blocks that traffic. GTA VI's own cars and boats can also stand inside a map that is placed where they usually are. In two runs a boat stood in the kitchen.

## 3. Convert the map

Close the game. Pick a short name for the map. It can have 1 to 24 small letters, digits and `_`. Then run this with your own numbers:

```bat
vicerpf gta5 addon-map my-map --game "D:\Games\GTA6" --name my_place --at=-2436,-5771,3.2 -o my_place
```

- `--name` is your short name.
- `--at` is the spot: x, y and z with commas and no spaces. The middle of the map goes there, and its lowest point is at your z.
- `-o my_place` is the new folder it makes. The mod gets the same name.

Type `--at=` with the `=` as above. x and y can be negative, and this form works for every number.

It took under a second for a small garage. You should see something like this:

```
read 6 .ydrs, 1 .ybn, 1 .ymap, 1 .ytyp, 1 .ytd
my_place is in my_place: 14 new props, placed 42 times, 11 pictures, 1 collision file
  2 props with collision inside
  in GTA VI it goes from -2444.1,-5780.5,3.2 to -2427.9,-5761.5,9.7
  the point 828.1439,-1385.7759,25.118801 of the GTA V map is now at -2436,-5771,3.2, turned 0 degrees
  left out: 93 things of 52 models that are GTA V's own and not in the mod
  left out: 88 triangles of glass, decals and other see-through parts
...
Put it in the game with the game closed: vicerpf mod install "D:\Games\GTA6" "my_place\package"
```

Read these lines before you go on:

- **`in GTA VI it goes from ... to ...`** are two opposite corners of the map. This one is 16 m by 19 m, and 6.5 m high. Check that your spot has that much room.
- **`left out:`** is what won't be there. [Models that are GTA V's own](#models-that-are-gta-vs-own) is about the first line.
- **`the mod has no collision that fits, so you may fall through its floors`** means what it says. Look for a `.ybn` in the mod that you didn't copy. A line that starts with `WARNING:` also says where you could fall through.

### Turn it

Add `--turn` and the degrees. It turns anticlockwise, seen from above. Each run needs a new folder after `-o`:

```bat
vicerpf gta5 addon-map my-map --game "D:\Games\GTA6" --name my_place --at=-2436,-5771,3.2 --turn 90 -o my_place2
```

The mod gets the name of that folder. If you keep this one, type `my_place2` in place of `my_place` in all the steps below. Do the same with any other folder you keep.

### Leave a part out

Many mods bring changed copies of GTA V's own maps, with the ground of a whole block. You don't want all of that ground in GTA VI. Since 0.14.0, only the part within about 1 m of the mod's models goes in, and yards up to 2,500 square metres that have this ground on most sides. `--whole-ground` keeps all of it.

Some mods have ground to walk on but don't bring how it looks. Since 0.14.0, that ground gets a plain grey surface, so you see where you walk. Its edge is jagged and goes only 0.5 m down. Where the map stands higher than that, you can see under it.

To leave a changed copy out altogether, run it again with `--skip` and the name of the file, or of a folder in the mod:

```bat
vicerpf gta5 addon-map my-map --game "D:\Games\GTA6" --name my_place --at=-2436,-5771,3.2 --skip vanilla -o my_place3
```

You can give `--skip` more than once. When you skip a `.ybn`, you fall through the floor it was for.

### Models that are GTA V's own

Many map mods are built with walls, chairs and lamps that are already in GTA V. The mod only says where they stand. The models belong to GTA V, so the mod doesn't have them, and vicerpf doesn't either. They are left out, and a map can lose most of itself that way.

If you want them, take them from your own copy of GTA V:

1. The command prints them as numbers, such as `0x008BE856`. Those are made from the names. CodeWalker, a map viewer for GTA V, shows the names when you open the `.ymap`.
2. To check a name, run `vicerpf hash some_name`. The number after `joaat` has to be the same.
3. Make a new folder called `my-gta5` next to `my-map`, not inside it.
4. Export the model's `.ydr` from your GTA V to `my-gta5` with a tool such as OpenIV. Take its `.ytd`, `.ytyp` and `.ybn` too, and GTA V's `gtxd.meta` or `gtxd.ymt`. The `.ytyp` and gtxd files say which pictures and collision go with the model.
5. Run the command again with `--gta5` and a new `-o` folder:

   ```bat
   vicerpf gta5 addon-map my-map --gta5 my-gta5 --game "D:\Games\GTA6" --name my_place --at=-2436,-5771,3.2 -o my_place4
   ```

It only takes the files the map uses, so `my-gta5` can have more in it. The mod's own files come first. Then it prints what is still missing, so you can go again.

`--gta5` is new. Since 0.12.0. It hasn't been tried in the game yet. With an older vicerpf, put the files in `my-map`.

Those models are Rockstar's, not the mod author's and not yours. Keep a map with them in it for yourself.

## 4. Put it in the game

Close the game first. If another converted map is in, [take that out](#take-it-out-again) first. Only one can be in the game at a time.

```bat
vicerpf mod install "D:\Games\GTA6" my_place\package --mods "%LOCALAPPDATA%\larp\mods"
```

You should see a few warnings that say `no such texture, so it is added`. That is right for a new map. The last line is `installed my_place` and its place in the load order.

The map itself is in the folder `own`, beside `package`. The command puts it in your mods folder too, as `rpf\pack\v\v.rpf`. Keep the two folders together. vicerpf 0.17.1 and older put in only `package`. With those you also have to copy `my_place\own\rpf` into your mods folder.

It makes copies of two of the game's files in your mods folder, 35 MB together. Your game folder isn't changed.

## 5. See it in the game

1. Start the game and load your story mode save.
2. In ViceMenu, open **Teleport**, then **Saved positions**, and pick the position you saved.

If you didn't save it, open **Teleport**, **Places (the map's regions)**, **Go to coordinates (type x y z)**. Type whole numbers with spaces, such as `-2436 -5771 5`, then pick **Save** to go. It doesn't take a point or commas.

Since 0.14.0, `gta5 addon-map` prints numbers you can type there, in the line `to see it, go to`. They put you on open floor or ground of the map, or on its roof when nothing else is open. The line isn't there when the command finds no open spot. Since 0.17.1, a very large map gets a spot too, and it can be a roof. We haven't tried one of those in the game yet. In 0.17.0 and older a very large map has no line. The spot can be right next to a wall. We tried it with two houses, and both times the player stood outside, by the house.

If you end up under the floor or in a wall, use **Up 5 m** on the **Teleport** page. **No-clip** on the same page lets you fly around the map.

GTA VI's own light doesn't reach into an interior. Since 0.12.0, the command hangs ceiling lamps where the mod has a light right under the ceiling. Since 0.14.0, rooms that are still dark get some too. If a room is dark anyway, convert the map again with [`--lamp`](gta5-map-commands.md#lamps) and a point at its ceiling. Then only the lamps you give are hung, so give one for each room.

## Take it out again

Close the game and uninstall the mod:

```bat
vicerpf mod uninstall "D:\Games\GTA6" my_place --mods "%LOCALAPPDATA%\larp\mods"
```

The map goes out with it. If the folder `rpf\pack\v` is still in your mods folder, you copied it there yourself with an older vicerpf. Delete it. Leave the rest of `rpf` alone, your other mods are in it.

To move the map, take it out, convert it again with another `--at`, and put the new one in.

## When it doesn't work

| It says | What it means | What to do |
|---|---|---|
| `'vicerpf' is not recognized as an internal or external command` | The black window is in another folder. | Open it from the folder that has `vicerpf.exe`, as in [Get ready](#get-ready). |
| `it has no .ymap file, which says where the models stand` | The folder has no map in it. | Look for a `.ymap` in the mod. If it has none, it's a prop, not a map. |
| `it has no .ymap file. Take the files out of its .rpf or .oiv first, and give that folder` | The files are still in an archive. | [Take them out](#1-put-the-mods-files-in-one-folder). |
| `the maps place nothing that can be built` | Everything the map places is GTA V's own, or of a kind that doesn't convert. | See [Models that are GTA V's own](#models-that-are-gta-vs-own). |
| `is there already: give -o a new folder` | It never writes over a folder. | Use another name after `-o`, or delete the old folder. |
| `use 1 to 24 of a to z, 0 to 9 and _` | The `--name` has a capital, a space or a dash. | Pick another name. |
| `give three numbers with commas, none past 1000000: 1013.2,147.5,0.8` | `--at` isn't three numbers. | Type x, y and z with commas and no spaces. |
| `has no folder or file of that name` | `--skip` names something that isn't in the folder. | Type the name as File Explorer shows it, with its ending. |
| `game_scarlett_master.exe or eboot.bin not found in` | That isn't the game folder. | Give the folder that has the game's `.exe` in it. |
| `The system cannot find the path specified. (os error 3)` | There is no such folder. | Check the spelling, and that the black window is in the vicerpf folder. |

In the game:

| You see | What to do |
|---|---|
| The game stops when it starts | Get mod loader v0.2.6 or newer, as in [Get ready](#get-ready). One older than v0.2.6 can't open the map. |
| Nothing is there | Check that the map is in. `vicerpf mod list --mods "%LOCALAPPDATA%\larp\mods"` has to show the map, and `rpf\pack\v\v.rpf` has to be in the same mods folder. |
| You fall through the floor | The mod has no collision for it, or you left it out with `--skip`. Look for a line with `WARNING:` in what the command printed. |
| You walk through a wall or a door | The model has no collision that the game uses. The command names those models. |
| The ground is plain grey | The mod has the ground to walk on but doesn't bring how it looks. It's most likely with a mod that only changes the buildings. |
| Something is plain grey | Its picture isn't in the mod. The command names the picture. If it's GTA V's own, [export the `.ytd` that has it](#models-that-are-gta-vs-own). |
| A room is dark | Hang a lamp there with [`--lamp`](gta5-map-commands.md#lamps). |
| A lamp hangs where you don't want one | Convert it again with `--no-lamps`, or give the spots yourself with `--lamp`. |
| It floats, or it's in the ground | Convert it again with another z. |

[A mod doesn't work](mod-problems.md) has more.

## What to expect

A garage made with this command was in the game, under larp. The player stood on its floor, and it came and went by distance. A house was in too, and the lamps lit its rooms at night. In our last run, all of them were lit on the first visit. Your map can still go wrong in a way we haven't seen.

What will be different from the map in GTA V:

- Glass, decals, leaves, railings and other parts with holes are missing. A window is an open hole.
- The lamps are all the same white ceiling lamp. The mod's other lights are missing, so some rooms can be dark.
- Doors don't open. Sounds and water are missing too.
- GTA V's own models are missing, unless you exported them.
- The game's own ground, trees and grass are still there.

The limits are 100,000 placed props, 4,096 collision files and 512 MB of collision. With more, it stops and writes nothing.

## Next

- [Map and model commands](gta5-map-commands.md): all options, and the single steps for your own map package.
- [Props from GTA V](gta5-props.md): one model in the place of a prop the game has.
- [What converts from GTA V and what doesn't](from-gta5.md)
- [A mod doesn't work](mod-problems.md)
