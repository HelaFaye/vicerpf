# GTA 5 handling on a GTA 6 car

Put the values of a GTA V `handling.meta`, the file that says how a car drives, on a car GTA VI has. Since 0.9.9.

Don't want to type commands? [The window](gta5-window.md) does it with one button. Since 0.12.0.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

Look at the mod's license first. Many authors don't allow you to share a converted copy.

## Bring over a car's handling

1. Find `handling.meta` in the GTA V mod.
2. Put its values on a GTA VI car. This one uses the banshee:

   ```bat
   vicerpf gta5 handling handling.meta --to banshee -o mymod
   ```

   If the file has more than one car, it stops and lists them. Add `--car` and a name from the list.

3. Read what it prints. It names the values it took and the ones it left out, with the reason.
4. Close the game. Then check it and [install the folder](how-a-mod-is-laid-out.md#build-and-install-it):

   ```bat
   vicerpf mod check "D:\Games\GTA6" mymod
   vicerpf mod init mymod --name "My handling" --author me --game "D:\Games\GTA6"
   vicerpf mod install "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
   ```

It writes a [patch](patches.md), so it works together with other mods that change other cars.

To take it out again, close the game and run this. The name is the one you gave after `--name`:

```bat
vicerpf mod uninstall "D:\Games\GTA6" "My handling" --mods "%LOCALAPPDATA%\larp\mods"
```

## Bring over a whole handling.meta

Since 0.10.0, `--game` in place of `--to` converts every car that GTA VI has too. 0.9.9 does one car at a time.

```bat
vicerpf gta5 handling handling.meta --game "D:\Games\GTA6" -o mymod
```

It lists which car went where, and the ones it left out with the reason. Then check and install the folder as above.

A car goes on the GTA VI car with the same name. If there is none, it can go on one with a name that is alike, and the list calls that a guess.

| Option | What it does |
|---|---|
| `--exact` | Leaves the guesses out. |
| `--pair dominator2=dominator7` | Puts a GTA V car on the GTA VI car you name. Give it once for each pair. |

A whole file hasn't been tried in the game. We only checked the packed file.

## The values it takes

There are 13 of them:

- mass and inertia
- `fInitialDriveMaxFlatVel` and drive bias
- brake force, brake bias and handbrake force
- steering lock
- traction bias and the loss of grip at low speed
- the suspension's upper limit, lower limit and height

It converts the units where the two games differ. `fInitialDriveMaxFlatVel` becomes meters per second, and the steering lock becomes radians.

The grip curve stays GTA VI's, because the two games don't store it the same way. So the car won't feel exactly like it did in GTA V.

## Limits

- Some GTA VI cars take their values from another car. If you change that other car, they all change. With `--game` the list names them.
- A car without its own values can't be changed this way. `mod check` says the path finds nothing.
- `fInitialDriveMaxFlatVel` is the speed the game's own drivers aim for. It doesn't cap the car.
- This was tried in the game with the banshee, under larp. `fInitialDriveMaxFlatVel`, mass, brake force, traction bias, low-speed grip, steering lock and handbrake were right. The other values are converted the same way but weren't read back in the game.

## Next

[Car commands](gta5-car-commands.md#gta5-handling) has every option. [What converts](from-gta5.md) has the other kinds of mods.
