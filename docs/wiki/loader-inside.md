# How the mod loader works

You don't need this page to use mods. It's for people who write launchers or other loaders, or who want to know what the DLL does to the game. [The mod loader](mod-loader.md) has the everyday part.

The loader never changes a file of the game. Everything on this page happens in memory. The code is in the [vicerpf-modloader](https://github.com/0x000NULL/vicerpf-modloader) repo.

## Rebuilt archives

The game opens `G:\common.rpf`. The loader has hooked `CreateFileW` and `CreateFile2`. If `mods\rpf\common.rpf` exists, the game gets that one. The same goes for texture stores.

The whole path below the game folder has to match, because two texture stores can have the same name in different folders.

The list of rebuilt files is made once, when the loader starts. If one of them can't be opened later, the game gets its own file and the log says so.

A mod can also bring an archive the game folder doesn't have (since v0.2.6). The game asks for an archive's attributes before it opens it, so the loader answers that too.

An `.rpf` that is empty or starts with zeros isn't used. A copy that stopped halfway can look like that.

## Loose files

For files in `mods\loose`, the loader hooks the game's `fiDevice::GetDevice`. The game asks it who holds a path like `common:/data/version.txt`. If a mod has that file, the loader answers with the game's own class for a folder on disk, pointed at the mod's folder. Every other path, and every write, goes on as before.

## Loose stream files

1. The loader puts each file from a `stream` folder into the game's streamer first.
2. When a game archive registers a file of the same type with the same hash, it gets the loose one instead. Models are matched by their 64-bit hash, because archives give them no 32-bit one.
3. A file no archive has is added when the game has registered its start-up packs, before it reads the cars (since v0.2.6). If those packs have no file of its type, it waits until the game has registered one, and then none for 2 seconds. Older loaders always waited like that, which was too late for a new car.

These files are read once, at the start. They're the 16-byte `RSC8` header and then the contents, not compressed. A file whose length doesn't match its header is left out. A compressed `.ztyp` crashed the game, so don't compress them.

If the game refuses a loose file, it keeps its own and the log says so (since v0.2.6). That happens with a file made for another version of the game.

The game can drop loose files when you load a save. The loader puts them back then (since v0.2.6). We've only seen that in our test program. In the game they stayed in the one load we checked.

## How it finds the game's functions

It searches for them by their bytes, not by fixed addresses. If it can't find one, that feature stays off and the log says so. The rest goes on working.

## How it gets in

Launchers for the Xbox version map the game's `.exe` themselves, so the loader waits for that with `LdrRegisterDllNotification`. Coroq maps the game before it loads the mods. So the loader first looks for a game that is already there (since v0.2.7). It reads the real entry point from the `.exe` on disk, and hooks the C runtime's start-up just after it. The first 14 bytes at the entry point stay as they were, because some other loaders check them (since v0.2.3).

If the `.exe` on the command line is damaged, the loader hooks nothing and the game runs without mods (since v0.2.4).

## The signature check

The game checks a signature when it opens an archive. A rebuilt archive usually doesn't match anymore, and the game would stop there. The loader changes one instruction in memory so the check always passes.

It leaves the check on when it can (since v0.2.0). If your changes keep every file's size, vicerpf writes them in place and the signature still holds. It lists those archives in `mods\rpf\vicerpf-signed.txt`. When every rebuilt archive is on that list and hasn't changed since, the check stays on.

Set `VICERPF_MODS_SIGNATURE` to `on` or `off` to decide it yourself. With `on`, the game stops at a rebuilt archive whose signature doesn't hold.

Loose files don't need this at all, except a whole `.rpf`.

## The log

`mods\vicerpf_mods.log` has the rebuilt files, the hooks, every redirect of a rebuilt file, the first 2,000 of loose files, the first 400 archives and stores the game opened, and the first 200,000 reads of rebuilt archives. [`vicerpf mod reads`](mod-problems.md) turns those reads into file names.

It can't see VIctory's DirectStorage reads. For those, start the game with `victory play ... --set VICTORY_DSTORAGE_LOG=<file>`.

## Next to other loaders

- With two copies in the mods folder, the second does nothing and writes `vicerpf_mods-second-copy.log` (since v0.2.5).
- With `or_loader.dll` in the same folder both work. If both have the same file, the game reads or_loader's. `vicerpf mod list --game "D:\Games\GTA6"` names those files.

## Limits

- We have run it in the game under larp, VODKA and VIctory. Under Coroq we have only tried one loose file.
- It's meant to work on a PC version too, but there isn't one yet to try it on.

The entry point change, drive G: under VODKA and the damaged `.exe` check come from VicePeds' patch (MIT). Thank you!
