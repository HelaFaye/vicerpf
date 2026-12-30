# Search

There are six commands for finding things. Which one you need depends on what you know.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

| Command | What it does |
|---|---|
| `vicerpf find` | Finds files by name in the whole game. |
| `vicerpf index` | Makes `find` faster. You run it once. |
| `vicerpf grep` | Finds the files that have a text in them, in one archive or the whole game. |
| `vicerpf search` | Finds words in every text and data file of the game. You build an index first. |
| `vicerpf refs` | Shows which files use a file or a name. You build an index first. |
| `vicerpf refs-native` | Shows which scripts call a native. |

## Find a file

```bat
vicerpf find "D:\Games\GTA6" "*picador*.zft"
```

```text
levels.rpf/levels/americas/vehicles/vehicles_cars_pickup.rpf/picador_bumr_01_mid.zft
```

`*` stands for any text and `?` for one character. A search takes 1.7 seconds. After this it takes 0.7:

```bat
vicerpf index "D:\Games\GTA6"
```

When an archive or the name list has changed, `find` reads the archives again. Run `index` again to make it fast.

## Find a text in an archive

```bat
vicerpf grep "D:\Games\GTA6\common.rpf" VERSION_NUMBER -i
```

`-i` treats capital and small letters the same. Files over 64 MB are skipped. `--max-mb` changes that.

## Search every text

Build the index once. It took a minute and a half on our PC and takes about 1 GB on your drive.

```bat
vicerpf search "D:\Games\GTA6" build
```

Then search as often as you like:

```bat
vicerpf search "D:\Games\GTA6" picador
vicerpf search "D:\Games\GTA6" "\"Duke 1922\""
```

```text
data.rpf/data/lang/american_final.rpf/idb_weapon.zldbmt: 0x63701876: "Duke 1922"
```

- It finds whole words, in capital or small letters.
- With more than one word, a file has to have all of them.
- For words that stand next to each other, put them in quotes. Each inner quote needs a `\` in front, as above.
- To leave a word out, put `-` in front of it, and `--` before all the words: `vicerpf search "D:\Games\GTA6" -- -duke 1922`.
- It covers text tables, data files, texture names and the path of every file. Map files and vehicle metadata are found by their path only. `build --resources` adds what's in them, and takes much longer.

## See what uses a file

Build this index once too. It took 2 minutes and 47 seconds and takes about 850 MB.

```bat
vicerpf refs "D:\Games\GTA6" build
vicerpf refs "D:\Games\GTA6" picador
```

```text
used by  common.rpf/data/vehicles/distantlights.meta  (text)
```

The word at the end says how the name was found: written out as `text`, or as one of its two hashes, `joaat` or `name64`.

Give it the full path of a file and it also shows what that file uses. For a model that's every texture, and the store or dictionary each one is in.

## See which scripts call a native

```bat
vicerpf refs-native "D:\Games\GTA6" SET_PED_CONFIG_FLAG
```

It lists each call with the script, the place in it and the values it passes. A `?` is a value the script works out while it runs. The last line has the total. This one has 22,829 calls in 594 programs.

To use a native's name, vicerpf needs a file that lists them. ViceHook has one in its `data` folder, called `natives-` and a number. Tell vicerpf where it is, in the same terminal:

```bat
set VICERPF_NATIVES=D:\Tools\natives.json
```

In PowerShell it's `$env:VICERPF_NATIVES = "D:\Tools\natives.json"`.

Without it, give the native's ID, like `0x40be3b9ce6ec01b3`.

## Limits

- The two indexes don't update themselves. vicerpf tells you when one is out of date. Run `build` again.
- `refs` finds names and hashes that are written in a file. A name the game puts together while it runs isn't found.
