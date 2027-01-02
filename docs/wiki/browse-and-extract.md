# Look inside the archives

List what's in the game's archives, read a file and take files out. None of these commands change the game.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

You can do the same with the mouse in [the window](window.md).

## The commands

| Command | What it does |
|---|---|
| `vicerpf info` | Shows one archive: its platform, how many files it has and how many have a name. |
| `vicerpf ls` | Lists the files of an archive. `-r` also lists the files of the archives in it. `-l` adds sizes and how each file is stored. |
| `vicerpf cat` | Writes one file to the screen, decrypted and unpacked. `--raw` gives the bytes as they're stored. `--loose` gives a model or texture dictionary the way a [loose file](loose-files.md) needs it. |
| `vicerpf extract` | Takes files out as they are in the game. To get PNG, XML and other files you can edit, use [convert](convert.md). |
| `vicerpf mount` | Shows the whole game folder as a drive you can only read. |
| `vicerpf toc` | Writes the archive's decrypted file table, for a hex editor. |

## Write a path

A path is the archive, then the folders inside it, then the file:

```bat
vicerpf cat "D:\Games\GTA6\common.rpf\data\version.txt"
```

An archive inside an archive works the same way:

```bat
vicerpf ls "D:\Games\GTA6\data.rpf\data\lang\american_final.rpf"
```

A folder inside an archive isn't a path. `vicerpf ls "D:\Games\GTA6\common.rpf\data"` ends with an error that says `data is not in common.rpf`. List the whole archive, or use `extract` with a pattern.

## Take files out

```bat
vicerpf extract "D:\Games\GTA6\common.rpf" -p "data/vehicles/*" -o "D:\extracted"
```

This writes 10 files to `D:\extracted\common.rpf\data\vehicles`.

- `-o` is the folder to write to. Without it that's `out` in the folder you're in.
- `-p` is a pattern. `*` stands for any text and `?` for one character.
- The pattern has to match the whole path inside the archive. `version*` finds nothing, because the file is `data/version.txt`. Use `*version*`.
- An archive inside the archive is written as one `.rpf` file. Add `-r` to get the files in it instead.
- Since 0.16.0, a file that is there with other contents stays as it is. Add `--overwrite` to write over it.

For an archive in a subfolder, like `pack\story000\story000.rpf`, the folders start at the archive's own name. [How a mod is laid out](how-a-mod-is-laid-out.md) says what to do about that in a mod.

## Read the long list

```bat
vicerpf ls -l "D:\Games\GTA6\data.rpf\data\lang\american_final.rpf"
```

```text
1824  736  7c9000 -Z1  0018a952 0d5994346afc86f0 data.rpf/data/lang/american_final.rpf/csc_mlm_dlvr3.zldbmt
```

From left to right: the size, the stored size, where it starts in the archive (in hex), how it's stored, two numbers from the file table and the path. `E` means encrypted. `Z1` means packed in one piece.

## Open the game as a drive

```bat
vicerpf mount "D:\Games\GTA6"
```

It takes about 30 seconds to start. Leave it running, and in a second terminal type:

```bat
net use V: http://127.0.0.1:8090/
```

Now you can open drive `V:` in Explorer or any program. Press Ctrl+C in the first terminal to stop.

- `--port` picks another port than 8090.
- Only your own PC can reach it.
- Windows needs its WebClient service for this. It refuses files over 50 MB until you raise `FileSizeLimitInBytes` in that service's settings.
- On macOS, use **Go > Connect to Server** in the Finder. On Linux, use `gio mount dav://127.0.0.1:8090/`.

## Limits

- A file whose name isn't known shows as 16 hex digits. See [Names and hashes](names.md).
- Files you take out are the game's own work. Keep them for yourself.
