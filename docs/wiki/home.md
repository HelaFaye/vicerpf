# vicerpf wiki

vicerpf opens GTA VI's archives. You use it to install mods, look inside the game's files, change them and make mods of your own. It has a desktop window and a command line program.

It's free and open source. It works with the Xbox Series build 1.0.2.1 of the game. Your game folder isn't changed: mods go into your launcher's mods folder.

## You want to play with mods

1. [Install vicerpf](install.md). You download one zip and unpack it.
2. [Install a mod](install-a-mod.md). You give vicerpf the mod's zip and start the game.
3. Got more than one mod? [Load order](load-order.md) says which one wins.

Not sure where mods go for your launcher? See [Launchers](launchers.md).

Is the mod an `.asi` or `.lua` file, or does its page say it needs ViceHook? Then it isn't for vicerpf. [ViceHook's wiki](https://github.com/0x000NULL/vicehook/wiki) shows how to install it.

## Something doesn't work

1. Look in [A mod doesn't work](mod-problems.md). It has the messages and what to do about each one.
2. Still stuck? [Open an issue](https://github.com/0x000NULL/vicerpf/issues) with the message, your vicerpf version and your launcher.

## You want to make a mod

Start with [Your first mod](first-mod.md). You change one picture in the pause menu and see it in the game. [How a mod is laid out](how-a-mod-is-laid-out.md) lists every kind of file you can change, with a page for each.

## You have a GTA V mod

[What converts and what doesn't](from-gta5.md) says what you can bring over. The easy way is to [drop it on the window](gta5-window.md). Since 0.12.0.

With commands you have more options. Follow the guide for it:

- [Add a car](gta5-cars.md)
- [Add a van or motorbike](gta5-bikes-vans.md)
- [Add a ped](gta5-peds.md), a person for the game's streets
- [Add a map](gta5-maps.md)

You need vicerpf 0.11.0 or newer for these four.

## You want to look something up

- [The window](window.md) shows how to find, open and save the game's files.
- [Look inside the archives](browse-and-extract.md) and [Search](search.md) do it from a command line.
- [Convert files](convert.md) lists what each kind of file turns into.
- [Names and hashes](names.md) explains the numbers you see instead of names.
- [Compare two builds](compare-builds.md) shows what a game update changed.
- **All commands**, in the menu under Reference, lists every command with its options.
- [The RPF9 format](../FORMAT.md) says how the archives are built.
- [Call it from a program](../TOOLS.md) has the exit codes and the JSON.
- [Rust and Python](rust-and-python.md) reads the archives from your own program.
- [Limits](limits.md) and [Tested in the game](tested-in-game.md) say what works and what doesn't yet.
- [Words](words.md) explains the words these pages use.
