# Tested in the game

What was tried in GTA VI itself, on Xbox build 1.0.2.1. If something isn't listed here, don't count on it having been seen in the game.

## Every release

Before a release goes out, the finished program does this under larp. It does it twice. 0.17.0 and 0.17.1 did it once:

1. `mod loader` puts the newest mod loader in an empty mods folder.
2. `mod install` installs a mod with three changed billboard models from a `.zip`.
3. The game starts, and has to read all three without an error. The changed sign has to be drawn bigger.

This has passed for every release since 0.5.0:

| Version | Date | Mod loader |
|---|---|---|
| 0.18.0 | Dec 31 | v0.2.10 |
| 0.17.1 | Dec 29 | v0.2.8 |
| 0.17.0 | Dec 28 | v0.2.8 |
| 0.16.0 | Dec 26 | v0.2.7 |
| 0.15.0 | Dec 25 | v0.2.7 |
| 0.14.0 | Dec 25 | v0.2.6 |
| 0.13.0 | Dec 24 | v0.2.6 |
| 0.12.0 | Dec 24 | v0.2.6 |
| 0.11.0 | Dec 23 | v0.2.6 |
| 0.10.0 | Dec 23 | v0.2.6 |
| 0.9.9 | Dec 22 | v0.2.5 |
| 0.9.7, 0.9.8 | Dec 21 | v0.2.5 |
| 0.9.5, 0.9.6 | Dec 21 | v0.2.4 |
| 0.8.5 to 0.9.4 | Dec 20 | v0.2.4 |
| 0.8.1 to 0.8.4 | Dec 20 | v0.2.2 |
| 0.7.0, 0.8.0 | Dec 19 | v0.2.2 |
| 0.6.0 | Dec 18 | v0.2.1 |
| 0.5.0 | Dec 18 | v0.2.0 |

For 0.18.0 this was our own build of the released code, on one PC and a copied save. vicerpf made no `levels.rpf` for the mod, and the game read all three models from the small copy. A bad package was refused, and the game closed cleanly both times. An earlier build of the preview window, `vicerpf-app.exe`, also ran once this way. It installed the mod, the game read all three models, and **Uninstall** took it out again. All the game's files were the same as before.

For 0.17.1 this was our own build of the released code, on a copied save. The game also started twice with the add-on car from 0.17.0's test: once moved over from 0.16.0, and once installed into an empty mods folder. Both times the game knew the car by its own key, with its own text and handling, and it drove. A bad package was refused, and the game closed cleanly all three times.

For 0.17.0 this was our own build of the released code. The game also started twice with an add-on car: once with a car that 0.16.0 had installed and 0.17.0 moved over to its new way, and once with the same car installed fresh with 0.17.0. Both times the car's name, texts and handling were right, and it drove. A damaged package was refused.

For 0.16.0 this was a test build of that version. The game's pause menu and three of its tabs opened too, and the game closed cleanly both times.

## Each kind of change

