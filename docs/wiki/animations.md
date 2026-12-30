# Animations

How to change one of the game's animation clips in Blender. Clips end in `.zcd` and are in `anim.rpf`.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## Get a clip out

A clip only holds the movement, so you need a model with the same skeleton. For a ped, put one together with [`--join`](models.md#a-whole-ped) and add the clip with `--clip`:

```bat
vicerpf convert "D:\Games\GTA6\packs.rpf\packs\base\models\metapeds_t.rpf" -o ped --join "tshirtcrewneck_fr1_001_slim_cc_un_short_full+hi.zdd" --skeleton "D:\Games\GTA6\packs.rpf\packs\base\models\metaped_fragments.rpf\ambient_femalebody.zft" --clip "D:\Games\GTA6\anim.rpf\anim\ingame\gameplay\locomotion\clip_female_generic.rpf\gameplay@locomotion@female_generic@normal@standing@high_heel@var_01@walk@stance_neutral.zcd"
```

You get one `.glb` with the model, its skeleton and the walk.

## Edit and put it back

1. Import the `.glb` in Blender and change the animation.
2. Bake it, so every frame has a key and the keys are linear.
3. Export it as a glTF Binary. Keep the animation's name.
4. Name the file after the clip, with `.glb` at the end, and put it in the clip's folders in your mod: `mymod\anim.rpf\...\<clip>.zcd.glb`.
5. [Install the folder](how-a-mod-is-laid-out.md#build-and-install-it).

## Cutscenes

Since 0.15.0 this also works with the animations of a cutscene, which end in `.zad`. Give the `.zad` to `--clip` and name your file `<name>.zad.glb`. It hasn't been tried in the game yet.

## Limits

- The clip keeps its bones, its number of frames and its length.
- You change a clip the game has. A new clip from nothing isn't possible.
- A changed clip gets bigger. A walk with one arm turned went from 128 KB to 320 KB.
- A changed clip has played in the game under larp. How exactly the pose matches Blender hasn't been compared yet.
