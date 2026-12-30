# Data files

How to change the numbers and lists the game runs on: vehicle handling, menus, map files and much more.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## Get one as XML

```bat
vicerpf convert "D:\Games\GTA6\data.rpf\data\vehiclehandling.zmt" -o mymod
```

This writes `vehiclehandling.zmt.xml`. Files that end in `.zmt`, `.zmap` and `.ztyp` all come out as XML.

Did you get a file like `ffa84d3f6db63be3.zmt.xml`? Then vicerpf has no name list yet. [Build the list](names.md#build-the-list), delete what `convert` wrote and convert the file again.

Change a value, save the file and [install the folder](how-a-mod-is-laid-out.md#build-and-install-it). If you only change a few values, use [a patch](patches.md). Then other mods can change the same file too.

## Names like _0x93DB5464

The game stores a hash for most names, not the name. If vicerpf knows the name it shows it. If not, you see `_0x` and the hash:

```xml
<_0x93DB5464>banshee</_0x93DB5464>
```

Leave those as they are. A name you guess has to be exactly right, or the file won't go back in.

## Add or remove an item

In a list, the parent has `n="7"` for its number of items.

- **At the end:** copy the last `<Item>`, change it and raise `n` by one.
- **Somewhere else in the list:** write the copy as `<Item new="1">` and raise `n` too. Items after it move up one place. If something points to them by number, it now points to the wrong one.
- **Remove one:** add `delete="1"` to its `<Item>`.
- **In a list with keys:** use `<Item new="1" key="...">`. It's refused when the game's table for that list is almost full.

Copy an item whole, with everything inside it. Don't change `type` or tag names. Since 0.10.0, an item with a hash map in it can be copied too. 0.9.9 can't do that, and `mod check` says so.

## Three kinds of file

You don't have to know which one you have, but it explains some messages.

| Kind | What you can do |
|---|---|
| PSIN | Change values, add and remove items. A few old ones only take changed values. |
| PSO resource | The same. Map files are this kind. |
| RBF | Anything. The whole file is written again. The menu layouts are this kind. |

## Check it

`vicerpf mod check` reads your XML the way the build does. If something can't go back in, it says so before anything is written.