| What | Seen in the game | Launcher | Date |
|---|---|---|---|
| [The small install](install-a-mod.md) of 0.18.0, without a new `levels.rpf` | An edited prop, an edited building and an edited car under larp. An edited prop, an edited sign and an edited car under VODKA. | larp, VODKA | Dec 27 to 29 |
| [The GTA V window](gta5-window.md) | One car, one ped and one map added with it, in one run. The car and the ped stood there whole. The map was a house, and the player stood on both of its floors. It had no lamp in it. | larp | Dec 24 |
| [Cars from GTA V](gta5-cars.md) | Three add-on cars on the Banshee, driven. Three cars had clear windows, plates on the body and head lamps that light the road. Their tail lamps stayed dark or glowed weakly, and two had a driver's door that didn't open right. | larp | Dec 22 and 23 |
| [A van and a motorbike from GTA V](gta5-bikes-vans.md) | One of each, driven. An earlier build of the bike stood on its nose the first time it was spawned. One van had no plate and blue streaks in its windows. | larp | Dec 22 and 23 |
| [Mods that replace a GTA V vehicle](gta5-car-commands.md#a-mod-that-replaces-a-car) | A four-door car on the Feroci, a two-door car on the Banshee and a motorbike on the Double, driven. All four doors of the four-door car opened. The tail lamps of both cars weren't red. The four-door car and the bike had no plate. | larp | Dec 24 |
| [Peds from GTA V](gta5-peds.md) | 30 peds from three mods, spawned in one run and drawn whole. Hair and cap logos were solid. | larp | Dec 23 |
| [A map from GTA V](gta5-maps.md) | A garage: the player stood on its floor, and it came and went by distance. A house with 7 rooms: each had its lamp lit at night, on the first visit and after going 480 m away and back. | larp | Dec 23 and 24 |
| [A map from GTA V](gta5-maps.md) | Since 0.14.0, two houses. The rooms were lit at night, also after going 500 m away and back. The player started outside, by the house. One house had plain grey ground around it. One of GTA VI's own boats stood in its kitchen, so we couldn't try the floor there. | larp | Dec 24 and 25 |
| [Copies of the game's own vehicles](gta5-car-commands.md#car-copy) | A car, a bike, a truck, a boat and a helicopter, driven. The copy of the Banshee kept its stripes. It took yellow paint, and so did the copied bike. | larp | Dec 23 |
| [Maps made step by step](gta5-map-commands.md) | A house and a footbridge, with their collision | larp | Dec 22 |
| [A prop from GTA V](gta5-props.md) | A footbridge, a garage door and some girders had the right shape, with the old props' textures | larp | Dec 23 |
| [Handling from GTA V](gta5-handling.md) | Seven of the converted values were right on the Banshee. With one converted file it took longer to stop and turned wider, and the top speed the game estimates went up, as the file says. | larp | Dec 22 and 29 |
| [Items in a data file](data-files.md) | A copied item was given to the player and showed in the weapon wheel | larp | Dec 20 |
| [A model](models.md) with more data than before | Drawn | larp | Dec 20 |
| [A copied map object](map-edits.md) | Drawn | larp | Dec 19 |
| [A text table](text-and-languages.md) with 2.67 MiB of Arabic | Read, and the menus used it. The game's font has no Arabic letters, so they showed as boxes. | larp | Dec 19 |
| [Speech](sounds.md) | A replaced line plays at its own loudness | larp | Dec 19 |
| [An animation](animations.md) from glTF | Played on the player and on a person next to them | larp | Dec 18 |
| [A model](models.md) from glTF | Drawn 1.5 times as big | larp, VIctory | Dec 17 and 18 |
| [A map object](map-edits.md) taken out | Gone, with its far-away versions | larp, VIctory | Dec 18 |
| [A map object](map-edits.md) moved | Drawn 8 m higher | VIctory | Dec 18 |
| [Loose files](loose-files.md) | A bigger sign and a new prop | larp | Dec 18 |
| [One loose file on Coroq](launchers.md#coroq) | The game's water with one height changed | Coroq | Dec 25 |
| [Text tables](text-and-languages.md) added and taken out | The game used the added one. With one of its own taken out, those labels were empty. | VIctory, larp | Dec 17 |
| [Changes that keep every size](loader-inside.md) | The game read them with its signature check left on | VIctory, larp | Dec 17 |
| `or_loader.dll` [next to vicerpf's loader](loader-inside.md) | Files from both were read | VIctory | Dec 17 |
| [Mods for LML and openrage-mod](install-a-mod.md) | Installed with vicerpf, and the game showed their changes | VIctory, larp | Dec 17 |
| [Two patches](patches.md) on one file | Both changes were there | VIctory, larp | Dec 16 and 17 |
| [Textures in a store](textures.md) | Changed, resized and added pictures showed | VIctory, larp | Dec 11 to 17 |
| [A sound](sounds.md) from a WAV | Played at the right loudness | VIctory | Dec 16 |
| [Translated labels](text-and-languages.md) | The pause menu and the map showed them | VIctory, larp | Dec 2 to 16 |
| [Live edits](live-edits.md) | Painted menu icons showed without a restart | VIctory | Dec 2 |

## Not tried yet

- Any mod under foxhound, GIMZZY's, Nerr or Kelvaroq.
- A mod under darner, by us. One person told us their replaced speech plays there.
- Mods on a PS5.
- Whether a sound you add plays. Replaced ones do.
- What's new in 0.18.0: a mod's own pack that goes in with the mod, added files and edited map data with the small install, the make of a car from GTA V, and the edge of a new picture for a leaf or a fence.
- 0.18.0 under a launcher other than larp, and a start of the game after a car was uninstalled with it.
- What's new in 0.17.1: a sound fitted into a pack that the game loads whole, a stereo sound packed again, an item that plays from another sound pack, the lower levels of detail of an edited model, the spot on a very large GTA V map, and the switches for `.asi` files and Lua mods.
- The edits that are new in 0.17.0: audio settings, navmeshes, motion matchers and the two `.zdatb` files.
- A ped with a picture inside its `.ydd`.
- The zion2 as the base for a car from GTA V.
- `--gta5` for a map from GTA V.
- The new parts for peds from GTA V, one by one: cut hair, clothes that go together, the mod's own bumps and shine, hands with the skin of the head, the cap's color behind its logo, and fewer triangles further away.
- The handling values that weren't read back. [Handling](gta5-handling.md#limits) lists the ones that were.
