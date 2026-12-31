# Car commands

How to use the commands that bring a GTA V car into GTA VI, with their options, limits and errors.

If you want one car in the game and nothing else, start with [Add a car](gta5-cars.md) or [Add a van or motorbike](gta5-bikes-vans.md). Those go step by step.

| Command | Use it for | Since |
|---|---|---|
| `vicerpf gta5 ls` | [To see what is in a mod](#gta5-ls) | 0.9.9 |
| `vicerpf gta5 addon` | [A new car, van or motorbike](#gta5-addon) | 0.10.0 |
| `vicerpf gta5 body` | [Only the body, on a car the game has](#gta5-body) | 0.10.0 |
| `vicerpf gta5 car` | [The car in Blender](#gta5-car) | 0.10.0 |
| `vicerpf gta5 handling` | [Only how it drives](#gta5-handling) | 0.9.9 |
| `vicerpf gta5 textures` | [Its textures](#gta5-textures) | 0.10.0 |
| `vicerpf car copy` | [One of the game's own cars again, under a new name](#car-copy) | 0.10.0 |

Type the commands in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how. The examples use larp and a game in `D:\Games\GTA6`. Put your own folders there.

Look at the mod's license first. Many authors don't allow you to share a converted copy.

The files have to be from GTA V Legacy. Each one has a resource version, a number for its layout, and `gta5 ls` shows it. Files from GTA V Enhanced have other numbers and stop with an error.

| File | What it is | Version |
|---|---|---|
| `.yft` | a car's model | 162 |
| `.ytd` | textures | 13 |
| `.ydr` | another model, like a prop | 165 |

All of these commands only read the game folder. Every one also takes these options:

| Option | Default | What it does |
|---|---|---|
| `--json` | off | Prints JSON, for scripts and other programs. |
| `--exe <file>` | the one in the game folder | The game's program file, where the keys to the archives are read. |
| `--names <file>` | `names.txt` in vicerpf's data folder | The [name list](names.md). The variable `VICERPF_NAMES` can point to another one. |
| `--layer <launcher>` | `victory` | `victory`, `larp`, `darner` or `vodka`. It picks the default mods folder. Of the commands here, only `gta5 addon` and `car copy` look in that folder. |
| `-h`, `--help` | | Prints the options. |

## gta5 ls

Lists every file in a GTA V mod with its kind and size. It doesn't need the game.

It takes one path. That can be a folder, an `.oiv` package, an `.rpf` archive that isn't encrypted, or a single file. It looks into archives that are inside others. Since 0.11.0 it also takes a `.zip`, and looks into packages inside others. It has no options of its own.

```bat
vicerpf gta5 ls my-car
```

```
stream/coolcar.yft  resource version 162, virtual 28573696 bytes, physical 0 bytes
stream/coolcar.ytd  resource version 13, virtual 24576 bytes, physical 115343360 bytes
data/handling.meta  file, 2838 bytes
data/vehicles.meta  file, 5551 bytes
```

| You see | It means |
|---|---|
| `resource version 162` | A model, texture or map file. The number is its version, see the table above. |
| `virtual` and `physical` | The two parts of the file, with their unpacked sizes. |
| `RPF7 archive` | An archive of GTA V. The files in it come next, with its name in front. |
| `package` | An `.oiv` or `.zip` inside the mod. |
| `file` | Anything else. A `.rar` or `.7z` is one of these, so unpack it yourself. |

For an `.oiv` you see where each file goes in GTA V, and then its place in the package:

```
update\x64\dlcpacks\my\dlc.rpf (content/my/dlc.rpf)  RPF7 archive
```

**It writes** nothing.

**Limits**

- One unpacked file can be 2 GB. Everything unpacked from archives in the mod can be 8 GB.
- Up to 16 archives and 4 packages inside each other.
- Up to 1,000,000 files and folders.
- A package's edits to text and XML files of GTA V aren't listed.

| Error | What to do |
|---|---|
| `an encrypted RPF7 archive (0x...), not read yet: take the files out with the tool you use for GTA V mods, and give the folder they are in` | Take the files out with OpenIV and list that folder. |
| `not an RPF7 archive` | The file is damaged, or it isn't from GTA V. |
| `warning: an archive in the mod can't be read and is left out` | The rest of the mod is listed. Take that archive's files out with OpenIV and list the folder. Since 0.12.0. |
| `assembly.xml names content/..., which the package does not have` | The package is incomplete. Download it again. |
| `The system cannot find the file specified. (os error 2)` | Check the name you typed. |

## gta5 addon

Makes a whole mod that adds an add-on car, van or motorbike to GTA VI as a new one. It converts the body and the handling, and builds the rest on one of the game's cars, the donor.

It's new in 0.10.0, with the banshee as the only donor that takes a converted body. Vans on the boxville and motorbikes on the double are new in 0.11.0. So are wheels and number plates at the car's own places.

It takes a folder. The files can be anywhere in it:

| File | Needed |
|---|---|
| `vehicles.meta` | Yes, unless the mod replaces a car. |
| `<model>.yft` | Yes, unless you use `--body`. |
| `<model>_hi.yft` | No. It has the most detailed level. |
| `handling.meta` | No. Without it the car drives like the donor. |

| Option | Default | What it does |
|---|---|---|
| `--to <car>` | needed | The donor: `banshee`, `feroci` for a car with four doors, `boxville` for a van, `double` for a motorbike. [Which cars you can build on](#which-cars-you-can-build-on) has more. |
| `--game <folder>` | needed | The game folder. |
| `-o`, `--out <folder>` | needed | The mod folder it makes. It has to be new or empty. |
| `--name <name>` | the car's model name | The new car's name, 1 to 15 of `a-z`, `0-9` and `_`. |
| `--shown <text>` | the new car's name | The name players see. It is set for English only. |
| `--colour <RRGGBB>` | the donor's | The body color as six hex digits, like `C81E1E`. A `#` in front is fine too. |
| `--car <model>` | the only one | Which car, when the folder has more than one. |
| `--body <folder>` | convert the `.yft` files | A folder with GTA VI models you made yourself: `mycar.zft`, `mycar_mid.zft` and `mycar_hi.zft`. `.vres` files work too. They can have the new name, the add-on's model name or the donor's name. |
| `--mods <folder>` | the one of `--layer` | The mods folder. It looks there for a mod that already has the new name. |

### A mod that replaces a car

A mod that puts its model in the place of one of GTA V's cars has `.yft` files and no `vehicles.meta`. Since 0.13.0, it becomes a new car, and no car of the game is replaced. We tried three in the game: a four-door car, a two-door car and a motorbike. All three drive.

- Only the body comes from the mod. The car drives, sounds and seats people like the donor, also when the mod has a `handling.meta`.
- It takes cars with four wheels and motorbikes. It stops at trucks with more than two axles, trailers and planes. A truck with two axles counts as a car, and we haven't tried one.
- The mod can't say if it is a van. Use `--to boxville` for one.
- The files are named after GTA V's car, so give yours a name with `--name` and `--shown`.
- A `dlc.rpf` in the folder stops it, because the whole car can be in there. Take its files out with OpenIV, and then move the `dlc.rpf` out of the folder. Any other `.rpf` is skipped, and the result names it.

### Example

```bat
vicerpf gta5 addon my-car --to banshee --name mycar --shown "My Car" --game "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods" -o mymod
```

```
mymod: mycar, from coolcar on banshee, shown as My Car, 18 files
carried over: 28 values of my-car\data\vehicles.meta
carried over: 13 values of my-car\data\handling.meta
body: my-car\stream\coolcar.yft, my-car\stream\coolcar_hi.yft
will look wrong: badges, decals and dials are missing, and all paint has one colour
will look wrong: these open around the donor's hinges, off by: bonnet 137.1 cm, boot 33.8 cm, door_dside_f 38.7 cm, door_pside_f 38.7 cm
...
left out:
  audioNameHash: stays banshee's
  fInitialDragCoeff: its unit in GTA VI isn't settled
  ...
Put it in the game with: vicerpf mod install "D:\Games\GTA6" "mymod"
```

`will look wrong` is about your car, so read those lines. `left out` names each value and part that stays the donor's.

Then check the folder and install it:

```bat
vicerpf mod check "D:\Games\GTA6" mymod
vicerpf mod install "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

The check ends with `18 files: 0 errors, 6 warnings`. The six say `no such entry, so it is added`. That is right for a new car.

### What it writes

| In the mod folder | What it is |
|---|---|
| `stream\mycar.zft`, `mycar_mid.zft`, `mycar_hi.zft` | The model from far, from the middle and from close by. |
| `packs.rpf\packs\base\data\vehicles\vehicle_metadata.rpf\mycar\` | Six data files of the car, each with a small `.like` file. |
| `packs.rpf\packs\base\data\vehicles\vehicle_metadata.rpf\vehiclecontent.zmt.patch.json` | Adds the car to the game's list. |
| `data.rpf\data\vehiclehandling.zmt.patch.json` | Its handling. |
| `data.rpf\data\lang\american_final.rpf\global.json` | The name players see. |
| `vicerpf-mod.json` | The mod's name and file list. |

Our test car, van and bike came to 45, 23 and 30 MB.

### What carries over

| Carries over | Stays the donor's, or is missing |
|---|---|
| the body: paint, trim, glass and lamps | badges, decals and dials (missing) |
| the places and sizes of a car's four wheels | the look of the wheels |
| the places of the number plates | textures |
| class, plate type, wheel type and most flags | collision, the shape the game uses when something hits the car |
| 13 handling values, the same as [`gta5 handling`](#gta5-handling) | sound and tuning parts |
| the color, if you give `--colour` | liveries and wraps (missing) |

### Limits

- You need [mod loader](mod-loader.md) v0.2.6 or newer. vicerpf 0.11.0 and newer get one that is new enough.
- The game has room for 23 more cars, 350 in all.
- Installing writes `data.rpf`, `common.rpf` and `script.rpf` again. Have about 2 GB free. When a mod or a game update changed the line in `common.rpf` that names the game's car lists, it writes `packs.rpf` again and says so. 0.16.0 and older always do that. It needs about 6 GB.
- One kind of material, like the paint, can have 65,000 triangles and 65,000 vertices in a level. When the paint has more, it uses a less detailed level. When no level fits, or it's the trim, glass or lamps, it makes that part with fewer triangles. The part gets a little rougher. What still doesn't fit is left out, so it can have holes. It says so each time.
- A `.yft` can be 256 MB. A `.meta` file that is broken or over 4 MB is skipped, and the command names it.
- Doors, hood and trunk open around the donor's hinges. The command prints how far off each one is.
- Doors the donor doesn't have stay shut. The banshee has no rear doors, and the feroci does.
- Extra parts that GTA V shows only on some cars are all there at once.
- Three of the GTA V cars we tested have clear windows, and their plates sit on the body, front and back. Their head lamps light the road at night, but dimmer than the banshee's. One van has no plate, and its windows have blue streaks.
- Tail lamps stay dark or glow weakly at night. Small red lights show instead. Turn signals, brake lights, reverse lights and how the windows break haven't been tested.
- On two of the cars we tested the driver's door doesn't open right. The door panel stays shut and the inner parts swing out.
- After a hit, a wheel or a number plate can jump. When it can, the command prints how far at most.
- With `--body`, the wheels and the number plates stay where your models have them.
- Three add-on cars and a van made this way have been driven in the game. That was under larp, with a test version of the mod loader.
- The paint is even on three of the GTA V cars we tested. Changing their color hasn't been tested with this version.

On a motorbike, these are different too:

- The bike is sized so that its wheels sit on the double's. Our test bike came out at 106%.
- The rider sits where the double's rider sits.
- How it leans, wheelies and stoppies stays the double's.
- The handlebars and the swingarm turn around the double's hinges. They were 6.5 and 7.0 cm off on our test bike.
- Two bikes have been driven in the game, made with this command. An earlier build of one stood on its nose the first time it was spawned. We don't know why, so it can still happen.

### Errors

| Error | What to do |
|---|---|
| `no vehicles.meta in it. If the car is a dlc.rpf, take its files out with OpenIV first and give that folder` | Do that. If the mod has no `vehicles.meta` at all, move the `dlc.rpf` out of the folder. See [a mod that replaces a car](#a-mod-that-replaces-a-car). |
| `... is no car with four wheels and no motorbike, and only these can be converted yet` | It's a truck with more than two axles, a trailer or a plane. Those don't work yet. Since 0.13.0. |
| `The directory name is invalid. (os error 267)` | You gave a file. Give the folder. |
| `no coolcar.yft in it, the car's model.` | Copy the `.yft` files to the folder too. |
| `... have the same name: move one of them out of the folder` | The mod has the car twice. Keep one version in the folder. |
| `... has 2 cars: name one with --car (coolcar, othercar)` | Add `--car` and a name from the list. |
| `... have different handling for coolcar: give the folder of one of them` | Give the folder of one version. |
| `it is a motorbike and banshee is not: give --to double` | Use `--to double`. |
| `double is a motorbike and this is a car: give --to a car` | Use `--to banshee`, `feroci` for a car with four doors, or `boxville` for a van. |
| `only cars (VEHICLE_TYPE_CAR) and motorbikes (VEHICLE_TYPE_BIKE) can be converted yet` | It's a boat, a plane or something else. It can't be converted. |
| `zion2 can't be the donor of a new car. These can: banshee, feroci and boxville, and double for a motorbike` | Pick one of those. |
| `"My-Car" can't be a car's name: use 1 to 15 of a-z, 0-9 and _` | Pick another `--name`. |
| `the game has a car named zion2: use another name` | Pick another `--name`. |
| `the installed mod mycar already uses the name mycar: use another name, or uninstall that mod first` | Do one of the two. |
| `"red" is not a colour: give six hex digits, red, green, blue (C81E1E)` | Give the digits. |
| `mymod already holds something: give -o a new folder, or empty that one yourself` | Do one of the two. |
| `... has no mycar.zft: the car needs its model at all three levels` | Put all three files in the `--body` folder. |
| `game_scarlett_master.exe or eboot.bin not found in ... or a folder above it` | Give `--game` the folder with `game_scarlett_master.exe` in it. |

## gta5 body

Puts the body of a GTA V car on a car GTA VI has. You get the three model files and nothing else.

Use it to put a GTA V car's body on one of the game's own cars, or to make models for a new car that you set up yourself. It's new in 0.10.0. The boxville and the double are donors since 0.11.0.

It takes the car's `.yft`. A car needs four wheels, on the bones `wheel_lf`, `wheel_rf`, `wheel_lr` and `wheel_rr`. A motorbike needs `wheel_lf` and `wheel_lr`.

| Option | Default | What it does |
|---|---|---|
| `--game <folder>` | needed | The game folder. |
| `-o`, `--out <folder>` | needed | The folder for the three files. |
| `--hi <file>` | none | The car's `_hi.yft`, with the most detailed level. |
| `--donor <car>` | see below | `banshee`, `zion2`, `feroci`, `boxville` or `double`. |
| `--name <name>` | the donor's name | Another name for the files, in small letters, digits and `_`. Without it they replace the donor. |

Without `--donor`, a motorbike goes on the double. A car with rear doors goes on the feroci. Any other car goes on the banshee or the zion2, whichever has the closer wheelbase. That is the distance between the front and the rear wheels. For a van you have to ask for the boxville.

### Example

To replace the banshee, write the files to its archive folder in a mod folder:

```bat
vicerpf gta5 body coolcar.yft --hi coolcar_hi.yft --donor banshee --game "D:\Games\GTA6" -o mymod\levels.rpf\levels\americas\vehicles\vehicles_cars_sport.rpf
```

```
donor: banshee (you asked for it)
size: 1.004 of the original, moved by 0.003, 0.005, -0.151
...\banshee_hi.zft  23319792 bytes
  level 0 from high: paint 39466 triangles, trim 154957 triangles, glass 3944 triangles, lamps 1867 triangles
...\banshee_mid.zft  19052384 bytes
...\banshee.zft  3576480 bytes
...
will look wrong: the banshee's hardtop is in files of its own (banshee_roof_stock), so a car with that roof on still shows it
left out: vehicle_badges (3724 triangles): the donor has no place for it
```

- `size` is how much bigger or smaller the car gets, so that its wheels fit the donor. A number close to 1 is good.
- `level 0 from high` says which level of the GTA V car went where.

Then check it and make [loose files](loose-files.md) of it:

```bat
vicerpf mod init mymod --name my-body --author me --game "D:\Games\GTA6"
vicerpf mod check "D:\Games\GTA6" mymod
vicerpf mod pack "D:\Games\GTA6" mymod -o "%LOCALAPPDATA%\larp\mods\loose\mymod" --loose
```

The check says `3 files: 0 errors, 0 warnings`. Without `--loose`, `mod pack` writes the whole `levels.rpf` again, and that is 76 GB.

[Which cars you can build on](#which-cars-you-can-build-on) has the archive folder of each donor. In another folder, like `stream`, `mod check` gives errors.

### What it writes

`<name>_hi.zft`, `<name>_mid.zft` and `<name>.zft`. It never writes over a file.

With `--name` the last line is `the files have a new name, so the game needs metadata for mycar: vicerpf did not write any`. [`gta5 addon`](#gta5-addon) with `--body` writes it, if the mod has a `vehicles.meta`.

### Limits

- A body in place of one of the game's own cars is not tried in the game yet.
- A car made with loose files can come out black. A converted prop did.
- The same car came out at 100% on the banshee, 106% on the zion2 and 136% on the boxville. Pick the donor with the closest wheelbase.
- The wheels go to the car's own places, with its own sizes. A motorbike's stay where the double has them.
- An axle that two wheels share stays where the donor has it, and only the wheels move. Both of the boxville's axles are like that.
- The limits on triangles, file size, doors and extras are the same as for [`gta5 addon`](#gta5-addon).

### Errors

| Error | What to do |
|---|---|
| `not a .yft of GTA V Legacy (resource version 162)` | Give the car's `.yft`, from the Legacy version of the mod. |
| `the car has no bone wheel_lf: only cars with four wheels and bikes with two can be fitted` | That is a part, like a bumper, or something without wheels. Give the car's main `.yft`. |
| `mule can't be the donor. These can: banshee, zion2, feroci, boxville, double` | Pick one of those. |
| `banshee can't be the donor: it is a car, and this is a bike with two wheels. double can take it` | Use `--donor double`. |
| `double can't be the donor: it is a bike, and this is not` | Pick a car. |
| `My-Car can't be the name of a car: use small letters, digits and _` | Pick another `--name`. |
| `...\banshee_hi.zft is there already: give another folder` | Delete the old files, or give another folder. |
| `none of its triangles have a paint shader` | The model has no part with GTA V's car paint, so there is no body to convert. |

## gta5 car

Turns a GTA V car into a `.glb`, a model file that Blender and most 3D programs open. Use it to look at the car or to work on its shape.

It's new in 0.10.0. It takes a `.yft` and doesn't need the game.

| Option | Default | What it does |
|---|---|---|
| `-o`, `--out <file>` | needed | The `.glb` it makes. |
| `--hi <file>` | none | The car's `_hi.yft`, with the most detailed level. |

```bat
vicerpf gta5 car coolcar.yft --hi coolcar_hi.yft -o coolcar.glb
```

```
coolcar.glb: 83 bones, 1.94 x 4.56 x 1.35 m, 0 textures
  level high: body 204264 triangles, 211485 vertices, 122 geometries; wheels 17348 triangles, 14760 vertices, 32 geometries
  ...
  wheels: wheel_lf, wheel_rf (the model of wheel_lf), wheel_lr (the model of wheel_lf), wheel_rr (the model of wheel_lf)
  doors: door_dside_f, door_pside_f, bonnet, boot
  extras: none
  ...
  left out: vertex colours: not converted yet
```

**It writes** one `.glb`. Every level is in it as its own mesh, like `body_high_skinned`, `body_med_skinned` and `wheel_lf_high_skinned`. Hide the ones you don't need. This one was 46 MB.

**Limits**

- Most cars have their textures in a `.ytd`. The command says `its pixels are not in the .yft, look for a .ytd that has it` for each of those.
- Not converted yet: vertex colors, tangents, more than one set of texture coordinates, collision, and how the windows break.
- A `.glb` can take 3,145,728 vertices or 3,495,253 triangles, and 1 GB of pictures.
- This is only for looking and editing. To put the car in the game, use [`gta5 addon`](#gta5-addon).

| Error | What to do |
|---|---|
| `not a .yft of GTA V Legacy (resource version 162)` | Give a `.yft` from GTA V Legacy. |
| `coolcar.gltf: give the .glb file to write` | End the name after `-o` with `.glb`. |
| `coolcar.glb is there already: give another name` | Delete the old one, or give another name. |

## gta5 handling

Puts values of a GTA V `handling.meta` on cars GTA VI has. [Handling](gta5-handling.md) shows it step by step.

`--to`, for one car, is in 0.9.9 already. `--game`, for a whole file, is new in 0.10.0, with `--exact` and `--pair`. Give one of `--to` and `--game`, not both.

| Option | Default | What it does |
|---|---|---|
| `-o`, `--out <folder>` | needed | The mod folder it writes to. |
| `--to <car>` | none | The GTA VI car that gets the values of one car. |
| `--car <name>` | the only one | With `--to`: which car of the file, when it has more than one. |
| `--game <folder>` | none | Converts every car that GTA VI has too. |
| `--exact` | off | With `--game`: only cars with the same name in both games. |
| `--pair <NAME>=<car>` | none | With `--game`: puts this GTA V car on this GTA VI car. Give it once for each pair. |

### One car

```bat
vicerpf gta5 handling handling.meta --to banshee -o mymod
```

```
mymod\data.rpf\data\vehiclehandling.zmt.patch.json: coolcar's handling for GTA VI's banshee, 13 fields
a GTA VI car that uses banshee's values changes too, --game names them
  fMass = 1450
  fInitialDriveMaxFlatVel = 76.59259
  fSteeringLock = 0.6981317
  ...
left out, 36 fields:
  fInitialDragCoeff: its unit in GTA VI isn't settled
  ...
```

### A whole file

```bat
vicerpf gta5 handling handling.meta --game "D:\Games\GTA6" -o mymod
```

```
mymod\data.rpf\data\vehiclehandling.zmt.patch.json: 137 of 586 cars converted, 17 of them by a guess
  BANSHEE -> banshee, 13 fields
  ASTEROPE -> asterope2, 13 fields (a guess: the names are alike)
  BOBCATXL -> bobcatxl, 13 fields, also changes 0xBB98FBA2, which uses its values
  ...
```

It guesses when a GTA VI name begins with the whole GTA V name, if that has 7 letters or more. It also guesses when only the end number is different. One car can't weigh more than twice the other then. A motorbike never goes on a car. With `--exact`, the same file gave 120 cars.

| Left out with | What to do |
|---|---|
| `AMBULAN: could be ambulance or ambulance2: pick one with --pair AMBULAN=ambulance` | Pick one. |
| `police: GTA VI's police has no values of its own, it uses stanierg2's` | Change the other car, if you want that. |
| `CLIFFHANG: too far apart in mass for a guess: CLIFFHANG has 140, GTA VI's cliffhanger has 350` | Use `--pair` if you want it anyway. |

### What it takes

| Value | |
|---|---|
| `fMass`, `vecInertiaMultiplier` | mass and inertia |
| `fDriveBiasFront`, `fInitialDriveMaxFlatVel` | drive, in meters per second for the speed |
| `fBrakeForce`, `fBrakeBiasFront`, `fHandBrakeForce` | brakes |
| `fSteeringLock` | steering, in radians |
| `fLowSpeedTractionLossMult`, `fTractionBiasFront` | grip |
| `fSuspensionUpperLimit`, `fSuspensionLowerLimit`, `fSuspensionRaise` | suspension |

**It writes** `data.rpf\data\vehiclehandling.zmt.patch.json` in the mod folder, a [patch](patches.md). For one car `mod check` says `1 files: 0 errors, 0 warnings`.

### Limits

- The grip curve isn't converted, so the car won't feel exactly like in GTA V.
- `fInitialDriveMaxFlatVel` is the speed the game's own drivers aim for. It doesn't cap the car.
- The car after `--to` needs handling of its own. If it has none, `mod check` says the patch finds nothing.
- `SubHandlingData`, like how a bike leans, is not converted and not listed.
- On the banshee, seven of the values were right in the game: `fInitialDriveMaxFlatVel`, mass, brake force, traction bias, low-speed grip, steering lock and handbrake. The other six weren't read back. A whole file with `--game` is not tried in the game yet.
- One converted file was driven on the banshee under larp. It needed 27 to 28 m for a full stop from about 12 m/s, not 4 m, turned about half as sharply at the same speed, and the top speed the game estimates went from 66.9 to 86.7 m/s. Another car drove the same as before. That shows which way the values work, not that the size is right, and nothing was compared with GTA V.

### Errors

| Error | What to do |
|---|---|
| `give --game <game folder> to convert every car, or --to <GTA VI car> for one` | Give one of them. |
| `the argument '--to <TO>' cannot be used with '--game <GAME>'` | Leave one out. |
| `it has 586 cars: name one with --car (...)` | Add `--car`, or use `--game`. |
| `no CHandlingData item in it: not a GTA V handling.meta` | Give the `handling.meta`, not another `.meta`. |
| `--pair COMET: write it as NAME=GTA6NAME` | Write both names with a `=` between them. |
| `--pair COMET=nosuch: GTA VI has no car nosuch` | Check the second name. |
| `none of its 1 cars could be converted, nothing was written` | Use `--to`, or `--pair`. An add-on car has a name GTA VI doesn't know. |
| `...\vehiclehandling.zmt.patch.json is there already: give another folder` | Delete the old one, or give another folder. |

## gta5 textures

Turns GTA V textures into textures for GTA VI. It's new in 0.10.0.

It takes a `.ytd`, or a `.ydr` or `.yft` with textures inside. There are two ways to use it, because GTA VI keeps textures in two places:

| You want | Use |
|---|---|
| A texture dictionary (`.ztd`), a file with a few textures together | Only `-o`. |
| The textures on a car's body. Those are in the texture stores (`.ttpf`), big files that many cars share. | `--map` and `--game`. |

| Option | Default | What it does |
|---|---|---|
| `-o`, `--out <path>` | needed | The `.ztd` it makes. With `--map`, the mod folder. |
| `--map <file>` | none | A text file that says which texture replaces which. It needs `--game`. |
| `--game <folder>` | none | The game folder, to look up the store of each texture. Only with `--map`. |

### Make a dictionary

```bat
vicerpf gta5 textures coolvan.ytd -o coolvan.ztd
```

```
coolvan.ztd, textures: 17
  coolvan_badges  256 x 128  DXT5  1 levels
  coolvan_sign  2048 x 2048  DXT5  10 levels
  ...
```

To replace a dictionary of the game, write the file at that dictionary's place in a mod folder. It replaces all of the old one, so it needs every texture name the old one had.

### Put textures in the stores

1. Make a text file `names.txt`. Each line has the GTA V name, a comma, and the GTA VI name or its 16 hex digits. Lines that start with `#` are skipped.

   ```
   # GTA V texture, GTA VI texture
   coolvan_sign, 734863d603fbb864
   ```

2. Run it:

   ```bat
   vicerpf gta5 textures coolvan.ytd --map names.txt --game "D:\Games\GTA6" -o mymod
   ```

   ```
   mymod, textures: 1
     coolvan_sign -> 734863d603fbb864  data\ttdb\vehicles\ttdb_vehicles_loose_0_1.ttpf\734863d603fbb864.png
   left out: 16
     coolvan_badges: the list does not name it
     ...
   ```

3. Check it and [install the folder](how-a-mod-is-laid-out.md#build-and-install-it):

   ```bat
   vicerpf mod init mymod --name my-textures --game "D:\Games\GTA6"
   vicerpf mod check "D:\Games\GTA6" mymod
   ```

   The check says `1 files: 0 errors, 0 warnings`.

`vicerpf refs` lists the textures a GTA VI car uses. [Build its index first](search.md#see-what-uses-a-file).

If the game has no texture with the name you gave, it's added as a new one. The command says `no texture store has that name, so it is a new one`. Nothing shows it until a model asks for it.

**It writes** one `.ztd`, or with `--map` one PNG for each texture, in the folder of its store. A few textures are in two stores and get two PNGs.

### Limits

- DXT1, DXT3, DXT5, BC7 and A8R8G8B8 textures carry over. With `--map`, DXT3 ones are left out.
- A `.ytd` can hold 512 MB unpacked, and a `.ztd` 512 MB of pixels. With `--map` a texture can be 8192 x 8192.
- Give a texture the size the game's has. At another size its format may change, and the command says so. The store also needs another texture of that size.
- Installing writes each store it changes again as a whole. The ones for vehicles are 195 to 890 MB.
- Many cars share textures. A changed one shows on all of them.
- On a painted part your colors may not show. We tried one picture on two vehicles with an earlier build, and the color showed on one.
- A `.ztd` made with an earlier build was right in the game on a car's instrument cluster, with DXT1, DXT5 and A8R8G8B8 textures. DXT3 and BC7 are not tried in the game yet.
- The `.ztd` is for the Xbox version of the game only.

### Errors

| Error | What to do |
|---|---|
| `the .yft has no textures inside: a .ytd has them` | Give the `.ytd`. |
| `a resource of version ...: vicerpf reads .ytd files of version 13, ...` | The file is from GTA V Enhanced, or of another kind. Get the Legacy one. |
| `line 1: "coolvan_sign my_sign" is not a GTA V name, a comma and a GTA VI name` | Put a comma between the names. |
| `the list names nosuch: no texture in it can be converted: ...` | Check the GTA V name. Run it without `--map` to see the names. |
| `mymod.png: give the .ztd file to write` | End the name after `-o` with `.ztd`, or add `--map`. |
| `its textures take more than 512 MB of pixels in a .ztd: split them over several dictionaries` | Make two `.ytd` files of it. |
| `... is there already: give another name` or `give another folder` | Delete the old file, or give another place. |

## car copy

Makes a mod that adds one of the game's own cars again under a new name. The first one stays as it is, so you can change the copy.

It's new in 0.10.0. It takes two names: the car to copy, and the new car's name.

| Option | Default | What it does |
|---|---|---|
| `--game <folder>` | needed | The game folder. |
| `-o`, `--out <folder>` | needed | The mod folder it makes. It has to be new or empty. |
| `--shown <text>` | the new car's name | The name players see. It is set for English only. |
| `--mods <folder>` | the one of `--layer` | The mods folder. It looks there for a mod that already has the new name. |

```bat
vicerpf car copy caddy2 mycaddy --shown "My Caddy" --game "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods" -o mymod
```

```
mymod: mycaddy, a copy of caddy2, shown as My Caddy, 18 files
Put it in the game with: vicerpf mod install "D:\Games\GTA6" "mymod"
```

**It writes** the same files as [`gta5 addon`](#what-it-writes), with the game's own model. Check and install it the same way. `mod check` says `18 files: 0 errors, 6 warnings`.

**Limits**

- You need [mod loader](mod-loader.md) v0.2.6 or newer. vicerpf 0.11.0 and newer get one that is new enough.
- The game has 327 cars and room for 23 more.
- Installing writes `data.rpf`, `common.rpf` and `script.rpf` again. Have about 2 GB free. When a mod or a game update changed the line in `common.rpf` that names the game's car lists, it writes `packs.rpf` again and says so. 0.16.0 and older always do that. It needs about 6 GB.
- The copy keeps the stock car's wraps, the pictures that go over the whole body. Since 0.12.0. In the game a copy of the banshee kept its stripes, also after the stock one was gone. We haven't seen the wrap of a copied motorbike yet. A copy made with 0.11.0 or older has no wraps. To get them, uninstall it and make it again in a new folder.
- The copy always has the stock car's first layout. The game picks one of a stock car's layouts each time it spawns. So the two can have another color or wrap.
- Copies of the banshee and the double took yellow paint like the stock ones. We only tried yellow.
- Copies of a car, a bike, a truck, a boat and a helicopter have been driven in the game without a crash.
- The copy has the handling the stock car uses. 18 cars that stopped with `it has no handling record of` can be copied since 0.12.0.

| Error | What to do |
|---|---|
| `nosuchcar is not one of the game's 327 cars: give a car's model name, like banshee` | Check the first name. `vicerpf catalog export` writes a list of all of them, see [Write the lists to files](catalogues.md#write-the-lists-to-files). |
| `the game has a car named zion2: use another name` | Pick another new name. |
| `the installed mod mycar already uses the name mycar: use another name, or uninstall that mod first` | Do one of the two. |
| `"averyveryverylongname" can't be a car's name: use 1 to 15 of a-z, 0-9 and _` | Pick a shorter one. |
| `"con" can't be a car's name: Windows keeps it for a device` | Pick another new name. |
| `mymod already holds something: give -o a new folder, or empty that one yourself` | Do one of the two. |
| an error that ends with `pick another car to copy` | See [below](#which-cars-you-can-build-on). |

## Which cars you can build on

The donor is the GTA VI car that the new one is built on. It gives the wheels, seats, collision, sound and tuning parts.

| Donor | For | Option | Wheelbase | What was tried in the game |
|---|---|---|---|---|
| `banshee` | cars | `gta5 addon --to`, `gta5 body --donor` | 2.63 m | Three add-on cars, all driven. |
| `zion2` | cars | `gta5 body --donor` only | 2.77 m | Not tried in the game yet. |
| `feroci` | cars with four doors | `gta5 addon --to`, `gta5 body --donor` | 2.82 m | One car, driven. All four doors opened. |
| `boxville` | vans | `gta5 addon --to`, `gta5 body --donor` | 3.57 m | One van, driven. Wheels at a van's own places are not tried in the game yet. |
| `double` | motorbikes | `gta5 addon --to`, `gta5 body --donor` | 1.40 m | Two bikes, driven. An earlier build of one stood on its nose the first time it was spawned. |
| `stanier` | nothing yet | `gta5 addon --to`, `gta5 body --donor` | 2.88 m | One test car. It isn't right yet. |

| Donor | Known limits |
|---|---|
| `banshee` | It has no rear doors, so those of a four-door car stay shut. Its hardtop is in files of its own, so a banshee with that roof on still shows it. |
| `zion2` | It has no rear doors, and a folding roof. |
| `feroci` | Its doors open around its own hinges, so they can be off from your car's. |
| `boxville` | You have to ask for it. The wheels move to the van's own places, but both axles stay where they are. It has no trunk lid, so a car's trunk stays shut. |
| `double` | The rider's place, the collision and how it leans stay the double's. |
| `stanier` | The commands take it, but they don't list it. The windows couldn't be seen, and hits move the wheels more than on the game's own car. The banshee looks better. |

For `gta5 body` without `--name`, write the files to the donor's archive folder. It is in `levels.rpf\levels\americas\vehicles\` in the mod folder:

| Donor | Archive folder |
|---|---|
| `banshee` | `vehicles_cars_sport.rpf` |
| `zion2` | `vehicles_cars_convertible.rpf` |
| `feroci` | `vehicles_cars_sedan.rpf` |
| `boxville` | `vehicles_vans.rpf` |
| `double` | `vehicles_motorbikes.rpf` |
| `stanier` | `vehicles_cars_sedan.rpf` |

### What gta5 addon refuses

Without `--body`, only the donors above work, and not the zion2.

With `--body`, `--to` can be other cars too, because you bring your own models. Pick one that is about as big, with the same doors. These still stop:

| The donor | Error |
|---|---|
| has a folding roof | `zion2 has a folding roof: give --to a car without one` |
| is a car, and the add-on is a motorbike | `it is a motorbike and banshee is not: give --to double` |
| is a motorbike, and the add-on is a car | `double is a motorbike and this is a car: give --to a car` |
| is a motorbike other than the double | `a motorbike can't go on ... yet, only on the double: give --to double` |
| is a boat, a plane or something else | `... is not a car but another kind of vehicle: give --to a car` |

Some stock cars take part of their handling from a parent. `trailersmall` is one. The new car gets its own copy of those values, so you can pick such a donor too.

### What car copy refuses

A copy needs the car's own files and records. If the car doesn't have one of them, the command stops. `gta5 addon` stops on the same cars with `--body`.

| The car has no | The error has in it |
|---|---|
| model of its own | `has no file of its own to copy` |
| near, middle and far model | `a car to copy needs all three models` |
| tuning kit | `it has no kit of` |
| handling record | `it has no handling record` |
| entry in a class file | `no class file under` |

It also stops when the car's data names a wrap in a place where the copy can't have its own: `and it can't have a name of its own there: pick another car to copy`.

## Next

- [Add a car](gta5-cars.md), step by step
- [Add a van or motorbike](gta5-bikes-vans.md), step by step
- [Handling](gta5-handling.md)
- [What converts from GTA V](from-gta5.md)
