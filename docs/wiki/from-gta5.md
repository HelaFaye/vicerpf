# GTA 5 mods in GTA 6: what converts, what doesn't

GTA V mods don't run in GTA VI as they are. Cars, vans, bikes, peds, maps and handling can be converted. Scripts can't, and it's all early.

The easy way is the window: drop the mod, press one button and start the game. [Add a GTA 5 mod to GTA 6 in the window](gta5-window.md) shows it. Since 0.12.0.

| Part of the mod | Can it come over? | Tried in the game |
|---|---|---|
| Add-on car | Yes, as a new car: [Add a GTA 5 car to GTA 6](gta5-cars.md). Since 0.10.0, but the guide needs 0.11.0. | Three cars, driven |
| Add-on van | Yes, as a new van: [Add a GTA 5 van or motorbike to GTA 6](gta5-bikes-vans.md). Since 0.11.0. | One van, driven |
| Add-on motorbike | Yes, as a new bike, on the same page. Since 0.11.0. | Two bikes, driven. An earlier build of one stood on its nose the first time it was spawned. |
| Truck, trailer, boat or aircraft | Not yet. The commands take cars, vans and motorbikes. | |
| Add-on ped | Yes, as a new ped: [Add a GTA 5 ped to GTA 6](gta5-peds.md). Since 0.11.0. | 30 peds, spawned in one run |
| Map mod | Yes, at a spot you pick: [Add a GTA 5 map mod to GTA 6](gta5-maps.md). Since 0.11.0. | One garage. Also a house and a footbridge made step by step. |
| One model that doesn't move | Yes, in the place of a prop the game has: [Props](gta5-props.md). Since 0.10.0. | A few models |
| Car handling | Yes, on a car the game has: [Handling](gta5-handling.md). Since 0.9.9. | One car. Seven of the values were read back. |
| Textures | Yes, one by one onto the game's own: [Textures](gta5-car-commands.md#gta5-textures). Since 0.10.0. | Pictures we made, on two vehicles, with an earlier build |
| Weapons | Not yet. | |
| Scripts: `.asi`, `.dll`, `.lua` | No. They have to be written again for GTA VI. | |
| Sounds, liveries and tuning parts | No. | |

The runs were under larp. [Tested in the game](tested-in-game.md) has the dates.

## What kind of file it can be

The window takes a `.zip`, an `.oiv`, a `dlc.rpf` or a folder of any of these mods as it is, but [it refuses most downloaded maps](gta5-window.md#maps) in this version. [`gta5 convert`](#vicerpf-gta5-convert) takes them as you downloaded them too, also a `.rar` or `.7z`. Since 0.19.0. For the other commands it depends on the kind:

| What you have | What to do for the other commands |
|---|---|
| A `.zip` | A ped mod goes in as it is. Unzip a car, van, bike or map first. |
| An `.oiv` package | A ped mod goes in as it is. For the others, take the files out first. |
| A `dlc.rpf` | A ped mod goes in as it is. For the others, take the files out with OpenIV first. |
| A `.rar` or `.7z` | Unpack it first. |
| Files from GTA V Enhanced | They stop with an error. Get the Legacy version of the mod. |
| An encrypted archive | It can't be read. Take the files out with the tool you use for GTA V mods. Since 0.12.0, `gta5 ls` and `gta5 addon-ped` leave it out with a warning if the mod has other files they can read. |

See what is in a mod before you start. This doesn't need the game:

```bat
vicerpf gta5 ls my-car-mod.oiv
```

You get every file with its kind and size, also the ones inside archives. A `.zip` works since 0.11.0. Type it in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

In 0.9.9 an `.oiv` that also edits one of the game's own files stops with `an <add> without a source`. Unzip it and list the folder instead. Since 0.10.0, the `.oiv` works too.

| You see | It is |
|---|---|
| `vehicles.meta` and `.yft` files | an add-on car, van or bike |
| `.yft` files and no `vehicles.meta` | a car that replaces one of GTA V's. `gta5 addon` makes a new car with its body. Everything else is the GTA VI car's. Since 0.13.0. We tried three in the game: a four-door car, a two-door car and a motorbike. All three drive. [Car commands](gta5-car-commands.md#a-mod-that-replaces-a-car) has more. |
| `.ydd` and `.ytd` files | a ped, or only clothes for one |
| `.ymap` files, with `.ydr` or `.ybn` | a map |
| only a `handling.meta` | handling |
| `.asi`, `.dll`, `.lua` or `.cs` | a script |

## What you lose

- **Cars, vans and bikes:** the sound, tuning parts, liveries and wraps. The new car has the sound and the tuning parts of the GTA VI car it's built on. The tail lamps of cars and vans stay dark or glow weakly at night.
- **Peds:** hats and glasses. Hair that is see-through in GTA V is cut along its strands, since 0.12.0. Before that it's solid. A cap logo has no see-through parts.
- **Maps:** see-through parts, decals, most lights, doors that open, sounds and water. Since 0.12.0, an interior gets plain ceiling lamps where the mod has a light under the ceiling. Since 0.14.0, rooms that are still dark get some too. Models that are GTA V's own aren't in the mod, so they're left out until you add them.
- **Handling:** the grip curve. The two games store it in different ways.

Each command says what it left out. Read that before you install.

## Before you start

- Look at the mod's license first. Many authors don't allow you to share a converted copy.
- A new car, ped or map needs [mod loader](mod-loader.md) v0.2.6 or newer. vicerpf 0.11.0 and newer get one that is new enough.
- Installing a car needs about 2 GB of free space, or 6 GB in 0.16.0 and older. The commands only read the game folder, they never change it.
- One converted map can be in the game at a time. All converted peds go in one pack.

## The commands

[Car commands](gta5-car-commands.md), [ped commands](gta5-ped-commands.md) and [map and model commands](gta5-map-commands.md) do one kind each and have every option.

### `vicerpf gta5 convert`

It takes a mod as you downloaded it: a `.zip`, `.rar`, `.7z`, `.oiv`, a `.rpf` that isn't encrypted, or a folder. It finds what is in it and makes a folder for each car, van, bike, map or handling. All peds go in one folder. Then it prints the command that puts it in the game. It needs a new, empty folder for `-o`. Since 0.19.0.

```bat
vicerpf gta5 convert "C:\Downloads\my car.rar" --game "C:\Games\GTA6" -o converted
```

`.rar` and `.7z` need the `tar` that Windows 11 has. To make only one thing of a mod, add `--pick` and its name.
