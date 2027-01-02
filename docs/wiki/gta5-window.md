# Add a GTA 5 mod to GTA 6 in the window

Drop a GTA V car, van, motorbike, ped or handling file on vicerpf's window and press one button. You don't type any commands. Since 0.12.0.

You can drop a map too, but [most downloaded maps are refused](#maps) in this version.

This is early. [What isn't the same](#not-the-same-as-in-gta-v) is worth a look before you pick a mod.

## The short way

You need the newest [vicerpf](install.md), and a game that already runs in [your launcher](launchers.md). To spawn a car or a ped you also need a mod menu, such as [ViceMenu](https://vicehook.com/).

1. **Open.** Close the game, double-click `vicerpf.exe` and click **Add a GTA V mod** at the top. The first time, it asks for your game folder. [The first start](install.md#the-first-start) also makes a list of file names, and you don't have to wait for it.

   ![The empty screen, with room to drop a mod](../images/gta5-window-start.png)

2. **Drop the mod.** A `.zip`, an `.oiv`, an `.rpf`, a folder or loose files. On an up-to-date Windows 11 a `.rar` or `.7z` works too. You can also click **Choose a file...**. The window says what it is, like "It's a car: Cool Car", and the name it gets.

   ![A car was found, with its name and the button](../images/gta5-window-found.png)

3. **Press Add to GTA VI.** Wait until it says "Done." A big map can take a few minutes.

   ![Done, with the name to copy](../images/gta5-window-done.png)

4. **Start the game** and load your story. Then find what you added:

| You added | In ViceMenu |
|---|---|
| A car, van, bike or ped | Press F4, then **Spawn**, then **Spawn by name or key**. The last screen has the name, with a **Copy** button. |
| A map | Press F4, then **Teleport**, **Places**, **Go to coordinates**. The last screen has the numbers. Since 0.14.0, they put you on open floor or ground of the map, or on its roof when nothing else is open. We tried it with two houses, and both times the player stood outside, by the house. When the window finds neither, they can put you next to the map, on top of it or under it. **No-clip** on the **Teleport** page lets you fly to where you want to be. |
| A handling file | Nothing to spawn. Drive the car it changed. |

Got more mods? Press **Add another**.

Look at the mod's license too. Many authors don't allow you to share a converted copy.

## Take it out again

Close the game first.

- **Right after you added it:** press **Undo** on the last screen. It takes out what you just added. If a map took the place of another one, the old map comes back.
- **Later:** click **Player** at the top left, find the mod in the list and click **Uninstall** twice. In 0.17.0 and older, click **Changes** at the top and **Uninstall** once.

All converted peds are one mod in that list, `gta5_peds`. **Uninstall** takes out all of them. **Undo** only takes out the ones you just added.

The mod loader stays in your mods folder both ways. Other mods may need it.

## Not the same as in GTA V

The last screen tells you most of this, for the kind you added.

### Cars, vans and bikes

- The mod's own textures, badges and liveries don't come along. It gets one plain color.
- The wheels, sound and tuning parts are those of the GTA VI car it's built on.
- The tail lamps of cars and vans stay dark or glow weakly at night. By day they can look clear or dark instead of red.
- Some cars and bikes have no plate.
- Dark parts, like a seat or the engine, can still take the color of the body. We didn't see it on the two cars and the bike we tried last. On the bike, a hose and a small cap that should be black came out nearly white.
- The rear doors of a 4-door car stay shut, unless it's built on the feroci. The window picks that one for a 4-door car. They opened on the one car we tested in the game.
- A mod that replaces a car of GTA V becomes a new car. Only its body comes along, so it drives like the GTA VI car it's built on.
- A very short or very long car changes its size, so that its wheels fit. The last screen says so when it's more than 15%.
- A car or bike with a lot of detail can get a little rougher. If parts of its body still don't fit, it can have holes, and the last screen says how much is left out.

### Peds

- No hats or glasses.
- One set of clothes, and it can't be changed.
- The voice and behavior are those of a GTA VI ped.
- Hair can look rough, or have small gaps or dark notches.
- Shoes can show toes.
- After a game update you have to add every ped again, so keep the mod's file.

### Maps

Most downloaded maps are still refused. We tried 17, and since 0.14.0, 7 go in as downloaded. In 0.12.0 it was 3. The other 10 don't:

- 3 only move GTA V's own objects around.
- 2 have a floor with nothing under it.
- 2 have a ground file that is near none of the map's models.
- 2 are `.xml` files made for a mod menu.
- 1 changes a building that's already in GTA V.

A map that does go in isn't the same as in GTA V either:

- Only one converted map fits at a time.
- Glass, leaves, railings and other see-through parts are left out, so windows are open holes.
- Doors don't open, and there is no sound or water.
- Lamps, furniture and other things that are GTA V's own are missing. A house can be almost empty.
- Some floors can be missing, so you may fall through them. Since 0.14.0, a map with a large floor like that is refused. The window doesn't say so for smaller gaps. The last screen does say when there was collision it couldn't place.
- Rooms can be very dark, also by day. Since 0.14.0, rooms that are still dark get lamps. We tried them in two houses. Ceilings and far corners can stay close to black.
- Ground can be plain gray, when the mod doesn't bring how it looks. Since 0.14.0. You can see under its edge where the map stands higher than GTA VI's ground.
- GTA VI's own cars and boats can stand inside the map, and a map over a road blocks the traffic.
- The place can stand on its own block of ground, above the ground of GTA VI. You can fall off its edge.
- On a very large map, big parts can be missing, and the window doesn't say so. The spot the window gives you can be a roof, and in 0.17.0 and older there may be nothing near it.

### Handling

- Grip isn't carried over in full.
- Every car in the game that uses those handling values changes.

## Not tested yet

We added one car, one ped and one map with the window and looked at them in the game, once. All three were there, and they came out of the mods folder clean. We didn't try:

- **Driving the car**, its doors, and its lamps at night. Don't expect it to feel like it did in GTA V. The cars we drove were made with commands.
- **A van or a small car from a mod that replaces one.** We tried a four-door car, a two-door car and a motorbike in the game, made with commands. All three drive.
- **The ped walking.** It only stood there.
- **Walking through the map.** It's a house. We were put down at two spots on the lower floor and one on the upper floor, and the floors held. We didn't walk around or use the stairs.
- **The other maps that go in.** They haven't been in the game.
- **Other spots for a map.** We only tried the spot the window fills in.
- **Animals and child-size peds.**
- **A `.rar` with a password.** Unpack it first and drop the folder.
- **Launchers other than larp**, with converted mods in the game.

[Tested in the game](tested-in-game.md) has what we did try.

## Change something first

You don't have to. **More options**, under the button, has these:

| Option | For | What it does |
|---|---|---|
| **Name in the game** | All but handling | The name you spawn it by. For a map it's the name in the list of your mods. Up to 15 characters for a car, van or bike, and 24 for a ped or a map. |
| **Shown name** | Cars, vans, bikes | The name players see |
| **Build on** | Cars, vans, bikes, peds | What the new one is built on |
| **Car to change** | Handling | The GTA VI car that gets the new values |
| **Color** | Cars, vans, bikes | One color for all of it |
| **Turn (degrees)** and **Lamps** | Maps | Which way it faces, and whether it gets lamps under the ceilings |
| **Keep the converted files** | All but handling | Puts a copy in your Downloads folder |

The window can also ask you something:

- **Which launcher do you play with?** Click yours. It only asks when it can't tell. If it picked the wrong one, click **Change**.
- **Where should it stand?** For a map. **Use this spot** is an open lawn. **Another spot** takes three numbers, x y z.
- **There are 3 mods in this file.** Tick the ones you want. A line you can't tick says why.

## When it says no

"This can't be added to GTA VI." comes with the reason, and **Try another file** takes you back. For these there is something you can do:

| It says | What to do |
|---|---|
| It's a script, and scripts for GTA V don't run in GTA VI. | Look for a [mod made for GTA VI](https://vicehook.com/mods/) that does the same. |
| It only has parts of a GTA V car, not a whole car. | Look for the whole car on the mod's page. |
| It only has clothes or hair, not a whole ped. | Look for an add-on ped. |
| It only moves GTA V's own objects around and has no models of its own. | Look for a map with its own models. |
| It changes a building or object that's already in GTA V. Only mods that add a new one work. | Look for a map that adds a new place. |
| No car, ped, map or handling file was found in it. | Check that you dropped the right file. A map made for a mod menu, in an `.xml` file, can't be added. |
| It's made for GTA V Enhanced. Get the version for Legacy. | Look on the mod's page. |
| Unpack this .rar or .7z first, then drop the folder. | Use [7-Zip](https://www.7-zip.org) if Windows can't open it. |

## When it was not added

Your mods are as they were, unless the window says something else.

| It says | What to do |
|---|---|
| Close the game, then press Try again. | The game has the files open. |
| Drive H: needs 2 GB free, it has 1 GB. | Make room on that drive. A ped needs 3 GB, a car or handling 2 GB, and a map 1 GB. In 0.16.0 and older a car needs 6 GB. |
| This map's ground or walls reach far past its models, so it can't be added. | Look for another map. Don't just take the ground file out: parts of the map may not be solid without it. |
| You could fall through this map, so it can't be added. | Look for another map. It has a floor with nothing under it, or a ground file that can't be read or is near none of its models. **Copy the details** says which. |
| This map is too large, so it can't be added. | Look for a smaller one. |
| About 2360 square meters of this map's ground are plain gray. | The map was added. The mod doesn't bring how that ground looks. If you don't like it, press **Undo**. |
| You can walk on about 2200 square meters of this map where nothing is drawn. | The map was added. Its buildings can seem to float above GTA VI's ground there. If you don't like how it looks, press **Undo**. |
| You have a converted map in already: old_house. Only one fits. | **Replace it** takes the old map out. **Undo** brings it back. |
| Your old map isn't back yet. | Press **Try again** to put it back. The window also says where a copy of it is. |
| The mod loader couldn't be downloaded. | Check your internet, then press **Try again**. |
| Something went wrong, and nothing was changed. | Press **Copy the details** and put them in [an issue](https://github.com/0x000NULL/vicerpf/issues). |

"The names of the game's files aren't ready yet" isn't an error. It takes a few minutes on a fast PC, once, and then it goes on by itself.

It's added, but you don't see it in the game? Go to [A mod doesn't work](mod-problems.md).

## With commands

The command line does the same and has more options: [cars](gta5-cars.md), [vans and motorbikes](gta5-bikes-vans.md), [peds](gta5-peds.md), [maps](gta5-maps.md) and [handling](gta5-handling.md).
