# Convert files

`convert` takes files out of the game and turns them into kinds you can open: PNG, XML, glTF, Ogg. The files you get are also what you edit for [a mod](how-a-mod-is-laid-out.md).

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

| Command | What it does |
|---|---|
| `vicerpf convert` | Converts one file, one texture or a whole archive. |

```bat
vicerpf convert "D:\Games\GTA6\data.rpf\data\lang\american_final.rpf\sfh_taxi.zldbmt" -o "D:\converted"
```

`-o` is the folder to write to. Without it that's `out` in the folder you're in. Add `-r` to also convert the archives inside an archive.

## What you get

| In the game | You get | Can it go back? |
|---|---|---|
| Text table | JSON | Yes, see [Text and languages](text-and-languages.md) |
| Data file | XML | Yes, see [Data files](data-files.md) |
| Texture dictionary or store | A PNG for each texture | Yes, see [Textures](textures.md) |
| Sound pack | Ogg Opus, or WAV | Yes, see [Sounds](sounds.md) |
| Model | glTF, `.glb` | In part, see [Models](models.md) |
| Clip | glTF with a model, `.glb` | See [Animations](animations.md) |
| Script | C text and `.asm` | No, see [Scripts](scripts.md) |
| Collision, `.zbn` | glTF, `.glb` | No |
| Where people can walk, `.znv` | glTF, `.glb`, and JSON | In part: the JSON, [since 0.17.0](#four-more-kinds-since-0170) |
| Height map, `.zhdat` | PNG | No |
| Shader file, `.fxdb` | JSON | No |

## More kinds, since 0.15.0

vicerpf can put these back into the game's files after you edit them. None of them has been tried in the game yet, so keep a copy of your mods folder.

| In the game | You get | What you can change |
|---|---|---|
| Menu, `.gfx` | `.swf`, for a Flash tool | The movie. Its pictures are in the `.ztd` with the same name. |
| Animation network, `.mrf` | JSON | Everything. It says which animations a person plays and how they blend. |
| Frame filter, `.zfd` | JSON | Everything. It says how much each bone counts in a blend. |
| Things that break, `.zft` | JSON, beside the model | What it takes to break a piece, its health, and how far a door turns or slides |
| Particle effects, `.zpt` | JSON | The numbers and textures. You can't add or take out effects. |
| Cutscene animations, `.zad` | JSON, and `.glb` with `--clip` | The `.glb`, see [Animations](animations.md) |

Put the edited file in your mod under the name `convert` gave it.

## Four more kinds, since 0.17.0

These go back in too. You can change what the table says, and add or take out what kind of ground a piece is. In the audio settings you can also add a list of names at the end of `groups`. You can't add or take out anything else. None of them has been tried in the game yet.

| In the game | You get | What you can change |
|---|---|---|
| Where people can walk, `.znv` | JSON. The `.glb` beside it is only to look at. | What kind of ground a piece is (road, pavement, indoors, plants and so on), how deep its water is, how much room there is at its edges, and the height and direction of a climb or drop. A link to the next cell stays as it is. |
| Motion matcher, `.zmmd` | JSON | How much each bone counts when the game picks the next clip. `flags` 0 takes a part of a clip out of the choice. |
| Audio settings, `.dat<number>.rel` | JSON | The values of the audio config, which sound an item plays, which names are in a group, and an item's other bytes |
| Car part names and story places, the two `.zdatb` files | JSON | The names of the car parts, and the place, script and other bytes of the story's shops, activities and events |

Any other change stops `mod pack` with an error. What most of the bytes mean isn't known.

## Only to look at

These can't go back in:

| In the game | You get |
|---|---|
| Clips as numbers, `.zcd` | JSON. It's about 20 times as big as the clip. |
| Motions and pose sets, `.zpm`, `.zpmd` | JSON |
| Rigs and joint limits, `.zrd`, `.zjd` | JSON |
| Face shapes and what moves them, `.zfid`, `.ztsl`, `.zcg`, `.zcps` | JSON |
| Cloth, ropes and hair, `.zsm`, `.zsmam` | JSON, and `.glb` when there is something to draw |
| Air, ground and water, `.zsp` | JSON |
| Ray tracing, `.zbdr`, `.zbft`, `.zbdd` | JSON |
| Surface masks, `.zmsk` | PNG and JSON |
| Doors and steering wheels of cars, `.zasd` | JSON |
| Small tables, `.ztdup`, `.spsdb`, `imposterextents.dat` | JSON |

What some of the values mean isn't known. They show as a hash, a number or bytes.

## Convert into the same folder again

Since 0.16.0, `convert` leaves a file that is there with other contents, so it can't undo your edits. It names the file, counts it as failed and writes the rest. Add `--overwrite` to write over it:

```bat
vicerpf convert "D:\Games\GTA6\data.rpf\data\vehiclehandling.zmt" -o mymod --overwrite
```

That takes the game's version again, so your changes in that file are gone.

## Options

- `--dds` writes textures as DDS with all their sizes.
- `--wav` writes sounds as WAV.
- `--join`, `--skeleton` and `--clip` are for people and animations. [Models](models.md) and [Animations](animations.md) show how to use them. To add a clip to a model you converted before, also add `--overwrite`.
- `--face` adds the expressions of a head to its model, as shape keys. Only 201 heads have them, and changed expressions can't go back in. Since 0.15.0.

For one texture of a store, put its name after the store:

```bat
vicerpf convert "D:\Games\GTA6\<path>.ttpf\<texture>" -o "D:\converted"
```

For all textures of a store, leave the name out. These two stores have liveries, stickers and other textures of the cars:

```bat
vicerpf convert "D:\Games\GTA6\data\ttdb\vehicles\ttdb_vehicles_loose_0_1.ttpf" -o "D:\textures"
vicerpf convert "D:\Games\GTA6\data\ttdb\vehicles\ttdb_vehicles_loose_1_1.ttpf" -o "D:\textures"
```

Together they gave us 10,388 PNGs and 2 DDS files. That is 2.3 GB and took about 15 minutes.

About half of these PNGs only have a number as their name. The others start with the car's name, if you made the [labels](names.md#give-textures-a-label) first.

## Read the last line

The last line counts each kind of file. It ends like this:

```text
0 entries not converted, 0 failed
```

*Not converted* means vicerpf has no other form for that kind of file. Use [`vicerpf extract`](browse-and-extract.md) to get it as it is. *Failed* means something went wrong, and the reason is above it.

## Limits

- Some textures have no PNG form, like cube maps and those with floating-point colors. They come out as DDS. Eight volume textures and one array don't convert.
- 2,045 sounds use two rare formats. Since 0.15.0 they come out, but [they can't go back in](sounds.md#limits).
- Hair on people is a simple stand-in.
- You get the most detailed version of a model, not the ones for far away.
