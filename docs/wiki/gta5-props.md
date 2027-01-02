# Props from GTA V

Give a GTA VI prop the shape of a GTA V model, or turn the model into a `.glb` for Blender.

Since 0.10.0. 0.9.9 can't do either.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

Look at the mod's license first. Many authors don't allow you to share a converted copy.

## Pick the prop to replace

Every copy of that prop on the map gets the new shape, so pick one you can spare.

- Pick a prop that stands still and is about the same size. A converted prop takes over the replaced prop's place, so one that replaced a fan turned in our test.
- The converted prop keeps the draw distance of the prop it replaces. A bridge that replaced a phone box was half see-through at 75 m and gone at 110 m.
- The new shape shows the old prop's textures. You also still bump into the old shape, because its collision stays.
- Look at the archive the prop is in, too. For a prop in `levels.rpf`, `mod install` copies only the small archive in it that holds the prop. For any other one it copies the whole archive. The one in the example below is 811 MB.
- From further away the game shows the lower levels, and those keep the old shape.

`vicerpf find` lists props by name, with their path:

```bat
vicerpf find "D:\Games\GTA6" "*rollerdoor*.zdr"
```

## Put the shape in

This one puts a door in the place of a roller door:

```bat
vicerpf gta5 prop my-door.ydr --game "D:\Games\GTA6" --into pack/shared_minigame000/shared_minigame000.rpf/levels/americas/props/minigame/td.rpf/td_resi_wall_rollerdoor_01.zdr -o mymod
```

It prints the number of triangles and what it left out. The game folder is only read.

Then [install the folder](how-a-mod-is-laid-out.md#build-and-install-it):

```bat
vicerpf mod check "D:\Games\GTA6" mymod
vicerpf mod init mymod --name "My prop" --author me --game "D:\Games\GTA6"
vicerpf mod install "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

Don't pack it with `--loose`. The prop was all black that way.

## If it stops with an error

| It says | What to do |
|---|---|
| `parts, each with its own textures` | Pick a prop with one part. |
| `no texture coordinates in its first set` | Pick another prop. |
| `is there already: give another folder` | It never writes over a file. Give `-o` a new folder. |
| `a prop takes 65,536 and 65,535` | The model has too many vertices or triangles. Make it simpler first. |

## Open the model in Blender

```bat
vicerpf gta5 model bridge.ydr -o bridge.glb
```

Add `--collision bridge-collision.glb` to get the collision too. If it stops because there are no collision triangles, leave that out.

This doesn't need the game folder. The `.glb` has the textures that are inside the `.ydr`. The others are listed by name, and are most likely in a `.ytd` of the mod.

## Limits

- It takes models that don't move, from a `.ydr` of GTA V Legacy. One from GTA V Enhanced stops with an error.
- A model can have up to 65,536 vertices and 65,535 triangles, and reach up to 127 m from its origin each way.
- Lights, vertex colors, collision and the model's lower levels don't come over.
- The shape is see-through only if the old prop was. We haven't tried that with a glass prop in the game.
- A footbridge, a garage door and some girders were drawn in the right shape in the game, under larp. We haven't opened the `.glb` files of `gta5 model` in the game.

## The commands

| Command | What it does |
|---|---|
| [`gta5 prop`](gta5-map-commands.md#gta5-prop) | Puts the shape of a `.ydr` in the place of the prop you name with `--into`, as a mod folder. |
| [`gta5 model`](gta5-map-commands.md#gta5-model) | Turns a `.ydr` into a `.glb`. `--collision` writes the collision's triangles to a second one. |
