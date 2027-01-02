# Lists of weapons, cars and people

vicerpf can list what's in the game, with the names players see. It can also write the lists as files for a spreadsheet or your own tool.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

| Command | What it does |
|---|---|
| `vicerpf catalog` | Lists one kind of thing, or writes all lists to a folder with `export`, or writes one model with `glb`. |

## Show a list

```bat
vicerpf catalog weapons "D:\Games\GTA6"
```

```text
weapon_pistol_service  Duke 1922  w_pi_duke_01
```

| Kind | What you get |
|---|---|
| `weapons` | The IDs of 112 weapons. 73 have a name, and 64 of those also have a model. The other 39 have no name, because the player never holds them. |
| `items` | 13,197 items: vehicles, clothing, things in shops and more |
| `peds` | 330 peds with their kind. 308 are animals. The rest are the bodies people are made from. |
| `props` | 36,457 props with their category and archive |
| `interiors` | 91 interiors and how many models each one has |

To look for one thing, use `findstr`:

```bat
vicerpf catalog items "D:\Games\GTA6" | findstr /i picador
```

## Write the lists to files

```bat
vicerpf catalog export "D:\Games\GTA6" -o "D:\lists"
```

It takes about 15 seconds. You get a `.json` and a `.csv` file for each of these:

| File | Lines |
|---|---|
| `weapon` | 131 |
| `vehicle` | 327 |
| `ped` | 2,715 |
| `clothing` | 4,859 |
| `kit` | 1,452 |
| `part` | 51,953 |
| `paint` | 830 |
| `shopitem` | 1,396 |

A line has the kind, the key, the ID, the label and the name:

```text
vehicle,4892be1f9e76de37,banshee,66a60ae5,Banshee
```

## Write a model

Take the key from the list:

```bat
vicerpf catalog glb "D:\Games\GTA6" vehicle 4892be1f9e76de37 -o banshee.glb
```

It works for vehicles, weapons and animals. A `.glb` file opens in Blender. [Models](models.md) has more about it.

Since 0.10.0, it also works for people, and for clothing from the two playable characters' kits. Other clothing gives an error.

To write the models of a whole list, use `--glb` with `weapons`, `peds`, `props` or `interiors`:

```bat
vicerpf catalog weapons "D:\Games\GTA6" --glb "D:\weapons"
```

If the folder already has a `.glb` with the same name, it is replaced.

## Limits

- 116 of the 131 weapons have a model it can write.
- The largest interiors take minutes and several GB of memory.
- The numbers on this page are from the Xbox Series build 1.0.2.1.
