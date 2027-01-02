# Map edits

How to move, copy or delete things on the game's map.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## Make a list of everything on the map

vicerpf reads all the map files once and remembers where everything is. Then it can write a list:

```bat
vicerpf map build "D:\Games\GTA6"
vicerpf map export "D:\Games\GTA6" --out placements.csv
```

The first command takes a few minutes and writes a 69 MB file in vicerpf's own folder. Run it again after a game update.

| Command | What it does |
|---|---|
| `vicerpf map` | `build` reads every map file and keeps the result. `export` writes it as CSV. Without `--out`, `export` prints it. |

The list has one line for each of the 2,628,003 things, with these columns: `x,y,z,model,model_hash,layer,map_file`. It's about 500 MB, too long for Excel to open whole.

`layer` is `hd`, `lod`, `slod` or `other`. `hd` is what you see up close. The other names are for the low-detail versions you see from far away.

## Find a thing

By its model's name:

```bat
findstr /c:"prefab_am_cabin_portable_01b" placements.csv
```

By its place, with [Python](https://www.python.org/). This prints everything up close within 20 metres of a point:

```python
import csv

X, Y, FAR = -1538, 264, 20
for row in csv.DictReader(open("placements.csv", encoding="utf-8")):
    if row["layer"] == "hd" and abs(float(row["x"]) - X) < FAR and abs(float(row["y"]) - Y) < FAR:
        print(row["x"], row["y"], row["z"], row["model"], row["map_file"])
```

The last column is the map file to edit.

## Get the map file as XML

Put the game folder in front of the path from the list:

```bat
vicerpf convert "D:\Games\GTA6\levels.rpf\levels\americas\map\environment\island_01\city\suburbs_south\ss_metadata.rpf\ss_07_hd_11_104_154.zmap" -o mymod
```

Each thing is an `<Item>` with a `<position>`. Search for the first number of its place, `-1538.5095` here. Map files work like other [data files](data-files.md).

## Move it

Change the three numbers in `<position>`. They're metres.

## Copy it

1. Copy the whole `<Item>`, from `<Item type=...>` to its own `</Item>`. Pick one with `<Extensions n="0" />` if you can.
2. Paste it after the last item of the same list, and raise the list's `n` by one.
3. Give the copy its own `ID`. Change one digit and make sure no other item has it.
4. Change its `<position>`.

Leave `_0xC8A7B90A` as it is, because it's the model's name. With another value the copy isn't drawn. A copy has been seen in the game.

## Delete it

Add `delete="1"` to its `<Item>`.

If the thing is big, the game can still draw its low-detail version. That one is in another map file, with `_lod` or `_slod` in its name. You have to move it away there too. Each one is placed by a matrix, and the last column of the matrix is its position.

## Check and install it

```bat
vicerpf mod check "D:\Games\GTA6" mymod
vicerpf mod init mymod --name "My map edit" --author me --game "D:\Games\GTA6"
vicerpf mod install "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

`mod check` doesn't look for these two mistakes, so look yourself:

- **Two items with the same `ID`.**
- **A place outside the file's box.** Near the top of the file, `_0x1C75BCF1` is the lowest corner of everything in it and `_0x6D074437` the highest. If your new place is outside, make the box bigger. `_0xDD22821F` and `_0xA22EA335` are the bigger box the file loads in, so make that one bigger by as much. The fourth number in each repeats the first.

## A map you can click on

vicerpf's new desktop app has a map where you move, copy and delete things with buttons. It isn't in the downloads yet.
