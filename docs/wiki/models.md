# Models

How to change the shape of a prop, a car or a ped in Blender and put it back in the game.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## Get a model out

This one is a road sign:

```bat
vicerpf convert "D:\Games\GTA6\levels.rpf\levels\americas\props\signs\am_signs_general.rpf\mint_sign_biohazard_01a.zdr" -o mymod
```

It writes `mint_sign_biohazard_01a.zdr.glb`, in the same folders as in the game. Models end in `.zdr`, `.zdd` or `.zft`. You get the version with the most detail, with its colour and normal textures.

- **Cars** come with their wheels and the first colour from the game's files. The wheels are models of their own, so changes to them don't go back in with the car.
- **Peds** are made of many parts. [A whole ped](#a-whole-ped) puts them together.

## Edit it in Blender

1. Open Blender and click **File**, **Import**, **glTF 2.0**. Pick the `.glb`.
2. Change the shape. You can move, scale and sculpt it, and change its UVs.
3. Click **File**, **Export**, **glTF 2.0**. Save it as a glTF Binary under the same name in the same folder.
4. [Install the folder](how-a-mod-is-laid-out.md#build-and-install-it).

Keep the same triangles in the same order. So don't use loop cuts, extrude, delete or merge. Don't add or remove a mesh, a material or a bone, and don't move the bones. vicerpf refuses a model like that and says what's wrong.

To change its textures, use the PNG files from [Textures](textures.md). The pictures inside the `.glb` don't go back in.

## Use a new shape

`vicerpf fit` puts your own model in the place of one in the game. The game's model is the donor. It needs at least as many triangles as yours, so pick one with plenty.

```bat
vicerpf convert "D:\Games\GTA6\levels.rpf\levels\americas\props\roadside\am_billboards.rpf\prefab_am_billboard_l_18a.zdr" -o donor
mkdir mymod\levels.rpf\levels\americas\props\roadside\am_billboards.rpf
vicerpf fit donor\levels.rpf\levels\americas\props\roadside\am_billboards.rpf\prefab_am_billboard_l_18a.zdr.glb my-model.obj -o mymod\levels.rpf\levels\americas\props\roadside\am_billboards.rpf\prefab_am_billboard_l_18a.zdr.glb
```

| Command | What it does |
|---|---|
| `vicerpf fit` | Writes a `.glb` that has your model's shape and goes back in as the donor. Your model can be a `.glb` or an `.obj`. Since 0.17.1, it makes the folder you write to. Before that, the folder has to be there already. |

It says how many triangles it placed and how many the donor could give. This billboard can give 356.

Since 0.16.0, `fit` stops when the file at `-o` is there already. To try again with a changed model, add `--overwrite`.

- You still bump into the donor's shape, because its collision stays.
- Since 0.17.1, your model goes into the lower levels of detail in the same file too, simpler where there's room for fewer triangles. `mod pack` names a level that can't take it. That one stays the donor's. We haven't tried this in the game yet.
- In 0.17.0 and older you see the donor's own low-detail versions from farther away.
- A model with holes or hollows can show a folded triangle.
- Does `fit` refuse your `.obj` with `index 8 is out of range`, or another number? Get 0.17.1 or newer. Some Windows programs put an invisible mark at the start of the file, and older versions can't read that.

## From farther away

The game shows a simpler version of a model when you're farther away. Some of those are in the same file, and some are files of their own.

- **In the same file:** since 0.17.1, they follow your edit by themselves. `mod check` and `mod pack` name a level that can't follow. That one stays the game's own. We haven't tried this in the game yet. In 0.17.0 and older none of them change.
- **In other files:** you have to edit each one. A car part is three files, `x_hi`, `x_mid` and `x`. If you change only `x_hi`, the other two keep the game's shape. Since 0.17.1, `mod check` and `mod pack` tell you which ones in that archive your mod leaves out.

## A whole ped

`--join` puts the parts of a ped in one file, on one skeleton. Give it once for each part. `*` stands for any text.

```bat
vicerpf convert "D:\Games\GTA6\packs.rpf\packs\base\models\metapeds_t.rpf" -o ped --join "tshirtcrewneck_fr1_001_slim_cc_un_short_full+hi.zdd" --skeleton "D:\Games\GTA6\packs.rpf\packs\base\models\metaped_fragments.rpf\ambient_femalebody.zft"
```

Clothes often come out grey or in another colour, because the game colours them while it runs. This file is for looking at and for [animations](animations.md). To change a part, convert that part alone.

## Import without the command line

The Blender add-on in `tools/blender/vicerpf_import.py` finds and imports models for you. It needs Blender 4.2 or newer.

1. Download the file from vicerpf's GitHub page.
2. In Blender, click **Edit**, **Preferences**, **Add-ons**, then **Install from Disk** in the menu at the top right. Pick the file.
3. In the add-on's settings, set the path to `vicerpf.exe` and your game folder.
4. Click **File**, **Import**, **GTA VI model (vicerpf)**.

## Limits

- Bone weights, tangents and vertex colours stay as they were. Every UV set the part has goes back in: keep all of its UV maps in their order, or only the first. If you change the UVs of a part with a normal map, its light can look wrong.
- A car's collision doesn't change. For the low-detail versions, see [From farther away](#from-farther-away).
- A part you pull far out can disappear early at the edge of the screen.
