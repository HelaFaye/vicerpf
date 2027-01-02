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

## A new length

Since 0.19.0 the clip gets the length of your animation. The last key is the end. `mod pack` tells you the old and the new length. This hasn't been tried in the game yet.

- It only works when the `.zcd` holds one clip. Most hold more, and those keep their length. `mod pack` warns you then.
- The way the ped walks isn't in the `.glb`. It's spread over the new time, so a walk half as long goes the same distance in half the time.
- If the end of your animation is only the same pose held, `mod pack` can keep the clip's length. It tells you when it does. Let a bone move up to the last key.
- An animation where nothing moves is a pose. The clip holds it and keeps its length.

## Add a clip

Since 0.19.0 you can add a clip under a new name and leave the game's own clips as they are. This hasn't been tried in the game yet.

1. Get a clip out that is close to what you want, and edit it in Blender. Most files hold more than one clip. Then put the clip's name after the file: `--clip "D:\Games\GTA6\anim.rpf\...\<file>.zcd\<clip>"`. Without it you get one long take with all of them, and `convert` prints their names.
2. Make a folder in your mod with the name of the clip's file: `mymod\anim.rpf\...\<clip>.zcd\`.
3. Put your `.glb` in it as `new_<name>.glb`. `new_strut.glb` adds the clip `strut`.
4. [Install the folder](how-a-mod-is-laid-out.md#build-and-install-it). `mod pack` tells you which clip yours is a copy of, and the two names a script needs.

The new clip plays your animation from the first frame to the last key. The bones, the events and the walking movement come from the clip it is a copy of, spread over your animation's time. To choose that clip yourself, give your animation its name in Blender.

- Don't put a single clip back as `<clip>.zcd.glb` when its file holds more than one. `mod pack` refuses that, because it would go over the whole take.
- In the long take, the fingers can be at another place than the body. If you cut a piece out of it yourself, check the hands in Blender.
- If you leave the whole take in, the new clip plays all of it. `mod pack` usually warns you then, but not always, so look at the length it prints.

Nothing in the game plays the new clip by itself. A script has to ask for it by its dictionary and its name. The dictionary is the name of the clip's file. Files that start with `mega_` hold several dictionaries, so take the one that `mod pack` prints.

## Cutscenes

Since 0.15.0 this also works with the animations of a cutscene, which end in `.zad`. Give the `.zad` to `--clip` and name your file `<name>.zad.glb`. It hasn't been tried in the game yet.

## Limits

- The clip keeps its bones.
- In 0.18.0 and older the clip also keeps its length. [A new length](#a-new-length) needs 0.19.0 or newer.
- A new clip is always a copy of one the game has, with your animation in it. A clip for other bones isn't possible.
- A changed clip gets bigger. A walk with one arm turned went from 128 KB to 320 KB.
- A changed clip has played in the game under larp. How exactly the pose matches Blender hasn't been compared yet.
