# Ped commands

How to use the commands that add a new ped to GTA VI, with their options, limits and errors.

A ped is a person in the game. If you want one ped in the game and nothing else, start with [Add a GTA 5 ped to GTA 6](gta5-peds.md). It goes step by step.

| Command | Use it for | Since |
|---|---|---|
| `vicerpf gta5 addon-ped` | [A GTA V ped as a new ped](#gta5-addon-ped) | 0.11.0 |
| `vicerpf ped install` | [The peds you made in your mods folder](#ped-install) | 0.11.0 |
| `vicerpf ped copy` | [One of the game's own peds again, under a new name](#ped-copy) | 0.11.0 |
| `vicerpf gta5 ped` | [Only the body, in a model file of the game](#gta5-ped) | 0.11.0 |

Type the commands in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how. The examples use larp and a game in `D:\Games\GTA6`. Put your own folders there.

Look at the mod's license first. Many authors don't allow you to share a converted copy.

Build the [name list](names.md#build-the-list) once before you start, with `vicerpf names build "D:\Games\GTA6"` and the internet on. A list made with `--offline` is not enough for `cs_ricardo_diaz`, the ped most new ones are built on.

These rules are for all the peds you make with `gta5 addon-ped` and `ped copy`:

- **One folder.** Give every ped the same `-o`. The second one is added to the first.
- **One pack.** The game takes one mod with new peds at a time. Two mods that each have a table of outfits don't add up.
- **One build of the game.** The folder has a copy of the game's whole table of outfits, with yours added. After a game update, make the peds again in a new folder.
- **Mod loader v0.2.6 or newer.** vicerpf 0.11.0 and newer get one that is new enough. See [Get the mod loader](mod-loader.md#get-it).

Every command here also takes these options:

| Option | Default | What it does |
|---|---|---|
| `--json` | off | Prints JSON, for scripts and other programs. |
| `--exe <file>` | the one in the game folder | The game's program file, where the keys to the archives are read. |
| `--names <file>` | `names.txt` in vicerpf's data folder | The [name list](names.md). The variable `VICERPF_NAMES` can point to another one. |
| `--layer <launcher>` | `victory` | `victory`, `larp`, `darner` or `vodka`. It picks the default mods folder. `gta5 ped` doesn't use one. |
| `-h`, `--help` | | Prints the options. |

## gta5 addon-ped

Makes a new ped from a GTA V ped, on the bones of one of the game's peds. No ped of the game changes.

It takes one path: a `.zip`, an `.oiv`, a `dlc.rpf`, a folder with any of them in it, or a ped's `.ydd`. A `.rar` or `.7z` has to be unpacked first.

A ped in GTA V has one of two forms, and it takes both:

| Form | Files |
|---|---|
| One model | `man.ydd` with the body, `man.yft` with the bones and `man.ytd` with the textures |
| Many pieces | a folder `man` with a `.ydd` for each piece, like `uppr_000_u.ydd`, and a `.ytd` for each texture. `man.yft` is next to the folder. |

| Option | Default | What it does |
|---|---|---|
| `--game <folder>` | needed | The game folder. It is only read. |
| `-o`, `--out <folder>` | needed | The folder to write. If it has peds from this command or `ped copy`, the new one is added. The mod gets the folder's name. |
| `--pick <name>` | the only one | Which ped to take when the mod has more than one. The error lists the names. |
| `--all` | off | Takes every ped, each under its own name, up to 1,000. It doesn't go with `--pick`, `--name`, `--wear`, `--yft` or `--ytd`. |
| `--to <ped>` | `cs_ricardo_diaz`, or `a_f_y_aa_genpop_casual_mixed_mid_00` | The game's ped to build on. The new one gets its bones, walk and voice. The second one is taken when the ped's name in the mod starts with `a_f_`, `g_f_`, `s_f_`, `u_f_` or `mp_f_`. |
| `--name <name>` | its name in the mod | The new ped's name: 1 to 24 of a to z, 0 to 9 and `_`. |
| `--wear <part>` | the lowest number of each kind that goes with the rest | A piece to wear, like `uppr_003_u`. Give it once for each piece. |
| `--yft <file>` | the one with the same name next to the `.ydd` | The ped's bones. |
| `--ytd <file>` | the one with the same name next to the `.ydd` | The ped's textures. |
| `--install` | off | Also puts the peds in your mods folder, like [`ped install`](#ped-install). Close the game first. |
| `--mods <folder>` | the one of `--layer` | The mods folder. Only with `--install`. |

```bat
vicerpf gta5 addon-ped coolman.zip --game "D:\Games\GTA6" -o my_peds
```

```text
cool_man (0xE2729DD1, 0x07E335FF629AF4B6), a copy of cs_ricardo_diaz, is in my_peds
  made from cool_man.ydd, with the bones, walk and voice of cs_ricardo_diaz: --to takes another ped
Put it in your mods folder with the game closed: vicerpf ped install "D:\Games\GTA6" "my_peds"
```

It took 1 to 11 seconds on our PC. The two numbers are the ped's name as the game stores it, in 32 and 64 bits. The `ped install` line has no `--mods`, so add yours.

A second ped goes in the same folder:

```bat
vicerpf gta5 addon-ped coolwoman.zip --name ped2 --to a_f_y_aa_genpop_casual_mixed_mid_00 --game "D:\Games\GTA6" -o my_peds
```

```text
ped2 (0x4D079FD5, 0xEE450475632516EA), a copy of a_f_y_aa_genpop_casual_mixed_mid_00, is in my_peds with 1 other ped
```

For a ped of many pieces it says what it didn't take:

| Line | What it means |
|---|---|
| `left out, hats and glasses are not converted: cool_man_p` | The mod has hats or glasses for this ped. |
| `left out, uppr_000_u is used: uppr_004_u, uppr_010_u` | The ped wears `uppr_000_u`. Name another one with `--wear`. |
| `left out, hair_000_u is the first of its kind, and is empty: hair_001_u, hair_002_u` | The ped has no hair now. Name one with `--wear`. |
| `left out, it is a placeholder of 2 triangles: accs_000_u` | There is nothing in this piece to wear. |

The kinds of pieces are `head`, `berd`, `hair`, `uppr`, `lowr`, `hand`, `feet`, `teef`, `accs`, `task`, `decl` and `jbib`. The ped wears one of each kind.

Without `--wear` it picks the clothes like this. Since 0.12.0:

1. It starts with the lowest number of each kind.
2. The ped's `.ymt` file says which clothes go together. If a piece doesn't go with the shirt or the trousers, the ped wears the next one that does. If the mod has an empty piece for that, it wears nothing there.
3. If there is no such piece, it tries the next shirt. Then it tries the first shirt with the next trousers. It never changes both.
4. If nothing goes together that way, the ped wears the lowest numbers, and the command says so.

A piece without its texture gives way to one that has it. A mod without a `.ymt` gets the lowest numbers. This way of picking hasn't been seen in the game yet. Up to 0.11.0 it didn't look at which clothes go together.

With `--all`, a ped whose name is in the folder already is left as it is, and the command lists it. If one ped can't be made, it says why and makes the others. It then ends with an error.

### What it writes

| In the `-o` folder | What it is |
|---|---|
| `own\rpf\pack\q\q.rpf` | The pack: the new peds, their models and the table of outfits. |
| `package\appdata0.rpf\install.dat.patch.json` | The change that makes the game open the pack. |
| `package\data\ttdb\peds\ttdb_peds_0_3.ttpf\` | A picture for each ped, 1024 by 1024. |
| `package\vicerpf-mod.json` | The mod's name, version and game build. |

A folder with 2 peds was 7.3 MB.

### Limits

- Only files for GTA V Legacy: `.ydd` 165, `.yft` 162 and `.ytd` 13. The number is the file's resource version.
- One ped can have 512 `.ydd` files, 2 GB unpacked and 16 textures. All its textures go in one picture of 1024 by 1024.
- Hats, glasses, moving cloth, face expressions and the ped's own voice and behavior are left out.
- Hair is cut along the edge of its strands, and single strands come out as locks. Since 0.12.0. Up to 0.11.0 hair is solid.
- A cap logo, tattoo or badge gets the color under it where it's see-through. On a cap with a pattern you can see that color around the logo.
- The bumps and the shine come from the mod's own pictures. Since 0.12.0. If the `.ytd` doesn't have one, that piece is smooth or dull, and the command says which picture is missing.
- A body with too many triangles for the game is made with fewer. Since 0.12.0. One with more than 1,000,000 stops with an error.
- Further away the ped has fewer triangles: 20,000 at most, then 8,000, then 4,000. Since 0.12.0.
- The game's files have room for 786 more peds. The most we made in one pack is 33.
- One ped made with 0.12.0 has been in the game. It was whole, but its hair had dark notches and its shoes showed toes. We haven't checked the new parts for hair, logos, bumps, shine and triangles one by one.
- vicerpf can only fit people. An animal stops with an error.
- 30 converted peds were spawned in one run of the game. They loaded, stood there and were drawn under their own names, with no crash. [What looks wrong](gta5-peds.md#what-to-expect) is in the guide.

### Errors

| Message | What to do |
|---|---|
| `the name of cs_ricardo_diaz's piece 1301e47138c8cc4f is not known: use another donor` | Build the [name list](names.md#build-the-list) with the internet on. |
| `two-peds has 2 peds, name one of them with --pick, or take all of them with --all: cool_man, cool_woman` | Use `--pick` or `--all`. |
| `two-peds has no ped nobody: it has cool_man, cool_woman` | Take a name from the list for `--pick`. |
| `my_peds already has a ped cool_man` | Use another `--name`. To change that ped, make them all again in a new folder. |
| `the game already has a ped ...` | Use another `--name`. |
| `"My Ped" is not a name for a ped: use 1 to 24 of a to z, 0 to 9 and _` | Use `--name` with such a name. |
| `the game has no ped nobody` | Check the name after `--to`. See [Which peds you can build on](#which-peds-you-can-build-on). |
| `the ped has no part uppr_009_u to wear: it has head_000_r` | Take a part from the list for `--wear`. |
| `uppr_003_u and uppr_004_u are parts of the same kind: the ped wears one of them` | Leave one `--wear` out. |
| `hair_000_u has nothing to wear in it, it is empty or a placeholder: leave it out of --wear, or name another one` | Name another part. |
| `cool_man has no .ytd with its textures next to its .ydd: give one with --ytd` | Name the `.ytd` with `--ytd`. |
| `will look wrong: maybe all of it: no .yft was found, so it is on the bones in its .ydd, and those can be in another order.` | The ped is made, but can be out of shape. Give the `.yft` with `--yft`. |
| `coolman.rar is a file vicerpf can't open: unpack it with 7-Zip first, and give the folder with what was in it` | Unpack it first. |
| `has .ydd files, but none of GTA V Legacy (resource version 165)` | Use the mod's files for Legacy. |
| `has only hair, hats or glasses of a ped (...) and not its body` | The mod changes a ped of GTA V. It can't be a new ped. |
| `the GTA V ped has no bone ..., and vicerpf can only fit people` | It is an animal or has bones of its own. It can't be converted. |
| ``other is there and not a folder that `ped copy` wrote: give -o a new folder`` | Give another folder after `-o`. |
| `the peds in my_peds were made from game build ..., this game is ...: give -o a new folder and make them again` | The game was updated. Make them again. `ped install` can say this too. |
| `game_scarlett_master.exe or eboot.bin not found in ... or a folder above it: pick the game folder, the one with that file in it` | Check the game folder in your command. |

## ped install

Puts the peds of one `-o` folder in your mods folder. Close the game first.

It takes the game folder and the folder with the peds. The game folder is only read.

| Option | Default | What it does |
|---|---|---|
| `--mods <folder>` | the one of `--layer` | The mods folder. |

```bat
vicerpf ped install "D:\Games\GTA6" my_peds --mods "%LOCALAPPDATA%\larp\mods"
```

```text
installed my_peds (1 of 1 in load order)
```

It took 67 seconds on our PC and wrote about 960 MB. The lines before the last one say which files it wrote. Two more are normal: a `note` that `appdata0.rpf is rebuilt`, and a `warning` that says `no such texture, so it is added`. Another `warning` tells you when the mod loader is missing.

Install again after you add a ped to the folder. The new copy replaces the old one:

```text
my_peds was installed already, version 1.0.0. Version 1.0.0 replaced it.
```

### What it writes

| In the mods folder | What it is |
|---|---|
| `rpf\pack\q\q.rpf` | Your pack. |
| `rpf\appdata0.rpf` | The game's small archive that lists the packs, with yours added. |
| `rpf\data\ttdb\peds\ttdb_peds_0_3.ttpf` | The game's file with ped textures, with your pictures added. This is the big one, 953 MB. |

### Take it out

```bat
vicerpf mod uninstall "D:\Games\GTA6" my_peds --mods "%LOCALAPPDATA%\larp\mods"
```

It prints `uninstalled my_peds`, and the pack goes out with it. The name is the one of your `-o` folder, not the ped's.

### Errors

| Message | What to do |
|---|---|
| `there are no peds in my_peds` | Check the folder. It has to be the `-o` of `gta5 addon-ped` or `ped copy`. |
| `the mod other_peds in your mods folder adds peds too, and the game takes only one mod that does` | Make your peds in the folder of that mod, or take that mod out. The message says to delete `pack\q`. It is under `rpf` in the mods folder. |
| `the mod my_peds in your mods folder has peds that would be gone: ...` | The installed mod has peds that this folder doesn't. Make them in this folder too, or use the old folder. |
| `is there and is not from an installed mod: move it away if you don't need its peds` | A `q.rpf` is left from before. Delete the folder `rpf\pack\q` if you don't need it. |
| `is not the pack that came with the mod my_peds: move it away if you don't need its peds` | The `q.rpf` in the mods folder is another one than the mod put there. Delete the folder `rpf\pack\q` if you don't need it, and install again. |
| `a game file is open in another program, most likely the running game: close the game and try again` | The game has the file open. Close it and try again. |
| `my_peds is not installed` | From `mod uninstall`. `vicerpf mod list` shows the right name. |

## ped copy

Makes a copy of one of the game's peds under a new name. You can give it a picture and a body of your own.

It takes the game folder, the ped to copy and the new name. The name is 1 to 24 of a to z, 0 to 9 and `_`.

| Option | Default | What it does |
|---|---|---|
| `-o`, `--out <folder>` | needed | The folder to write. If it has peds already, the new one is added. |
| `--picture <file>` | the donor's own | The new ped's color picture: a PNG of 1024 by 1024, 8-bit and with nothing see-through. |
| `--body <folder>` | the donor's own | A folder with the donor's model at its three levels of detail, with your body in them. It needs `--picture`. [`gta5 ped`](#gta5-ped) makes the files. |
| `--install` | off | Also puts the peds in your mods folder. Close the game first. |
| `--mods <folder>` | the one of `--layer` | The mods folder. Only with `--install`. |

```bat
vicerpf ped copy "D:\Games\GTA6" cs_ricardo_diaz my_ped -o my_copies
```

```text
my_ped (0x6A1182AA, 0xEBD73D1370EC94E3), a copy of cs_ricardo_diaz, is in my_copies
```

It took a second and wrote 2.6 MB. The files are the ones of [`gta5 addon-ped`](#gta5-addon-ped), without a picture if you gave none. Then use [`ped install`](#ped-install).

`--picture` and `--body` need a donor with one piece for its whole body. `cs_ricardo_diaz` is the only one we found.

| Message | What to do |
|---|---|
| `the game has no ped a_c_none` | Check the name of the ped to copy. |
| `the game already has a ped cs_ricardo_diaz` | Use another new name. |
| `my_copies already has a ped my_ped` | Use another new name, or a new folder. |
| `... has no outfits, so it is not a ped that can be copied yet: use another one` | Copy another ped. |
| `... has no kits of its own, so it is not a ped that can be copied yet: use another one` | Copy another ped. |
| `a_f_y_aa_genpop_casual_mixed_mid_00 wears 90 pieces: a body or picture of your own needs a donor with one piece for the whole body, like cs_ricardo_diaz` | Copy `cs_ricardo_diaz`, or leave `--picture` and `--body` out. |
| `the picture is 512x512: a ped's picture has to be 1024x1024` | Make the picture that size. |
| `the picture has to be 8-bit and opaque` | Save it as an 8-bit PNG without see-through parts. |
| `the following required arguments were not provided: --picture <PNG>` | You gave `--body` without `--picture`. Give both. |
| `body has no cs_ricky_diaz_legacypedcs_mr1_000_fullbody_ws00_full+hi.zdd: --body is the folder of the three pieces made with cs_ricardo_diaz` | One of the three files is missing. Make all three with `gta5 ped`. |

## gta5 ped

Puts a GTA V ped's body in one model file of a GTA VI ped, on that ped's bones.

Use it when you want to change the files yourself. For a new ped, [`gta5 addon-ped`](#gta5-addon-ped) does all of this in one command.

It takes the ped's `.ydd`.

| Option | Default | What it does |
|---|---|---|
| `--donor <file>` | needed | The model of the GTA VI ped to write over, a `.zdd` from `vicerpf cat --loose`. |
| `--skeleton <file>` | needed | The bones of the GTA VI ped, a `.zft` from `vicerpf cat --loose`. |
| `-o`, `--out <file>` | needed | The `.zdd` to write. It can't be there already. |
| `--yft <file>` | the one with the same name next to the `.ydd` | The GTA V ped's bones. |
| `--empty <file>` | none | Another model the GTA VI ped wears. It is written with nothing in it, next to `-o`. Give it once for each. |
| `--picture <file>` | none | Writes the ped's textures as one PNG of 1024 by 1024, and fits the body to it. |
| `--ytd <file>` | the one with the same name next to the `.ydd` | The ped's textures. Only with `--picture`. |

First take the two files out of the game. Use `cat --loose`, not `extract`:

```bat
vicerpf find "D:\Games\GTA6" "*cs_ricky_diaz*fullbody_ws00_full*"
vicerpf cat "D:\Games\GTA6\packs.rpf\packs\base\models\metapeds_cutscene_m_r.rpf\cs_ricky_diaz_legacypedcs_mr1_000_fullbody_ws00_full.zdd" --loose > donor.zdd
vicerpf cat "D:\Games\GTA6\packs.rpf\packs\base\models\metaped_fragments.rpf\ambient_malebody.zft" --loose > skeleton.zft
```

Type these in the black window that `cmd` opens. An old PowerShell can break a file that is written with `>`.

The first line finds the files of `cs_ricardo_diaz`. The second and third write one of them and the bones of a grown man. Then:

```bat
mkdir body
vicerpf gta5 ped cool_man.ydd --donor donor.zdd --skeleton skeleton.zft -o body\cs_ricky_diaz_legacypedcs_mr1_000_fullbody_ws00_full.zdd --picture body\picture.png
```

```text
body\cs_ricky_diaz_legacypedcs_mr1_000_fullbody_ws00_full.zdd  2430256 bytes
  head_000_r: 15452 vertices, 24896 triangles, 58 bones, 1.87 m tall
  texture of head_000_r: cool_man_diff
  picture: body\picture.png
```

It took a second. The lines say which pieces it used, how big the body is and which textures it needs.

A model has three levels of detail, in three files: the name alone, `+hi` and `+lo`. Run the command once for each, with the donor file of that level and the same name for `-o`. All three get the same body. If you use `--picture`, use it for all three, and give each PNG another name. The three pictures are the same, so you need one.

For a ped of your own, give that folder to [`ped copy`](#ped-copy) with `--body`, and the PNG with `--picture`.

### Limits

- A body can have 65,535 triangles and 2,047 meshlets at most. A meshlet is a small group of triangles. Since 0.12.0, a body with more is made with fewer triangles, and the command says so. Over 1,000,000 triangles, it stops.
- For a ped of many pieces it takes the lowest number of each kind. Since 0.12.0, it picks clothes that go together if the ped's `.ymt` is next to the `.ydd` and has the same name. There is no `--wear`.
- A ped can have 16 textures with `--picture`.
- The donor's pictures for bumps and shine stay as they are.

| Message | What to do |
|---|---|
| `... is there already: give another file` | Give another name after `-o`, or delete the file. |
| `` it does not say how long its blocks are: write it with `vicerpf cat --loose`, not with `extract` `` | Take the donor, and each file for `--empty`, out with `cat --loose`. |
| `it has no bones, and no .yft was given` | Give the ped's `.yft` with `--yft`. |
| `will look wrong: its parts have ... different textures, and all of it goes in one place that takes one: --picture puts them in one` | Use `--picture`. |

## Which peds you can build on

The game has 2,714 peds. `--to` and `ped copy` take one by its name.

| Ped | Good for |
|---|---|
| `cs_ricardo_diaz` | A man. The default. It is the only one we found with one piece for its whole body, so it is the one for `ped copy --picture`. |
| `a_f_y_aa_genpop_casual_mixed_mid_00` | A woman. The default for names like `a_f_y_beach_01`. |

Take one with about the same build as your ped. The new one gets its bones, walk and voice.

To see all the names, write the game's list of peds to a file you can open in Notepad:

```bat
vicerpf convert "D:\Games\GTA6\packs.rpf\packs\base\data\metapeds.zmt" -o pedlist
```

It writes `pedlist\packs.rpf\packs\base\data\metapeds.zmt.xml`. The names are in lines like this one:

```xml
<_0xACEC22BE>cs_ricardo_diaz</_0xACEC22BE>
```

With the full name list 2,495 of the 2,714 have a name. The others show a number like `0x1A2B3C4D`.

| A name that starts with | Is |
|---|---|
| `a_f_`, `g_f_`, `s_f_` | a woman |
| `a_m_` | a man |
| `cs_` | a person from the story scenes |

We made copies of 36 peds from all over the list, and all 36 were written without an error. A ped that only shows a number can't be copied, because the command needs its name. The list has animals too. `ped copy` wrote a copy of a frog without an error, but we have not tried an animal in the game yet.
