# vicerpf reference

The whole of what vicerpf does, beyond the [README](../README.md)'s first mod and command list.

## Names

The archives store two hashes of each name (MurmurHash3 and joaat), not the name. `names build` reads
the executable, the package's loose files and every entry's contents for strings that hash to an entry,
then tries the start of one known name joined to the end of another (`n07_w13_005` + `_slod_children3`),
the wrappings names put around other names (`clothsim_<model>_cloth001`, `<part>_lod2`) around every
known name, names that differ from known ones only in their numbers (`navmesh[12][40]`, `tw2_17`,
`tw5_14_instances_12`) or in one single letter (`int_con_2_gfa_e17` from `..._w17`), the parts of names
in one archive joined, and every 32-bit number in decimal (occlusion files are named so). It runs these
rules again until a pass adds under 100 names. The
list goes to `names.txt` in your local app data folder (`--names` or `VICERPF_NAMES` to choose; a
`--names` file that does not exist is an error, except for `names build`, which makes it); it is
built from your copy and never shipped. Entries without a name show as 16 hex digits plus their type's
extension.

Name lists from other projects can be merged in: `names build <dir> --add list.txt` keeps every string
in the file that names an entry (any layout: one per line, `name<TAB>note`, `0xHASH name`).
`--no-scan` skips reading the archives' contents. `names stats` also counts named entries whose joaat
column disagrees with the name, which should stay 0.

**Texture names.** A texture store keys each texture by the name64 of its name, but for most textures no file holds
the name. `vicerpf names textures <game>` does two things. It adds the real names the game builds from two words of
other names (`caddy_livery`, `freightcar_decal01`: every pair of known name words joined by `_`, kept when a store
holds its hash) to the name list: 480 on Xbox 1.0.2.1, 23 of them for the 11,166 vehicle textures. Then it labels
textures by where the game uses them and writes the labels to `texture-labels.tsv` beside the name list: a vehicle
sticker or livery by the vehicle (or category file) whose metadata names it, `jet/sticker_6`, counted in the order
of the records in vehicle_metadata's `_common/stickers.zmt` and `_common/liverys.zmt`; and a texture a vehicle model
names by that model, `jet_hi/texture`, with `(+N)` when N more owners use it. On 1.0.2.1 it labels 7,662 textures
(5,195 stickers, 2,466 by model) in about a minute. A label isn't the texture's name; the hash stays beside it. The
viewer shows `jet/sticker_6 de78289907531ad3`, and `convert` names the PNG `jet.sticker_6.de78289907531ad3.png`, which
`mod pack` reads back by its last 16 hex digits. The labels need the entries' names, so run `names build` first.

`names export <file>` writes your list in ViceViewerVI's layout (`name<TAB>source` lines, gzip when the file ends in
`.gz`): names only, nothing from the game, so you can share it with other tools. Without options it writes the names
no list under the `third_party` folder of the data folder has. `--all` writes every name with its source, and
`--missing-from <list>` writes only what yours adds to that list.

`names build` also downloads ViceViewerVI's public name list (MIT, `src/names.txt.gz` of
github.com/rpfexplorer/ViceViewerVI) and keeps the names in it that match an entry, in your own list
only; `--offline` skips it. That list gives its source for each name: 855,930 of its 887,445 come
from the Xbox file list of OpenVI-CE (github.com/OpenVI-CE-Team/GTA6-StringsDatabase), whose work most
known names are. On Xbox 1.0.2.1 (1,255,039 entries) `names build` names 95.5% of entries
with 0 joaat mismatches (`--offline`: 79.9%, from the package alone and the rules below). Still unnamed then:
scripted speech (30,644 files) and the text tables of the same conversations (652 names in 13
languages), whose names no file of the package holds as text: the scripts refer to them by hash.

**vicerpf's own list.** [names/vicerpf-names.tsv.gz](../names/vicerpf-names.tsv.gz) is the list `names build
--offline` makes from Xbox 1.0.2.1 alone, MIT licensed. Each line is `name<TAB>how`: the game file the
name was found in as text, or the rule that made it (`number`, `letter`, `join`, ... listed in
[names/README.md](../names/README.md)). Its rule is strict: names come only from the game's own files
and from rules checked against the game's own 64-bit hashes. Nothing in it comes from another
project's list. Scripted speech names come from `tools/speechsearch`, which builds them from the game's
own words; the build checks each one again by hash. To make it again:

```
vicerpf names build <game> --offline --names new.txt --with-source vicerpf-names.tsv.gz
```

Start from a list that does not exist yet (`new.txt` here), so every name gets its way. It took
about 16 minutes with 0.6.0. Building a list got faster in 0.16.0, and it has not been timed since. It uses
about 1 GB of memory, and names 1,002,997 of the 1,255,039 entries (79.9%, 0 joaat mismatches).

**OpenVI-CE's database.** The fullest list of GTA VI file names is OpenVI-CE's GTA6-StringsDatabase
(https://github.com/OpenVI-CE-Team/GTA6-StringsDatabase, (c) OpenVI-CE, all rights reserved: read its
LICENSE and NOTICE, and credit OpenVI-CE wherever you use it). vicerpf does not ship or download it.
With your own clone merged into your own list,

```
vicerpf names build <game> --no-scan --offline --add GTA6\ArchiveItems\levels.txt --add ...   # every .txt, pack\ too
```

1.0.2.1 is named to 98.3% (1,233,107 of 1,255,039 entries, 0 joaat mismatches). That figure is their
work: of the 1,001,899 names in the resulting list, 10 are not in their database.

`names export names.txt.gz` writes the list in ViceViewerVI's layout (`name<TAB>source`, gzip) for other
tools. By default it writes only the names that no list under `third_party` in the data folder holds
(any `.txt` file at any depth there is read as a list: a third party's names, whose licence may reserve
all rights, are not passed on as vicerpf's); `--all` writes every name, each with its real source, the
file of the third-party list that holds it or `vicerpf names build`. `--missing-from <their list>` also
keeps only the names that list lacks (on 1.0.2.1: 76,803 of 963,159). The file holds names only, which
are strings from the game's files: whether to publish it is yours to decide.

`ls -l` columns: size, stored size, offset, storage (`E` encrypted, `Zn` a chunk table of n chunks, zlib or
stored), joaat column, trailer digest, path. The JSON listing adds `chunk_format` (2, 3 or 4),
`chunk_sizes`, `chunk_stored` (per chunk: stored, pad, codec) and `lead` (the zero bytes ahead of the
chunks: 16 for a resource).

## Browse

`vicerpf tui <game folder or archive>` is a terminal browser: folders and archives on the left (nested
archives open like folders), the selected entry on the right (text, or a hex dump), `/` to filter the
folder, Space to mark entries and `x` to extract them (to `out`, or `-o`; a file that is there with other
contents stays, unless you started it with `--overwrite`), arrows or h/j/k/l to move,
`q` to quit. An archive or a folder below the game folder is extracted with its folder in front
(`out/pack/story000/...`), so `mod check` and `mod pack` take what it wrote.

## In the browser

`web/` is vicerpf for the browser: pick the game folder (and your names.txt) in a page and browse,
preview and extract without installing anything. A worker reads your files a range at a time and a
WebAssembly build of vicerpf-core decodes them; nothing is uploaded. See web/README.md.

## Desktop app

`vicerpf gui <game folder>` opens a window (the system WebView: WebView2 on Windows, WKWebView on macOS;
the web browser on Linux, or with `--browser`; `--work <folder>` says where staged changes are kept) for the whole package: archives as folders, the
texture stores beside them (`data/ttdb/**/*.ttpf`) at their places in the game folder, search by name, by a
texture's hash (8 or more of its hex digits, `0x` or not: the store it is in opens with that texture shown) or
(**Text**, with the full-text index of `vicerpf search`) by the text inside entries, each hit with the line
that matched, and a preview of each entry: texture dictionaries and stores as a grid of images (BC6H and the
float formats at an exposure an **Exposure** slider sets, -8 to +8 stops, tone mapped x / (1 + x)), sounds with
players, text tables as an editable list, PSIN data,
PSO resources (map files among them) and RBF0 layouts as XML in an editor (**Stage edits** stages the
`.xml`; values change, and items are added to an array or a map by copying an `<Item>` and raising
`n`, as for `mod pack`), models (`.zdr`, `.zdd`, `.zft`, a vehicle with its wheels) in a 3D view (WebGL2:
drag to turn, wheel to zoom; **Export glTF** gives the file `convert` writes), text, and hex. A store's texture is replaced as a dictionary's
(Replace... or a dropped PNG or DDS); a store itself is not extracted or replaced whole (its row has no
Extract, Replace... or drag). A resource (a model, a texture dictionary, ...) also gets **Extract with RSC8 header**: the
entry as a loose streamed resource, as `cat --loose` writes it (`/api/raw?p=...&loose=1`; `/api/info` gives its blocks'
exact sizes, the resource location's first two words and the 16-byte header under `resource`). Extract with the buttons or by dragging an entry out of the window (the page
puts a download address into the drag; checked in headless Chrome only as the drag's data and that the
address gives the entry's bytes, not that WebView2 or WKWebView hand it to the desktop, which may not take
it); replace by dropping a file on a texture's picture (PNG or DDS), on a sound (Ogg Opus, or WAV for a PCM
sound) or on an entry (the JSON of a text table, the edited XML of PSIN, PSO or RBF0 data, or the raw file). A PNG or a DDS dropped on a whole
entry, a file of the wrong kind on a texture or a sound, an image of another size than its texture (a
DDS also of another format), any file that `mod check` would refuse for a whole entry (a text file on a
texture dictionary, say), an XML, JSON or sound file that does not go back into its entry (taken back as
`mod pack` takes it: a stale `n`, an item it cannot copy, a value out of range, a line and its reason) and
any file on a store are refused when given, in one sentence that says what the entry takes. A whole file is also refused
while any edit of its entry is staged: an XML, a JSON, a sound, or a file for one part (a texture, one of several sounds).
A text table's JSON and a file for one part are refused while a whole file for the entry is staged. Remove the staged one
first. An XML, or the sound of an entry with one sound, is taken after a whole file: a build puts it into that file. That whole file can't be removed while an XML made after it is staged, because the XML holds
all its values: remove the XML first. An entry shown by its hash and a file put into the work folder by the entry's name (or
the other way round) are the same entry. The list of staged files and the open editor use the name that the window shows, for both.
If both names are in the work folder, each keeps its own line, and a build puts in the raw file first and then the edits.
The open editor loads again when you replace or remove its staged file; text you typed and did not stage stays, and a message
says that staging it puts back the version it was made from. An edit is refused when the whole file staged for its entry
changes while the edit is checked. A new label for a text table is refused when it is there already, also by its hash or in
other letter case.
Staged changes are listed in the Changes panel (the x removes one; they stay there
after a build, so a second build repeats them) until **Build and install** makes them a mod (its name, version, author and
description from the fields above it) and installs it with the mod manager (below); **Check** reads them
as `mod check` does first, and the toast says which folder it went into and that the mod loader there
is how the game gets it; a build that fails says why and installs nothing. Below the staged changes,
**Install a mod...** installs a mod you downloaded, from its `.zip` (`mod install`, below). You can pick more than one.
Dropping a `.zip` anywhere in the window does the same, also on an entry: a zip is a mod there, never a replacement.
They install one after another, and the panel keeps what happened to each: the mod's name, the warnings `mod install`
prints (`conflict: ...`, a file it left out), or why it was not installed. A failed install changes nothing. A mod for
another game version is a question with **Install it anyway** and **Cancel**, as `--force` is in a terminal. Any other
file dropped where nothing takes it is refused with a message, and the page stays open. Files dropped together with a
zip are not installed, and the panel names them. If you close the window while the installed mods change, it says so,
finishes the change and then closes. If the change hangs, the title says after 30 seconds that you can close the window
again to stop it. The next `vicerpf mod` command that changes the mods puts right what was left.
A zip it was still reading or had not started on is not installed. The panel then lists the
installed mods (`mod list`), each with up and down buttons (`mod order`) and an **Uninstall**
button (`mod uninstall`: the mod goes and the archives it went into are rebuilt from the others), and
**Redeploy all** (`mod redeploy`); **Live** keeps the staged changes in step with the running game (`mod
live` into the mods folder with the installed mods; turning it off gives them their own archives back).
If the game has an archive open that no installed mod uses any more, the panel names the file and says to close the
game and redeploy.
The **Tools** panel runs Verify, Verify deeply, Compare with another build (`diff`, the other build chosen
in the system's folder dialog on Windows, as the older one), Build name list, Build search index and Build
reference index. These, Check, Redeploy and Live are jobs: the window starts `vicerpf` again with
arguments it makes itself (this game folder, its work and mods folders, the executable and name list it
was started with; nothing the page sends but which job, and for diff a folder that must be a game folder),
shows each one's output as it comes and its end, and Stop ends one (Live by closing its input, so it
cleans up as Ctrl+C makes it do). It is served on 127.0.0.1 only. The page is served with
a token made at each start, every `/api/` request must carry it, and a request is refused (before its body
is read) when its Host is not this server's own address, its Origin is another page, or its body is longer
than the route takes (16 GB for a mod's zip, which goes to a temporary file as it arrives, not into memory); a path the page names (a staged file) must be relative and stay below the work
folder (no trailing dot or space, no device name such as `CON`, as for a mod's name); every reply forbids
framing the page (a page of another site cannot lay it under its own text and take the clicks). A program that fetches the page can read the token: this keeps out other web pages and blind
requests, not other programs of the same user. `--serve` only serves it, for any browser.
`--serve --stop-on-stdin-close` is for a program that starts the server: to end it, close its standard input. The server takes no
new change then, finishes the one it is making to the installed mods (for up to 15 minutes, then it stops it), removes its
temporary files and exits.

At the top left you pick the page: **Player** or **Files**. The window opens on Player the first time, and after that on
the page you were on last. **Files** has the tree, the search and the previews. **Player** has one list of the mods in your mods folder, each
with a switch:

- Archive mods, which vicerpf installed. The switch does what `mod off` and `mod on` do (below), and **Uninstall** what
  `mod uninstall` does. You press Uninstall twice.
- `.asi` files. Off renames the file to `<name>.asi.off`, which ViceHook doesn't load. A file that ends in
  `.asi.disabled` shows as off too. ViceMenu and Kerosene use the same keys, so turning one on turns the other off. Loaders
  that only run other mods, such as ViceLua, are not in the list.
- Lua mods of ViceLua, the folders in `scripts` with a `main.lua`. The switch writes to `ViceMenu.ini`, the same as the
  switch under Mods in ViceMenu. Luau, JavaScript and .NET mods are not in the list.

Only archive mods have an Uninstall button. To remove an `.asi` mod, delete its file from the mods folder. To remove a Lua
mod, delete its folder in `scripts`. The page names the mods folder under the list.

Close the game first. While a launcher or the game is open on the PC, the switches, **Uninstall** and **Install a mod...** on this page change nothing and say
which program is open. A mod that ViceHook left
out after a crash shows as off, and you turn it on again in ViceMenu, under Mods. **Install a mod...** takes a mod's `.zip`, and so does dropping one on the page.

The window asks once which launcher you play with: VIctory, larp, darner or VODKA. It asks on the Player page and in the Changes panel, and
at the latest before Build and install, Live or the mod loader's buttons put anything into a mods folder. Those wait
until you pick. Until then the list under Installed mods is of VIctory's folder. If there are mods in it already, the
order buttons, Uninstall and Redeploy work on that folder. If there are none, and no archive is left from an earlier change, Redeploy does nothing. The pick is kept in `gui-launcher.txt` beside the name list, and Change under Installed mods
changes it. For VODKA it asks for the folder with `vodka.exe` in it, and uses `mods` beside that file, or `LARP_MODS_DIR` when that is set. For darner, 0.19.0 and newer have
**Another folder...**: pick the folder with `darner.exe` in it, and they use `mods` beside that file. **Usual folder** goes back. We haven't tried that folder in the game yet. On Windows it
asks with the system's folder dialog. On Linux and macOS you type the path. When the launcher's folder is gone at the
next start, the window asks again. It does not change while Redeploy or Live runs. If you change it in
another tab, a page that still shows the old folder does nothing there and loads the list again. With `--mods` or `--layer` it does
not ask and does not change. The other commands do not read the pick. With `--serve` nothing has to be picked first:
mods go into VIctory's folder until someone picks. A program that asks for the launcher itself starts it with
`--serve --ask-launcher`. The server then puts nothing into a mods folder before one is picked (`POST /api/launcher?id=larp`), and
every change has to name the folder the program shows (`root=`), as the window's page does. For VODKA the program sends the
folder with `vodka.exe` (`folder=`), because the server opens no dialog for it. It also starts on a PC with no launcher's folder.

On Windows a double click on `vicerpf.exe` opens the same window, so a mod can be made without a
terminal. It opens the game folder the program is in (or under), else the one chosen last time, else it
asks for it once with the Windows folder dialog and remembers the answer (`gui-folder.txt` beside the
name list); a folder counts as the game folder when it holds `game_scarlett_master.exe` and at least one
`.rpf`, and Cancel closes the program. When there is no name list yet (the first start), the window opens at once with
hashes for names and builds the list behind it, as a job (`names build --quick-first`). A line at the top says how far it
is. The first names (vicerpf's own list and ViceViewerVI's public one) are ready after a few seconds, and nearly all of them
after about 5 minutes on a fast PC. **Show them** puts them in without a restart. Then the job reads the archives for the last
names, and the button comes back once when they are there. That part runs on half the threads, in Windows'
background mode, and the line at the top says that it runs. Closing the window stops that, and the next start goes on
with it. Mods can be installed meanwhile. A list the build has not finished is marked
in a file beside it (`names.txt.part`): when the window closes half way, the next start uses the names there are and builds
again. Only one build writes the list at a time; a second one waits for it. When a build fails, the line says why
and has **Try again**. The console shows `reading the archives ...` and is hidden when
the window opens (under Windows Terminal, the default on Windows 11, it is minimized instead; closing
it closes the app). In the window a texture is replaced only by a PNG or a DDS (a DDS only of the
texture's own size and format; the message says what the texture is) and a sound only by an Ogg Opus
file (a PCM sound by a WAV file), checked when the file is given; a PNG and a DDS given for one texture
replace each other. A replaced texture shows its new picture (a DDS's level 0, where its format has a PNG
form), and its PNG button still saves the game's own. The Changes panel says so whenever the mod loader is not in the mods folder,
or is too old for an installed mod that adds a pack of its own (the game then stops at start), and
**Build and install** says it again: without `vicerpf_mods.dll` the game doesn't use the rebuilt archives.
When that file lies beside the running program (release zips up to 0.3.4), the warning's button **Copy the
mod loader here** copies it into the mods folder (making the folder) and the warning goes away. Otherwise the
warning has **Download the mod loader**, which downloads the loader release this vicerpf names from
[vicerpf-modloader](https://github.com/0x000NULL/vicerpf-modloader) and writes it only when its SHA-256 is the one
built into vicerpf, and **Choose vicerpf_mods.dll...**, which copies a file you choose (a file that is not the
loader is refused). `vicerpf mod loader [--mods <folder>]` does the same from a terminal: it asks before it
downloads (`--yes` doesn't ask), and `--from <file>` takes a loader you have, and refuses any other file. From 0.4.0 the release zips do not
carry the loader; it is built and released, with its proof of origin, in its own repository.

**Native app (a preview, since 0.18.0).** `vicerpf-app [<game folder>]` (app/, on egui) is a second window, in the same zip. The WebView
window above stays the one that `vicerpf gui` and a double click on `vicerpf.exe` open, and `vicerpf-app.exe` opens this one. It can do
most of what the other window can. What it can't do yet:

- dragging a file out of the window (use **Extract**)
- on Linux and Mac, dropping a file on one texture or one sound: there it counts for the whole entry (use that one's **Replace…**)

These are there since 0.19.0, 0.18.0 doesn't have them: the search box over the tree (search is under **Tools** there), the filter
for the textures of one entry, finding a texture by its hash, saving or replacing one sound, and dropping a file on one texture or
one sound. The window that `vicerpf gui` opens has them in 0.18.0 too.

Keep both files from one zip in one folder. The app starts only the `vicerpf` beside it, and only when it's the same version. If it isn't,
the app says so and changes nothing. It starts `vicerpf gui <game folder>
--serve --stop-on-stdin-close --ask-launcher` as its backend and calls the same local API, so vicerpf reads the package and the app only
draws. If you close the app while the installed mods change, the window says so and goes when that is done. After 5 seconds you can
close it again: then vicerpf finishes on its own (see `--stop-on-stdin-close` above).
It needs a working graphics driver. Without one it says so and names the other window, which works without.
It was tried on Windows x64 only. On Linux and Mac nobody has opened it yet: its automatic tests pass on Linux and on Macs with an
Apple chip, and for Intel Macs and Windows on ARM it was only built. On Linux it plays sound through ALSA (`libasound.so.2`).

**First run.** Started with no folder, it asks for the game folder (**Browse…** picks it) and keeps it for the next
start (`app.json` in the vicerpf data folder). With no name list yet, it offers to build one in the background: from
the game's files only, or with ViceViewerVI's public list added, which is a download from GitHub and only happens
when that button is clicked. You can go on working meanwhile. When names are ready, **Show them** at the top reads them into the open window,
and each tab starts from the new paths. On Windows neither the app nor its backend opens a console window.

- **Browse**: a search box over the package as a tree. It finds entries as you type: by name, by a texture's hash (8 or
  more of its hex digits, with or without `0x`), or by the text inside them, which needs the search index (**Build the search index** starts that job). A hit opens the entry, a texture's hit opens
  its store with only that texture, and an empty box shows the tree again. Then each entry's preview, as in the window above: texture dictionaries and
  stores as a grid (a filter by name, in a store by hash too, PNG, Replace…, an Exposure slider for HDR formats), text tables as an editable list (Add a
  label…, Stage edits), PSIN, PSO and RBF0 entries as XML in an editor (Stage edits, Back to the game's; the XML is
  the staged whole file's when there is one, as a build puts the edit into that file), models in
  3D (drag to turn, wheel to zoom, Export glTF; the picador in about 0.9 s), Hex, Extract, Extract with RSC8 header (a resource), Extract as XML or JSON,
  Replace…, Used by, and a plugin's output. A sound pack is a list of its sounds, each with a button that saves it (**WAV**, **XMA** or **Ogg Opus**, the
  file `convert` writes) and, for PCM and Ogg Opus, Replace…. A file dropped on the window replaces the entry. On Windows, dropped on one
  texture or sound, it replaces that one, which has a frame while the file is over it. Tab puts two spaces into the XML editor. Text you typed and did not stage stays when you open
  another entry. The tree marks its entry with a `*` until you stage it.
- **Changes**: the staged files, the mod's name, version, author and description, Check, Build and install, Live,
  the installed mods with their load order and Uninstall, Redeploy all, and the mod loader (Download or Choose).
  **Install a mod...** installs downloaded .zip mods, and so does dropping them anywhere on the window, one after another.
  A zip dropped while the archives are read, or before a launcher is chosen, waits and is named until then. A mod made for another game
  version is asked about first. Close the game before you change your mods: while it is open the app refuses to build,
  install, uninstall, move or redeploy one. Only Live is for a game that is open. If you close the window before every zip is installed, it names the ones that are not.
- **Tools**: search by name or by the text inside entries (a hit opens in Browse), and the jobs: verify, the name
  list, the search, reference and map indexes, compare with another build, each with its log and Stop. A job that failed says so, with its exit code.
- **Sound**: find a sound pack, see its name (a radio song's artist and title when `credits.tsv` in the vicerpf data
  folder lists it) or why it has none (594 of the 3,008 music packs are known only by their hash), each stream's
  waveform over its spectrogram, play one, save or replace one (the same buttons as in Browse), or **Play the layers together**: a music pack's channels are its layers
  (the pause music's 8 stems, for one), started on one clock, each with a box that mutes it. The backend decodes
  (`/api/pcm`).
- **Map**: every entity of the game's map files, 2,628,003 in 157,050 map files of 1.0.2.1, each a point at its
  position, coloured by its file's layer (hd, lod, slod or other; each can be switched off). **2D** looks from above:
  drag to move, wheel to zoom, and a click on an entity shows its archetype, layer and position, highlights its point,
  and **Center on entity** recentres the active camera on it; **Open its map file** shows that file's XML. **Jump to map
  file** accepts a full archive path or filename fragment; choose a match to enable its layer, isolate that file's entities
  and fit the view to its bounds. **Show all** returns to the whole map. **Jump to coordinates** accepts game-world
  `X, Y` or `X, Y, Z`, separated by commas or spaces; omitted Z defaults to zero. It centres the 2D or 3D camera
  on that position, clears file isolation and enables all four layers. Pan or zoom to adjust the initial surrounding view.
  **3D**: drag to turn, right-drag to move, wheel to zoom. The points are drawn with
  wgpu from one buffer. Here (RTX 5060 Ti) the map opens 0.23 s after the backend is ready, and 100 frames of
  panning take 3.1 ms a frame on average (6 ms at most; `VICERPF_APP_MAPTIME=<file>` measures it). It reads
  `map.bin`, which **Build the map index** or `vicerpf map build <game folder>` writes once (1 min 43 s here, 69 MB).
  The PS5 build 01.002.001 gives the same count, 2,628,003 entities in 157,050 map files (a run by the author of #30, not by us).
  Models are not drawn, only their places. Under a clicked entity, **New place** and **Move here**, **Copy here**
  or **Delete** edit its map file: the edit goes into that file's XML in Changes (the one already there, else the
  file's own), and Changes builds it into a mod. A copy gets an ID of its own, keeps its model's name64
  (`_0xC8A7B90A`) and leaves out the extensions of the entity it copies. A move or a copy also grows the map
  file's two boxes to hold the entity (30 m around it, and its LOD distance for the box it streams in from), so
  the file's boxes stay true. An added entity is drawn in the game (the fifty-first launch, 2026-12-19); the
  copies tried before 2026-12-19 changed `_0xC8A7B90A` and were not drawn.
  A copy starts as the file's last entity without extensions and then takes the copied entity's values, so it
  can go into any file whose entities aren't all extended (until 2026-12-19 a file whose last entity had
  extensions was refused). Deleting an entity that has a low-detail version (a parent in a `_lod` file) is not enough on its own:
  the game then draws the low-detail version, placed by its instance matrix in the `_lod` and `_slod` files,
  not by its position. Move those matrices away too (their last column is the position). `vicerpf map export <game folder> --out placements.csv` writes every
  entity of `map.bin` as a line: world x, y, z, the model's name and joaat, the layer and the map file (2,628,003
  lines in 5.6 s here; 119,786 models have no name in the list yet, so only their hash).
- **World**: one map tile (512 m square, 752 of them) at a time: its collision (the triangle meshes; spheres,
  capsules, boxes and cylinders are counted, not drawn), navmesh, lights (from the map's light files: position,
  colour, range), water (the sea, where the ground is below 0 m; not rivers or canals) and height map, each in 3D
  with Export glTF. `convert` writes collision (.zbn) as glTF, navmeshes (.znv) as glTF and JSON and height maps (.zhdat and the three `*heightmap*.dat`) as PNG.
  The formats are in FORMAT.md, "World data on a tile".
- **Languages**: the list at the top right: English, Turkish (read and corrected by a Turkish speaker),
  and machine-made German, Spanish, French, Japanese, Korean, Polish, Portuguese (Brazil), Russian and Chinese
  (simplified and traditional), each marked "machine-made". The game's data (names, tables, XML) is never translated. A language is a JSON file:
  `{"name": "Deutsch", "machine": true, "texts": {"<English text>": "<translation>"}}`, where `{n}` and the like
  stay as they are. A file in `lang\` in the vicerpf data folder (`%LOCALAPPDATA%\vicerpf\lang\<code>.json`) adds
  a language, or takes the place of a built-in one of the same code, with no rebuild. The built-in files are in
  `src/lang`, and `gui::tests::every_language_translates_every_text` checks each has every text the app shows.

For checks, `VICERPF_APP_TAB` picks the first tab, `VICERPF_APP_OPEN` opens an entry, `VICERPF_APP_SOUND` a sound pack, and
`VICERPF_APP_MODS` gives the backend a scratch mods folder.

## Convert

```
vicerpf convert script.rpf -o out -r                       # PSIN entries to XML
vicerpf convert data.rpf/data/ui/ui_content.rpf -o out     # RBF0 entries (menu and HUD layouts) to XML
vicerpf convert data.rpf/data/lang/american_final.rpf -o out   # text tables to JSON
vicerpf convert textures.rpf -o out -r                      # texture dictionaries to PNG (--dds: DDS instead)
vicerpf convert data/ttdb/ui/platform.ttpf -o out           # a loose texture store to PNG
vicerpf convert data/ttdb/ui/ttdb_ui.ttpf/filter_story -o out   # one texture of a store (name or hash)
vicerpf convert textures.rpf/textures/ui/ui_pausemenu.rpf/pausemenu_textures.ztd/index_map -o out   # one texture of a dictionary (index_map.dds: as DDS)
vicerpf convert audio.rpf/sfx/core.ambience.bankloaded.rpf -o out   # AWC audio to Ogg Opus (WAV for PCM sounds and impulse responses, XMA for XMA2 ones)
vicerpf convert levels.rpf/levels/americas/vehicles/vehicles_cars_pickup.rpf/picador_hi.zft -o out   # a model to glTF
vicerpf convert pack/story000/story000_script.rpf -o out -r   # script programs to listings (.asm) and C-like text (.c)
vicerpf script pack/story000/story000_script.rpf/levels/americas/script/script_story000_master.rpf/native.zscript --function f_1bb42   # one function as C-like text
vicerpf convert shaders.rpf -o out -r                       # effect databases (.fxdb) to JSON
vicerpf convert anim.rpf/anim/ingame/gameplay/locomotion/clip_female_generic.rpf -o out   # clips (.zcd) and animations (.zad) to JSON
vicerpf convert anim.rpf/anim/motions/gameplay/locomotion/male_generic.rpf -o out -r   # motions (.zpm) to JSON
vicerpf convert navmeshes.rpf/levels/americas/navmeshes/spatial0.rpf -o out   # free space (.zsp) to JSON
vicerpf convert packs.rpf/packs/base/models/metapeds_player.rpf -o out --join "<ped>_head*+hi.zdd" --join "<ped>_pants*+hi.zdd" --join packs.rpf/packs/base/models/metapeds_hand.rpf/<hands>+hi.zdd --skeleton packs.rpf/packs/base/models/metaped_fragments.rpf/<body>.zft   # a ped's parts as one glTF on its skeleton
```

Each entry goes to its own path under the output folder. That is its path in the game folder, so a mod can
take it as it is: the entries of `pack/story000/story000.rpf` go to `out/pack/story000/story000.rpf/...`, and
the textures of `data/ttdb/ui/platform.ttpf` to `out/data/ttdb/ui/platform.ttpf/...`. If the output folder
already ends with that folder (`-o mymod/pack/story000`), it isn't added again. An archive outside the game
folder goes straight under the output folder. `extract` of a whole archive writes to the same places.

`convert` and `extract` leave a file that is there with other contents as it is. They name it, write the rest and
exit 1. `--overwrite` writes over such files. A file that is there with the same contents is no error.

What it writes depends on what the entry holds:

- A script program (`.zscript`) goes to a listing of its bytecode (`.asm`): each instruction at its code
  offset, labels where branches and switches go, calls by module and offset, and natives by name when
  `VICERPF_NATIVES` points at ViceHook's native table (`data/natives-<build>.json`), else by address.
  All 746 programs of the package list (32,703,447 instructions, in 16 s). The listing can't be turned
  back into a program yet. docs/FORMAT.md (Type 89) has the format.
- A script program also goes to C-like text (`.c`): each function with `if`/`else`, `while`, `switch`,
  `break` and `continue`, expressions in place of the stack code, natives by name, calls into other
  programs as `<program>.f_<offset>`, args, locals, statics and globals as `arg0`, `local_3`, `static_1c`,
  `global_7f0`, fields by their offset (`arg0.f_10`, through a pointer `p->f_8`). Each function starts with
  its code offset, so it lines up with the listing. `vicerpf script <entry>` writes one program to standard
  output, `--function f_<offset>` one function of it. It reads every program of the entry's archive (calls,
  types and vtables come from the others) and takes about 5 seconds for the story package. Of its 571,377
  functions, 563,631 come out as code (31,970 of them with a `goto` where the jumps don't nest) and 7,746 as
  their listing, with the reason: an instruction whose stack effect isn't known (mostly an element of an
  array of structs, `ldelem.n`, or a builtin method, `callbuiltin`). Types are `T<index>` (another program's
  `<program>.T<index>`), virtual calls `obj->T<index>_v<slot>(...)`, builtin methods `builtin<type>_m<method>(...)`
  (one that leaves the stack empty is a statement; else it returns one value, unless that would split an argument
  of several cells); names of functions, fields and types aren't known. A 32-bit constant reads as `joaat("name")`
  when it's the joaat hash of a name of your name list or a name-like string of the executable, as the number with
  its English text in a comment when it's a text label (`data/lang/american_final.rpf`), and as a float when its bits
  are a short float (`-1.0f` for -1082130432); else as the number. Over the story package that's 239,120 names and
  49,746 text labels. Names of your own for functions, statics and globals go in a file `VICERPF_SCRIPT_NAMES` points
  at, `program<TAB>token<TAB>name` a line (`native	f_1bb42	speech_request_defaults`, `#` for a comment): the text then
  uses them (`native.speech_request_defaults(t1)`), the function's line keeping its code offset. `<program>` is the
  script's name up to its first dot. Where two scripts share that, each has its whole name: `shared` and
  `shared.story000`.
- `convert`'s XML, the MCP server's `convert` and the viewer name hashes with the executable's strings and also every
  part and stem of your name list's names: in vehicle_metadata's `common_vehicle.zmt` that names 29,684 more members
  (264,683 in all) and 15,449 more values.

  A `native` line gives the handler, then its argument cells and its result cells (an entity is 2 cells, as
  ViceHook's table counts them; the argument counts match the table's for every named native of a program
  checked, 1,797 calls). Opcodes 33 to 42 push 0 to 9, 43 pushes -1, 44 pushes 1.0 and 45 its byte (the
  interpreter's cases), and the listing writes the value.
- An effect database (`.fxdb`, shaders.rpf) goes to JSON: each effect's techniques, its passes with
  the shader of each stage, and its parameters (samplers, textures and buffers with register and
  kind, constant buffers with register, size and variables), then every shader with its stage,
  inflated size and bindings. Texture, buffer and variable names are not in the file: the ones the
  executable's strings hash to are named, the rest show as 0x and the hash. Both files convert in
  under 5 s. docs/FORMAT.md (Effect databases) has the format.

- PSIN (compiled game data) goes to XML: its data, from the root the file names (its `LRSC` section;
  the root is not the first block in 1,457 of data.rpf's files), decoded with the schema each file
  carries: all 2,573 of data.rpf's files, among them 56 of an older, big-endian form (`PMAP` and
  `PSCH` sections), read through the member types the game gives them. Arrays and maps (the colour
  table's 1,010 colour records are a map) come out as their elements; some member types come out as
  hex (docs/FORMAT.md lists them). The binary-XML kind (script.rpf's 1,012 placement files) goes
  through forge9's parser. Names are those of the executable's strings whose joaat matches; most
  member names are not among them, so they show as `_0x` and their hash.
- PSO resources (`0DRP` at +0x10 of the entry: data.rpf's 1,286 resource `.zmt`, the vehicle metadata
  under packs.rpf, the map metadata of type 73 in levels.rpf and more) go to XML the same way: such a
  resource is what the game makes of a PSIN file, and it carries its schemas. Of the package's
  290,294 PSO resources, 30,511 are text tables, which go to JSON (next); the other 259,783 all
  convert (12,138 without a value shown as hex) and come back byte for byte. Their XML may also add
  items to an array or a map, such as an entity of a map file: copy the last `<Item>`, edit it
  (a new ID and position), and set the array's `n` to the number of items. Keep its `_0xC8A7B90A`:
  that is its archetype's name64 (bytes reversed), which the game finds the model by, so a copy with
  another value is not drawn. To take one out, add
  `delete="1"` to its `<Item>`. Of data.rpf's 5,321
  `.zmt` entries, 2,573 are PSIN and 1,286 resources; the 1,462 that start with `RBF0` convert as
  the next bullet says. Entries of types 64 to 115 are named with the extension the executable's second
  table gives them (`<name>.zmap.xml`), so a map file and a type file of one name (1,742 names in the
  package) are two files.
- RBF0 files go to XML, every element, attribute, value and text of the file (1,493 entries of the
  package, among them every one of the 1,168 menu and HUD layouts of `ui_content.rpf`, the credits and
  tuning files). Other `.zmt` entries are PSIN files or PSO resources, which convert as above. An attribute's value carries its kind when it is not a string (`int:12`,
  `float:0.5`, `bool:true`), and a node the file stores as one value is `<name value="int:5"/>`;
  docs/FORMAT.md ("RBF0") has the rest.
- Text tables (the `data/lang/*.rpf` archives: dialogue, UI) go to JSON, label hash -> text, UTF-8 for
  every language (american_final.rpf: 1,114 tables). The labels themselves are not stored.
- A whole language as one PO file, for translators (Poedit, Weblate): `vicerpf lang export <game>
  german --source american -o german.po` writes every text of `german_final.rpf`, one entry a label
  (msgctxt `<table>/0x<label hash>`, msgid the source language's text, msgstr German's). `vicerpf lang
  import <game> german.po -o mymod` writes the texts the file changes, one JSON a table as `convert`
  writes them, into a mod folder for `mod init` and `mod pack`; an empty msgstr is left as it is.
  `lang export` stops when a file is there at `-o`, and `lang import` when one of its tables is there with other
  contents. Nothing is written then, and `--overwrite` writes over them.
  All 13 languages go out and back with every text as it was and every one of their 1,114 tables
  rebuilt byte for byte (`every_language_comes_back_byte_for_byte`).
- Texture dictionaries (`.ztd`) go to a folder with one PNG per texture, in the form that keeps every
  stored bit: BC1/3/4/5/7, R8G8B8A8 (sRGB too) and B8G8R8A8 as 8-bit RGBA, 16-bit R (R16, R16_FLOAT's
  bits) as 16-bit grey, R8 (DXGI 61) and A8 (65, its alpha as the grey) as 8-bit grey, R8G8 (49) as
  8-bit RGB, R10G10B10A2 (24) as 16-bit RGBA, R16G16_FLOAT (34, its bits) as 16-bit RGB. BC2, BC6H
  (HDR) and the floats R16G16B16A16 (10) and R32 (41) have no PNG form here and go to DDS. `--dds` writes
  every texture as DDS instead of PNG. A DDS holds every level the texture has (its mip chain, DX10
  header, the texture's own DXGI format), so it holds all of the texture's stored pixels. BCn blocks are
  decoded by bcpack-rs; the 4 KiB Gfx10 detiling is ported from it. All 2,612 dictionaries of 1.0.2.1:
  6,561 textures convert, and the 57 arrays and cube maps (2 to 156 slices) as one DDS each with every
  slice and level (cube maps flagged as such), and 112 of the 120 volumes as 3D DDS: those of one level
  and 8-byte pixels (DXGI 10, the 17-cubed colour tables among them), whose 4 KiB tiles are 8 x 8 x 8 in
  3D Morton order (FORMAT.md). The other 8 (1-, 2- and 4-byte pixels, BC5, more than one level) are left
  out with a message and counted as not converted, not as failed (`convert` of textures.rpf ends with
  status 0), and the rest of their dictionary converts. Of the 132 textures in DXGI 10, 24, 34, 41, 49, 61 and 65, which
  earlier builds left out, 14 are plain textures and convert, and 118 are among those volumes.
- Loose RDS5 texture stores (`data/ttdb/**/*.ttpf`, BCPack- or zlib-compressed) go to a folder with one
  PNG per texture, named by the name list, else by its label (`names textures`) and its hash, else by the
  16 hex digits of the texture's hash (src/ttpf.rs;
  BCPack and BCn decoded by bcpack-rs); `<store>.ttpf/<texture>` converts one. Only each texture's own
  chunks are read. The levels a texture holds are counted as the game counts them (docs/FORMAT.md,
  "Texture stores"), here and for a model's textures alike; bcpack-rs counts otherwise for 254,029 of
  the 352,586 textures, and builds up to d0e58a3, which used its count, read level 0 of 48,824 of them
  from the wrong place (a 4 x 4 texture came out black). The pixel formats, BC2 and BC6H are read as
  in a dictionary, through src/texture.rs (PNG, or DDS where there is no PNG form; `--dds` as for a
  dictionary). Of the 357,115 textures of the 57 stores, 357,114 are read. 696 of the 697 arrays and
  cube maps come out as one DDS each, every slice with its levels (cube faces +X, -X, +Y, -Y, +Z, -Z),
  laid out by bcpack-rs, or by texture.rs for 12 of pixel formats bcpack-rs does not lay out
  (`every_array_and_cube_of_the_stores_exports`); a cube face read back through Pillow is a clean
  picture, but the order of the other faces is not checked in the game. Not read is an R16 array
  (FORMAT.md). The 1,146 pixel textures of 2 and 4 bytes in 64 KiB tiles and the 5
  of DXGI 11 read since 0.5.0: the tile patterns were found from the data, as the 4 KiB ones were. All 929 BC6H textures read, the 134 stored in BCPack chunks too, which failed before 0.5.0
  (bcpack-rs decodes BCPack BC6H since 95da8ca, a reconstruction adapted from HolyRoses' gta6x, MIT;
  `every_bc6h_texture_of_the_stores_reads`).
- AWC audio goes to Ogg Opus, one file per sound (a folder for packs) or music channel. GTA VI's AWC
  streams (codec 0x0B) hold Opus packets, which are copied as they are: no decoding, no re-encoding.
  Sounds of codec 0x00 (16-bit PCM: 19 sounds of three packs, vehicles.horns.awc among them) go to a mono
  WAV file of the same samples (`<pack>.awc.wav` for a pack of one sound, `NNN_hash.wav` in the pack's
  folder else). Impulse responses (codec 0x02: 227 reverbs of 43 packs, in core.system.rpf) are turned
  back into samples and go to a mono WAV file of 32-bit floats. XMA2 sounds (codec 0x05: 1,818 engine
  sounds of 151 packs, in core.vehicles.engines.rpf) go to an `.xma` file, their packets copied as they
  are; ffmpeg plays and converts it (`ffmpeg -i sound.xma sound.wav`). `--wav` does not change that. A
  loop is not written in either file. A sound of another codec would be named and left out; the game has
  none.
  core.ambience.bankloaded.rpf: 8,600 sounds in 12 s.
- Animation dictionaries (`.zad`, the cutscenes' animations) and clips (`.zcd`) go to `<entry>.json`: each
  animation's name, frames and seconds, and a line for each track with its bone, its kind and its values. A track
  that never changes has one `value`, any other has `values`, one for each frame. A rotation is x, y, z, w. A bone
  without a known name is shown as its hash. The JSON is about 20 times the size of the entry: 205 GB for all 62,384
  clips and 42 GB for all 25,608 animation dictionaries, so convert the ones you need. It is for
  reading: `patch` and `mod pack` do not take it back. To change an animation use the glb of `--clip`, below.
- Motions (`.zpm`: walks, idles, aiming and other sets of clips the game blends) go to `<entry>.json`. Each motion has
  its `clips`, with their dictionary and seconds, and its `points`: a point is a clip, or a mix of `[clip, share, ...]`.
  Each of its `parts` has the `weights`: the `parameters` that steer the blend, and for each place the points that play
  there. With one parameter that is `places`, `[point, value of the parameter]`. With more it is a `grid`: every cell
  has a list for each corner, with `[point, weight of 127]`. Clips and points are counted from 0, and the ones in a
  part's weights from its `first_point`. A name that is not known is shown as its hash. For reading only: `patch` and
  `mod pack` do not take it back.
- Frame filters (`.zfd`) go to `<entry>.json`. A filter says how much each bone counts when the game blends one animation into
  another. Each of the `filters` has a line for each entry: the `bone`, the `kind` of track and the `weight`. An entry with no
  `bone` is for any bone, and one with no `kind` for any kind. `below` means the bones below it count too. `bones` picks
  bones by name, like `SKEL_*`. What no entry takes has weight 0. An edited one goes back (below).
- Joint limits (`.zjd`) go to `<entry>.json`: how far each joint of a ped may turn and swing. Each of the `sets` has a line for each
  `bone`, with the least and the most `twist` and the `axis` it is about. Each of the `points` is a least twist, a most twist and a most
  swing. All angles are in radians. For reading only.
- Saved script objects (`.zasd`) go to `<entry>.json`: how each vehicle's doors, bonnet, boot and steering wheel move. Each of the
  `objects` has its `name` and what it holds, with the `type` of each part and its `fields` in order. The file does not say what the
  fields are called. For reading only.
- Rigs (`.zrd`) go to `<entry>.json`: small programs that move extra joints of peds, vehicles, weapons and props, like those of a
  sleeve, a car's suspension or a roller door. Each of the `rigs` has its `path`, its `category`, the levels of detail it is for (`lod`), the `inputs` and
  `outputs` by name, and the `program`, a line for each instruction. What the instructions do is not known. For reading only.
- Compute graphs (`.zcg`) go to `<entry>.json`. They are the lists of matrix commands that turn the controls of a face into its
  expressions, and those into how far each point of the head moves. Each of the `commands` is a line with its `op`, where it writes (`to`)
  and what it reads. A place is a buffer and an offset in it, like `scratch+0x40`. The `constants` are the
  `.zcgc` entry of the same name. For reading only.
- Compute schemes (`.zcps`) go to `<entry>.json`: the `inputs` and `outputs` of a graph, with the `track`, `joint` or `parameter` of
  each and the numbers of its `values` in the graph. For reading only.
- Audio settings (`.dat<number>.rel` in `core.metadata.rpf` and the packs' `*.metadata.rpf`) go to `<entry>.json`: which sound plays
  when, how loud, and in what mix. Each of the `items` has its `name`, its `kind`, what it `uses` from other files, the `groups` it
  names and its bytes as `data`. An item of the Sounds and Speech files that plays from a sound pack has it in `banks`: the `bank`
  `core.resident/hud` is `hud.awc` in `core.resident.rpf`, and in Sounds the `sound` is the 8 digits in the name of that sound's
  file. So a search for both finds what plays a sound. A bank whose name isn't in the name list shows as a hash, and
  `unnamed` says which `file` of the game it most likely is, going by the sounds that are played from it. That list is for
  reading only. The numbers and texts of the audio config have a `value` too. The two `.nametable` files go to a list of
  the names of the audio config's items, in their order. What most bytes of the other items mean is not known. `mod pack`
  takes an edited one back. When one mod changes an item's `sound` and another changes the same bytes in `data`, the
  `sound` is what goes in.
- Small tables go to `<entry>.json`: which textures stand for which (`globalduplicates.ztdup`), the shader presets
  (`.spsdb`), how much of its picture a far away plant fills (`imposterextents.dat`), and the two `.zdatb` files. One of those
  has the names of car parts. The other has the 4,456 rows the story keeps of its shops, activities, events and secrets, each with
  its place on the map and its script. What is not known is there as its bytes. `mod pack` takes an edited
  `.zdatb` back. The other three are for reading only.
- Motion matchers (`.zmmd`) go to `<entry>.json`: which clips the game may pick a movement from, like the way a ped gets up
  or stops, and what it compares to pick one. Each of the `features` is a `bone` with what a difference in its `position`,
  `rotation` or `velocity` costs, or the `root_path`, the way the ped still has to go. `measured_from` is the place on the body
  the bones are measured from. Each of the `clips` has its `dictionary` and the `ranges` that count, `from` and `to` in
  seconds. The game picks by numbers made from the clips, and those stay the old ones when you change a clip. `mod pack` takes changed costs
  and `flags` back.
- Pose sets (`.zpmd`) go to `<entry>.json`: the `poses` the game compares a ped with, each with its clip and a point for each
  bone, and the `weights` of the bones. For reading only.
- Navmeshes (`.znv`, one for each 128 m square, and one for a vehicle peds can walk in) go to `<entry>.glb`, with a part for each kind
  of ground (`water`, `interior`, `road`, `pavement`, `foliage` and `ground` for the rest), and to `<entry>.json`. There `polygons` has each polygon's `kinds`, its
  `corners`, the number of the polygon on the other side of each edge (`neighbours`) and for each corner how far it is from the edge of the ground
  (`clearance`) and from something that can be moved (`object_clearance`), in metres and 7.97 at most. `depth_class` is 1 to 4 for water, 4 the
  deepest. `links` are the ladders, climbs, drops and jumps, one way each, with a `heading` of 0 for north and 90 for west.
  `to` has no height when the link ends in another cell, and is `null` when it leaves a vehicle. `objects` are the outlines of what can be moved.
  `mod pack` takes changed kinds, distances and link heights back (below). The `.glb` is only to look at.
- Free space (`.zsp`, one for each 128 m square of the navmesh) goes to `<entry>.json`: `leaves`, the cubes that hold
  air, ground or water, each with its lowest corner, its side in metres and the height of the ground or of the water's
  top. `clearance` is how far solid things are at least, in metres. A place with no leaf has no free space, or no data.
  For reading only.
- Surface masks (`.zmsk`, one for each 512 m tile of the map) go to `<entry>.png`, 16-bit grey with a pixel for each
  4 m cell and north at the top, and to `<entry>.json` with the same numbers and the tile's place. Each bit of a cell is a
  kind of deep surface. Which bit is which is not known. For reading only.
- Face shapes (`.zfid`) go to `<entry>.json`: an offset in metres for each vertex of the head model that all faces share.
  The offsets are by row. A player's head says each vertex's row in vertex stream 20, and other heads take it by their
  texture coordinates (`docs/FORMAT.md`, "Face shapes"). There is no model of the face yet. For reading only.
- Face normals (`.ztsl`) go to `<entry>.json`: for each place of a face, the four places its normal follows from. For
  reading only.
- Menus (`.gfx`) go to `<entry>.swf`, a Flash movie for Flash tools: its shapes, fonts, texts and scripts. Its pictures
  are named in it but are in the texture dictionary of the same name (`.ztd`), so a Flash tool cannot show them. It
  says Flash version 42, which an old tool may refuse. An edited one goes back (below).
- Animation networks (`.mrf`), which say what clips a ped plays, how they blend and when one gives way to the next, go to
  `<entry>.json`: the `nodes` by number, and under each one its states, transitions, clips and inputs. `{ "parameter": ... }`
  is a value that the game's code gives. A number or name that is 0 is left out, so a transition with no `seconds` is
  at once. `+2C` or `f6` is a value whose meaning is not known. An edited one goes back (below).
- Particle effects (`.zpt`) go to `<entry>.json`: the `effects`, whose `events` each name an emitter and a particle, the
  `emitters`, which say where and how many, and the `particles`, with their behaviours, textures and models. A key of a curve is `[time, x, y, z, w]`,
  with time from 0 to 1. Most curves have a hash for a name, because the game has no name for them. A value that is 0 and a curve with no keys
  are left out. `+78` is a value whose meaning is not known. An edited one goes back (below).
- Ray tracing trees (`.zbdr` of a drawable, `.zbft` of a fragment) go to `<entry>.json`: for each model its level of detail (`lod`), its place in it (`model`),
  the bounds, and how many triangles of each geometry a ray can hit. `opaque` is false for a cut-out one. `+38` and `+56` are
  values whose meaning is not known. A `.zbdd` goes to a list of a dictionary's drawables, each with the name64 of its `trees`. For reading only. By the game's code, a new or
  changed model needs no such file: the game builds the tree itself. I have not checked that in the game.
- Moving cloth and hair (`.zsm`) go to `<entry>.json`, and to `<entry>.glb` when there is something to draw. Hair and ropes are lines, cloth is a
  mesh and a coarser one, and the shapes that cloth bumps into are boxes, spheres and capsules. A cloth mesh has `_INVERSE_MASS` on
  each vertex, where 0 is a point that is held, and its vertex maps by their hash (`_E4DF46D5`, and `_E4DF46D5_2` for a second one of the same name). Small rigs, such as an ear or a mudguard, only have the JSON. Which file goes with which model is in the
  five `.zsmam` files, which go to JSON: `model` is its name64, and `cloth` and `others` are name64s of `.zsm` files. For reading only.
- The pieces of a fragment (`.zft`: a prop that breaks, a vehicle, a ped's body) go to `<entry>.json`, beside its model's `.glb`. It has the
  `mass` and whether there is a `damaged_model`. Each of the `groups` is what comes off in one piece: its `bone`, its `parent` (a number in the same list), its
  `strength` (what it takes to break it off, null when it never does), its `health`, the `least_damage` that counts, its `joint` and its
  `parts`, each with its own `mass`, place and `shape`. `pass_up` and `pass_down` are the shares of a force that go on to the parent and come from it.
  A `joint` has the range on x, y and z: `turn` in radians, `slide` in metres, or a `swing` as in a `.zjd`. Without one the group is fixed to its parent until it breaks off.
  `pane` and `window` mark glass. `links` tie two groups together. `bone_shapes` are shapes on a bone that are not pieces, and what they are for is not
  known. A fragment with none of this gets no JSON. Some of its numbers can go back (below).
- Models (drawables `.zdr`, drawable dictionaries `.zdd`, fragments `.zft`) go to glTF binary (`.glb`),
  which Blender opens (File > Import > glTF 2.0): the highest level of detail of every drawable in the
  entry, every UV set it has (up to eight, `TEXCOORD_0` and on), and a material for each shader a primitive uses, with its diffuse texture and its
  normal map (BumpTex), taken from the texture stores beside the executable (`data/ttdb`) and embedded as PNG. Of
  the normal maps models name, 47,488 are BC1 and 1,937 BC7, which hold z in blue; the 1,818 BC5 ones hold x and
  y only, and get z = sqrt(1 - x^2 - y^2) for glTF. The game's green points down the picture and glTF's up, so it is
  turned over. Don't put a normal map out of a `.glb` back in the game: its green is the wrong way up there. Take the one
  from the texture export (above). Specular maps are not written: their channels are not glTF's metallic and roughness. A texture the stores lack
  under the hash the model names is looked up in the game's duplicates tables
  (`ttdb/globalduplicates.ztdup` of textures.rpf and the packs), which give the hash it is stored
  under. A flags archive: 402 models
  in 5 s; a map archive: 1,514 in 200 s, no failures. Normals are written (the
  game's own, smooth where it is smooth, and the window's 3D view lights a model by them and its normal maps); no lower levels of detail yet.
  Vehicle paint is not a texture: of the 115,309 materials of the 38,335 vehicle models, 94,641
  (82%) name no texture as their diffuse map, and the paint shaders hold no colour of their own
  (measured on five vehicles). The colour is in the vehicle's metadata, `<vehicle>/vehicleinfo.zmt`
  of packs.rpf's `packs/base/data/vehicles/vehicle_metadata.rpf`, whose recipes each carry one (307
  vehicles have recipes): a vehicle fragment (`picador.zft`, `picador_mid.zft`, `picador_hi.zft`)
  gets its first recipe's colour on the materials of its paint shader that name no texture, unless that
  colour is magenta (22 vehicles, what it stands for not known: those stay plain). The paint shader is
  the one of the body panels, told by its name hash 0x4AA38282 (its name is not known): 320 of the 324
  vehicle `_hi` fragments have it, and in them it holds 34.8 of the 35.9 million vertices of untextured
  shaders; in a picture of a vehicle with each shader's materials in a colour of its own, the body, the
  doors and the bonnet are its. Lamp panels, trim strips and every other untextured shader get no
  colour (white, glTF's default); a vehicle with that shader on no untextured material (4 of the 324: rhode,
  dzy, dzy80, dzy200) has every untextured material painted, lamps too (when its recipe has a colour; dzy80's has); a number
  plate has the body's shader and so the body's colour. Whether the game paints the body
  with exactly that colour, and reads its bytes as linear values, was not followed in the executable
  (docs/FORMAT.md, "A vehicle's colour and wheels"). 17,189 materials (15%) have their image; 319
  of these are 4 x 4 placeholders, not pictures, that the duplicates tables name. 2,617 named a texture
  the stores hold in DXGI 65 (alpha only, embedded as grey) or 29 (sRGB RGBA, a white 4 x 4), which
  builds before this one did not decode; those formats decode now (`picador_hi.zft` embeds 7 images,
  6 before), but the 115,309 materials were not counted again.
  A ped is several models, each its own entry (body, head, eyes, hair, each garment), and `convert`
  of the archive folder writes every one. A ped's textures are assigned by the game when it builds
  the ped, so a part converted by itself has only the images its own shaders name: about half of the
  heads come out untextured (cutscene archive: 135 of 246 head models have an image), and so do most
  clothes of the regular peds; `--join` (below) gives them stand-ins from the game's data.
  A vehicle fragment comes with its wheels: the rim and the tyre its first recipe names (models of
  `levels.rpf/levels/americas/vehicles/vehicles_wheels.rpf`, the same for every vehicle) are written
  into the vehicle's file at each wheel bone, at the size the game works out: the tyre's radius and
  width from the wheel's bound in the fragment and the recipe's size features, the rim's radius as
  the part of the tyre the recipe gives (picador: tyres of 0.3125 m, rims 0.7 of that). 260 of the 307
  vehicles with recipes get wheels, 2 to 18 each. The sizes and the scaling follow the game's code;
  which two bones of a tyre follow the rim, and when a right wheel's rim is mirrored (a tyre never
  is), are taken from the models, the metadata and a picture of the game, not from the code, and so
  is the order of a recipe's size features where two of them disagree (4 vehicles). The wheels come out white: their shaders
  name no diffuse texture, the rim's names a normal map and a packed material map (an atlas of bolts and
  treads) and none of its values looked like a colour, and what the game colours rims and tyres with was
  not found. They are not moved along the axle as some recipes ask, and come without
  calipers and brakes; a level-of-detail fragment gets the wheel models of its level when the name
  list has their names. Window glass (one shader) is marked to blend, so the panes show the alpha of
  their texture; the wipers' sweep on a windscreen, a mesh whose shader has no parameter, stays
  opaque. Bolt-on parts (bumpers, exhausts, spoilers) are models of their own, which the game
  attaches when it builds the vehicle; `convert` writes each by itself
  (docs/FORMAT.md, "A vehicle's colour and wheels").
  Vertex buffer
  dictionaries (`.zvert`: other vertices for a model's triangles, used by the static vehicle props)
  go to glTF points, as they hold no triangles.
- A model with a skeleton (vehicles, weapons, props) comes into Blender with an armature: a bone for
  each of the skeleton's, with its name, its parent and its place, and the parts of the mesh that
  follow bones are skinned to them (up to eight bones a vertex), so a door or a bonnet turns with its
  bone. Those parts are an object of their own (`..._skinned`) beside the rest of the mesh. A ped is
  split over entries: its skeleton is a fragment of its own (in `metaped_fragments.rpf`; the adult
  male body's converts to an armature of 560 bones), and its body parts name their bones by hash
  alone. A body part converted by itself therefore comes in with weights but with its bones at the
  origin, named by the hash (8 hex digits) where the executable's strings do not have the name.
- A whole ped in one file: `convert <archive> --join <pattern> --skeleton <entry>` writes every model
  of the archive whose name matches the pattern (`*` and `?`; give `--join` several times to pick a
  head, a shirt, trousers) into one `.glb`, named after the first entry the first pattern matched (the
  parts it took are printed), on the bones of the entry
  `--skeleton` names. In Blender that is one armature, with the skeleton's bones under their parents
  and in their places, and one object a part, each following the armature: a bone a part names is
  the skeleton's bone whose name has the same hash. A part does not say which skeleton is its ped's,
  so you name it: a fragment of `metaped_fragments.rpf`. The game's ped definitions say which
  (`packs/base/data/metapeds.zmt` in packs.rpf converts to XML: each of its 2,714 definitions holds
  the name hash of its fragment in the member `_0x93124EBD`; 1,491 name the adult male body's and
  906 the adult female body's). The male body fragments hold the same bones in the same places, the
  female, child and infant ones do not; on the wrong one the bones do not lie in the limbs (a male
  body's vertices are 0.09 from their bones on the male skeleton, 0.52 on the child's). Five parts
  of a cutscene ped (body, jacket, two heads, eyes): 1.5 s, a file of 1.9 MB, an armature of 604
  bones, and turning the upper arm bone turns the sleeve and the arm in it. Bones a part holds
  itself and the skeleton lacks (the face rig, the garment bones of clothes) are hung on the bone of
  the skeleton that the part names for them, so turning the head turns the eyes with it (434 of 434
  eye vertices) and a T-shirt and trousers, which follow garment bones only, go with the body.
  `convert` prints how many bones a file has that name no bone of the skeleton, which stay where the
  part puts them, the parts it took and the stand-ins it left out. A pattern `<archive>/<pattern>` (`/` or `\`) takes parts of another archive,
  and a pattern that matches no model is an error, so no part goes missing unsaid: a ped is spread
  over several (arms and hands, legs and feet, heads and garments each have archives of their own).
  Which parts make a ped is not listed in one place: the game's kits list, per slot, the parts a ped
  is picked from, and the game picks; you name the parts. How to pick them, for an ambient woman (run
  from the game folder; relative and absolute entry paths give the same file):
  - Part names read `<kind>_<body>_<number>_<style>...`: `fr1` is the adult female body and `mr1` the
    adult male one, whose skeletons are `ambient_femalebody.zft` and `ambient_malebody.zft` of
    `metaped_fragments.rpf` (a ped's definition names it: `metapeds.zmt`, above).
  - Face: `head_fr1_lat_035_m_full+hi.zdd` is the face (8,983 vertices, 18 cm wide);
    `head_fr1_lat_035_m_eyes_full+hi.zdd` is only the eye region (434 vertices, 8 cm wide) and carries
    the eyes. One pattern, `head_fr1_lat_035_m_*full+hi.zdd`, takes both. That face, like every head
    that is not a base head, comes out plain grey; for a textured face take
    `head_fr1_base_000_m_*full+hi.zdd` instead. A part of `metapeds_e.rpf`
    (`eyes_fr1_000+hi.zdd`) is a second pair of eyes on top of them.
  - Skin: `hand_fr1_000_nude_cull+hi.zdd` of `metapeds_hand.rpf` is the skin from the neck to the hands
    (torso and arms), not the hands alone; `feet_fr1_000_nude_cull+hi.zdd` of `metapeds_f.rpf` is the legs;
    `hand_fr1_000_tshirt_a02+hi.zdd` is the arms for a T-shirt. Skin has a texture where a kit lists
    the part (the base heads of most ambient peds, their arms and legs; the overweight male's `mo1` base
    head, hands and feet are plain too), else it is plain.
  - Clothes: tops in `metapeds_t.rpf`, trousers in `metapeds_p.rpf`, shoes in `metapeds_s.rpf`; hair in
    `metapeds_hair.rpf`, whose parts are stand-ins (below).

  ```
  m=packs.rpf/packs/base/models
  vicerpf convert $m/metapeds_head_fr.rpf -o out --join "head_fr1_lat_035_m_*full+hi.zdd" \
    --join $m/metapeds_t.rpf/tshirtcrewneck_fr1_001_slim_cc_un_short_full+hi.zdd \
    --join $m/metapeds_hand.rpf/hand_fr1_000_tshirt_a02+hi.zdd \
    --join $m/metapeds_p.rpf/pantsjeans_fr1_007_regular_mw_long_full+hi.zdd \
    --join $m/metapeds_s.rpf/shoessneakers_fr1_000_low_fh_full+hi.zdd \
    --skeleton $m/metaped_fragments.rpf/ambient_femalebody.zft
  ```

  `--face` adds the expressions of a ped's head to its model as shape keys (glTF morph targets), named `expression 0`
  and on: Blender lists them under Shape Keys, each from 0 to 1. Most heads have 290 to 450, such as an open jaw or one raised
  brow. The game has them for 201 heads, for `+hi` and the level without a suffix. The other heads and `+lo` have none,
  and the command says so. The names of the expressions are not in the game's files, so they only have their numbers. With
  `--join` the head of the whole ped gets them. `pack` and `patch` read the head's own shape back from such a file. They do not write
  changed expressions. The format is in FORMAT.md, "The graph of a head".

  ```
  vicerpf convert packs.rpf/packs/base/models/metapeds_cutscene_a_f.rpf/cs_ali_head_fr1_afr_000_m_full+hi.zdd -o out --face
  ```

  `--clip <entry>` adds an animation clip (`.zcd` of anim.rpf, or a cutscene's `.zad`) to each model it writes, as a glTF animation
  Blender and other tools play: every bone rotation and translation of the clip for a bone the model has, the
  game's z-up turned to glTF's y-up as the bones are. The root's and the mover's tracks are left out (they hold
  the clip's facing and root motion and would turn the skeleton away from its parts), so the ped animates in
  place. A clip can hold two animations that move the same bone (about a third of the `.zcd` do). The second one
  becomes a glTF animation of its own, `2#<clip>`. The format is in FORMAT.md, "Clips". The clip goes into the
  models that this run writes. In a `.zcd` with one clip all channels end with the clip. To add one to a model you converted before, run it again with `--overwrite`.
  Most `.zcd` files hold several clips, and each plays a piece of the file's long animations. The entry gives you the whole animations, and a note
  lists the clips. Put a clip's name after the file, `--clip anim.rpf/.../walks.zcd/idle_a`, and you get only what that clip shows: it starts at 0, all its
  parts are in step, and the animation has the clip's name. In a `mega_` file two dictionaries can have a clip of the same name: put the dictionary
  before it, `mega_x.zcd/<dictionary>/idle_a`. Such a `.glb` is for a new clip (`new_<name>.glb`, below). `mod pack` refuses it as `<entry>.glb` of a file with
  several clips, because it would go over the whole animations.

  ```
  vicerpf convert ... --skeleton $m/metaped_fragments.rpf/ambient_femalebody.zft \
    --clip anim.rpf/anim/ingame/gameplay/locomotion/clip_female_generic.rpf/gameplay@locomotion@female_generic@normal@standing@high_heel@var_01@walk@stance_neutral.zcd
  ```

  ![The ped above at rest, then at three frames of the walk, in Blender](images/clip-walk.png)

  The ped above at rest (left), then 1, 2 and 3 seconds into a high-heel walk, rendered in Blender 5.1 from the
  file `convert --clip` wrote: 135 channels, 19.4 s. The shoes tilt because the clip is for high heels and the
  sneakers aren't; the body shows through the shirt where it bends, since the
  clip does not move the game's cloth.
  A part whose shaders name no base colour the texture stores hold gets a stand-in from the game's
  data, not the image the game draws: the base colour the kits list for the part (the skin of arms,
  hands, legs and of the base head of ambient peds), else the base colour of its texture set. A
  part the kits list in several skin tones takes the one whose normal map it names, else the first
  in the file: the game picks the tone per ped, and how was not found, so one ped's head, hands and
  feet can come out in different tones. A part's textures are named after its texture set (the
  part's name without its last word), one name for each kind of map (docs/FORMAT.md, "Models"); the
  set's base colour is taken only when the part itself names a texture of the set. In the game
  clothes take their colours from a material system at run time (a material ID map and material
  textures), not from that image; the set's base colour is its own, so a shirt shows the colour of
  its set. Joined whole, the player's 110 high-detail parts have 99 objects with an image (7 before)
  and the 465 parts of one garment archive 414 (16 before); 1.3 s for the player in a T-shirt,
  jeans, boots, arms and hands. Not textured: a head whose shaders name no texture, that
  no kit lists and whose set has no `_ab` (the player's head, and nearly every cutscene ped's head
  that names no image of its own: no kit lists those), a child's head, hands and feet (no kit
  lists them either), and hair (the game draws it from strands, which are in a `.zsm` that converts by itself, and the
  ped archives hold stand-ins: of the 553 models of `metapeds_hair.rpf`, 531 are one triangle 1.5 cm
  across and 7 a cube half a metre wide on the origin, which a ped would wear as a box at the pelvis;
  `metapeds_s.rpf` has one such cube too, an accessory; `--join` leaves such a cube out and names it,
  so a ped joined with a hair is bald unless the hair is a real model). `--join` leaves a watch out
  too, and names it: its model lies at the ped's feet, and where the game puts it on the wrist was not found.

`convert` prints how many entries it wrote, how many it did not convert (a form it has no converter for,
or one of the limits above that vicerpf does not read, such as array and volume textures, each counted with its reason: not a failure) and how many failed (an entry it should
have read), and exits with status 1 when at least one failed.

bcpack-rs (MIT OR Apache-2.0, https://github.com/Ahmet-Dedeler/bcpack-rs) by Ahmet Dedeler decodes
BCPack and BCn; forge9 (MIT) parses PSIN; see THIRD_PARTY_NOTICES.md.

**And back.** Edit what `convert` wrote and give it to `mod pack` (or `mod install`) in the same layout.
`-o` is the mod folder then, or its folder for that archive (`-o mymod/pack/story000`). The
original entry is the template, and an unedited file gives back the entry's own bytes. Extensions are
taken in any letter case (`.PNG` is `.png`). A JSON or XML file saved with a byte order mark (Notepad,
PowerShell) is taken; UTF-16 or another encoding is refused with the file and the sentence to save it as
UTF-8. A refusal names the file and says what to give instead.

- `<entry>.xml`: a PSIN file's or a PSO resource's values (numbers, vectors, names, enums), written
  in place; references can not change, and items may be added to arrays and maps (below). A PSIN
  file's checksum (CHKS) is
  recomputed; a resource has none. All 2,573 PSIN files of data.rpf come back byte for byte unedited
  (17,766 in the package), and so do all 259,783 PSO resources that are not text tables (converted
  and applied in memory). In every map
  of data.rpf the keys are in ascending order (some repeat a key; a few enum keys are in order only
  as signed numbers); an edited key is written as given and its order is not checked (whether the
  game needs it is not known). XML from earlier builds (its root element has no `block` attribute)
  started at the first block and showed maps as hex; it is still applied that way, so old mod folders
  give the same bytes as before. A `block` that is not the root's block is refused, and so is XML
  without `block` for an older-form file (earlier builds wrote its schema only, an empty `<psin>`
  element) or a resource. Earlier builds showed member type 48 as one number and 50 as two (they are
  two and three floats): such a value applies unedited, and is refused when edited. A value is taken
  by its place, so what is not a value is checked against the entry and refused with the member and
  line: a tag that is not the member's (its name, or `_0x` and its hash), a changed `type`, an
  element added or dropped. So is a number its member cannot hold: an integer or enum past its width
  (with the range), a float past ±3.4e38 (±65,504 for a 16-bit float), which would become infinity.
  Items may be added to an array or a map (copy an `<Item>`, raise `n`), anywhere in it (a sorted
  map's new key at its place); the old items stay in the file, unused. A new item is a copy of an
  item of the same shape (types and array sizes), with everything it points at copied too, so copy
  an existing `<Item>` whole. Items with the same map keys come first, as the keys in a copy can't
  change. A list of typed records in it may differ: each record can be one of any item of the array,
  so an item can have a set of records that no other item has. For that the rest of the item must be
  like an item whose own list is not empty, and nothing else can be added inside an item of that array
  in the same step. Mark it `<Item new="1">` when it goes anywhere but the end: then it
  goes in at that place, even when the items hold arrays of their own. An item put in before the
  end moves every item after it one place on, and nothing else is renumbered: a value elsewhere that
  points at those items by their index (a parent index, for example) must be changed by hand. A hash map takes a new
  pair the same way: `<Item new="1" key="...">`, anywhere among the others. The key can be a hash, a name or a number,
  as the others in the map are. A map that would be more than 7/8 full gets twice the room,
  and its pairs then come in another order. The game ran with a mount table of 59 pairs, three packs of your own. A first pair in an empty map (`n="0"`) and a changed key are refused. A new pair in the mount table (`appdata0.rpf/install.dat`) works in the game: it mounts a pack of your own, whose change set then
  runs. That needs mod loader v0.2.6 or newer: with an older one the game does not find the added archive, and stops at start if the pack is in the start-up set. New pairs in other hash maps have not been tried in the game. New array items were: the colour table
  (`aeedada88c420773.zmt`) with 8 colours added to its 1,010.
- `<entry>.xml` of an RBF0 file: the file is written again whole from the XML, so values, strings,
  text and attributes change, and elements can be added or removed. An attribute's string holds up to
  65,535 bytes (its length is a u16); an element's text any length (a u32, which the game's reader
  takes in pieces: docs/FORMAT.md, "RBF0"); an integer must be an integer, 4 bytes in a file without
  a version word; `<rbf version>` is 1 or absent, as in the game's files. What it does not take is
  refused with the element and line: text beside child elements outside `<rbf-text>`, a value of the
  wrong kind, elements nested more than 256 deep. All 1,493 come back byte for byte unedited.
- A file that names no entry is added under its path's name (`data.rpf/7586dd004de05e68.rpf/phone/app_x/flow/app_x.zmt`
  is name64 of `phone/app_x/flow/app_x`, type `zmt`); RBF0 XML (`<rbf>`, as `convert` writes it) is added
  as the RBF0 file it describes, named without `.xml`. Seen in game: a phone app's flow and screen
  added this way opened from the launcher. A name of 16 hex digits (`4f3db8e29dfc7de2.zmt.xml`) is
  taken as the hash it spells, as for a replacement; such an entry gets no 32-bit hash, which is not known.
  An added `.xml` must be UTF-8, as a replacement must; an `<rbf>` file that does not read is refused, not added as text.
- `<entry>.json`: a text table's texts by label. A label that is there twice, also as its hash, is refused. A changed text no longer than the old one goes over it;
  other changed texts go at the end of the last string page (a table keeps up to 1 MiB of text per page).
  When they do not fit there, every text of the table is written again into its own pages, the old texts
  nothing points at dropped and equal texts shared, and a new page is added only when those are full
  (issue #10). The game crashed on English `global` given 5 pages where it ships 3; repacked into its 3 pages,
  all 36,888 labels in Arabic letters (2.67 MiB) read back the same and show in the game (the fiftieth and
  fifty-second launches, 2026-12-19). Russian `global` ships 4 pages. A label the table does not have is added (by its name,
  which is hashed with joaat as the game's scripts hash it, or as `0x` and 8 hex digits), up to 7/8 of
  its map (`global`: 20,456 more); whether the game shows an added label has not been tried. A label left out of the
  JSON keeps its text; a label given twice takes the last text given.
- `<entry>.ztd/<texture>.png`: a texture, at its size. Every mip level is made from the image (box
  filter), encoded in the texture's own format (BC1-5, BC6H and BC7 by block_compression; BC6H from the
  PNG's samples as values 0 to 1, as a PNG holds no more range; RGBA/BGRA, 16-bit
  R from 16-bit grey, and the pixel formats from the PNG form `convert` writes, the exact inverse) and
  tiled the way the console reads it. BC1 has no half see-through pixels: one with alpha under 128 is
  see-through and loses its colour, and the rest are solid. Save the image without alpha when its alpha is something
  else, such as a height or a gloss mask. A line one pixel wide can go missing on the small mip levels. The levels made
  from a DDS with one level follow the same rule. The mip levels of a leaf or a fence with black under its see-through
  pixels are made with the colour weighted by alpha, so that they get no dark edge. That takes an sRGB format with an
  alpha other than BC1, at least 1 in 1,000 pixels with alpha under 16, and at least 99% of those with R, G and B under
  10. Everything else is a plain average, as the game's own mip levels are. Only what the image changes is encoded again: a block of 4x4
  (a pixel, in a pixel format) keeps its stored bytes when none of the level-0 pixels it is made from
  changed, so a painted square changes its own blocks and the mip blocks made from them, and the rest
  of the texture, the game's own mip levels included, stays as it was. A 16-bit PNG of an 8-bit
  texture's own pixels changes nothing. A texture name that differs from the dictionary's only in
  letter case is refused with the name to give.
- `<entry>.ztd/<texture>.dds`: a texture as DDS, taken without decoding when it has the texture's own
  size and format: its levels' bytes become the texture's. The DX10 header is taken, and the FourCC
  forms of the same formats (DXT1, DXT3, DXT5, ATI1/BC4U, BC4S, ATI2/BC5U, BC5S, and the D3DFMT numbers
  111 to 114 of R16F, G16R16F, A16B16G16R16F and R32F); a format's sRGB and UNORM forms count as one. A
  DDS with fewer levels than the texture: the missing ones are made from its last level by the box
  filter (weighted by alpha when level 0 is such a leaf or fence, as for a PNG), where vicerpf decodes and encodes the format (not BC2, BC6H, DXGI 10 and 41: refused); levels
  past the texture's are left out. Another size or format, a cube map, a volume or an array is refused
  with what the texture is. A `.png` and a `.dds` for one texture in one folder are an error naming
  both. `convert --dds` of all 2,612 dictionaries and back gives each its own bytes (an ignored test);
  `mod pack` of 57 dictionaries of textures.rpf and data.rpf (387 DDS files, 92 of them BC6H) rebuilt
  each with the bytes `cat` gives of the game's.
- `<entry>.wav`, or `<entry>/<NNN_hash>.wav` for one sound of a pack, when `convert` wrote a WAV for it
  (a PCM sound): the WAV's samples replace the sound's, and the header's sample count and rate follow the
  file; a loop start the new length does not reach is cleared, and the sound's peak levels are measured
  again. The WAV must be mono and 16-bit PCM (its extensible form too); a WAV of another kind, a `.wav`
  for an Opus sound and an `.opus` for a PCM sound are refused. An impulse response or XMA2 sound (codec 0x02
  or 0x05) cannot be replaced yet: its own file, not edited, changes nothing, and any other is refused.
- `<store>.ttpf/<texture>.png` (a loose texture store, `data/ttdb/ui/ttdb_ui.ttpf/filter_story.png`):
  a store's texture, at its size, in the store's own format, every level the store holds made from the
  image as above. Its chunks are written again as zlib; every other texture keeps its stored bytes. An
  unedited PNG changes nothing: `ttdb_ui.ttpf` (845 MB) comes back byte for byte. `<store>.ttpf/<texture>.dds`
  is taken as a dictionary's DDS is; of the 2,547 store textures read through src/texture.rs (not
  bcpack-rs), each one's own DDS and PNG change nothing (an ignored test). A PNG for a texture the store
  does not have adds one under that name, in the form of a
  texture of the same size that vicerpf reads: of those, the ones of the first DXGI format found of BC7
  sRGB (99), BC7 (98), BC3 sRGB (78) and BC3 (77), else all, and of them the form (format, tile mode,
  levels) most have, then the first in the store. So one BC7 sRGB texture of that size gives the added
  one its sRGB form, even beside many BC7 ones. A DDS adds one too, in the form of a texture of its size and its own DXGI
  format (the sRGB twin counts when there is none of the exact one). A PNG or DDS of another size than a texture the store has
  gives it that size the same way: it takes the form of a texture of the new size, the index entry of its
  hash is replaced, and its old chunks stay in the file unread (`a_texture_of_the_ui_store_takes_a_new_size`
  gives a 128 x 128 texture of `ttdb_ui.ttpf` 256 x 256 and reads the store back). A size the store has no readable texture of is refused. So is a
  DDS in a format that no texture of its size has, and in a store named `_<i>_<n>` (`ttdb_maps_3_7`) a texture whose hash & n is not i: the error names
  the store it belongs in. `mod pack` and `mod check` warn for each one added, naming the file and the hash,
  since a misspelt name adds a texture nothing reads. They also warn when a picture with half see-through
  pixels (more than 1 in 20) ends up as BC1, which has none, and name the next larger size at which the store
  has a BC7 or BC3 texture. `ttdb_props.ttpf` has only BC1 at 256 x 128, for example, and BC7 at 256 x 256.
  Stretch the picture to that size. A model still looks right, because its UVs stay the same. A phone or menu
  picture may come out in the wrong shape, that is not tested. Seen in game: three added to `ttdb_ui.ttpf`,
  drawn by name in a phone screen (each declared in its flow as a tiled texture resource).
- `<entry>.glb`, a model (`.zdr`, `.zdd`, `.zft`) as `convert` wrote it, edited. The moved vertices, normals
  and texture coordinates (every UV set the entry has) go back into the entry's own vertex data, the bounds and the meshlet radii
  follow, and nothing else changes: a glb you did not edit gives the entry's own bytes (checked on 6,780
  models). You can move, scale, sculpt and re-UV in Blender, on the mesh or on its object. Keep the faces:
  the same triangles in the same order, so no loop cuts, extrudes, deletes or merges. Blender may write
  vertices in another order or twice; that is taken. A different number of triangles, a mesh left out or
  added, another material, another skeleton or a moved bone is refused, and the message says what to do.
  Keep the number and the order of a mesh's UV maps, or only the first: a file with one of the others gone is refused.
  Tried in the game with one stock car whose second UV set was changed: it loads and draws. Sets 3 and 4 were not tried there.
  Not written: bone numbers and weights, tangents, colours, a UV set the entry does not have, a set that
  holds packed bits and no coordinates (`TEXCOORD_5` of the cars checked) and a fragment's collision, so a
  part with a normal map may light wrongly where you changed its UVs. A changed normal turns the tangent with it
  in a model that keeps both in one word (most props).
  The lower levels of detail in the same entry, which the game draws from farther away, are not in the glb. They
  follow your edit by themselves, each vertex with the closest spot of the nearest level. A level that would come
  out as another shape stays the game's own, and a note says which one. This was not tried in the game yet.
  Other entries of the same thing (`_hi`, `_mid`, `_batchlod`) don't follow: edit each one.
  `mod check` and `mod pack` name the ones in the same archive that your mod leaves out.
  A skinned mesh (one that follows bones) takes its vertices, not its object's matrix, as glTF says. A meshlet's radius grows by what its vertices moved; its centre and cone are not known,
  so a part pulled far out may be culled early at the screen's edge. Textures stay: use `<entry>.ztd/<texture>.png`.
  A vehicle's wheels in the same glb are other entries and are skipped.
  For a model with other faces (a cube, your own prop), `vicerpf fit <donor>.glb <model> -o <entry>.glb` makes
  that glb from a donor prop: `<model>` is a `.glb` or an `.obj`, and each of its triangles takes a triangle of
  the donor's largest mesh that shares no corner with another taken one; every other vertex goes to the middle
  of your model, where the triangles left over fold away. A corner with no normal (an OBJ without `vn`) gets its
  triangle's face normal. The donor needs at least as many free triangles as
  your model has (it says how many it can give). Copy the packed entry under a new name and give it an
  archetype to make a new prop (see `mod pack --loose` under Mods). When the glb goes back in, the lower levels of
  detail in the same entry get your model too. One with room for fewer triangles gets a simpler version of it, at
  most 3% of its size away. This was not tried in the game yet. Limits: the collision stays the donor's, a model with hollows can
  show a folded triangle, and a lower level stays the donor's where it has no part with the material your model is
  on, or no room for a version that still looks like your model. `mod pack` says in a note which level that is and why. Another donor can help.
  If a file is at `-o` already, `fit` leaves it as it is and exits 1. `--overwrite` writes over it.
- `<entry>.glb`, an animation clip (`.zcd`) or dictionary (`.zad`, not tried in the game yet): the glTF
  animation named after the clip (as `convert --clip` adds it to a ped's glb), and `2#<clip>` and so on if it
  has them, edited. Each bone's rotation and translation channel sets that bone's track, sampled at the
  track's frames, and tracks with no channel keep their values. The clip keeps its bones. If your animation is shorter or
  longer than the clip, the clip gets its length when it can (next paragraph). A sequence whose values did not change keeps its bytes, so a glb you did not edit gives
  the clip's own bytes. A changed sequence is written again whole with static and 16-bit channels, also the
  tracks in it you did not touch (a camera's too): those keep their values to about 0.0001 (less exact
  when a track moves more than 13 units: to a 130,000th of how far it moves), and a rotation to less than a tenth of
  a degree. It goes at the end of the clip, so the clip grows (a female
  walk with one arm turned: 128 KiB to 320 KiB, a whole 64 KiB block, as the page map has no slot for a
  second). No sequence is over 96 KiB, the most the game's own have, so when a changed one gets larger, all
  sequences of that part of the clip are written again in smaller ones, also those you did not change. Bake cubic splines to linear keys first. A changed clip plays in the
  game (the twenty-ninth to thirty-third launches in [TEST-LOG.md](TEST-LOG.md)); a picture check of the pose is not done yet.
  A new length can be given to a `.zcd` with one clip in it that plays its animations whole, from start to end: 602 of the 2,937 in
  the two archives it was tried on, and 240 of those got one at half and at twice their length. The last key of your animation is the clip's end, and `mod pack` says in a note how long
  the clip was and is. Each part of the clip keeps its own frames a second. One of few frames a second can end a little after the clip.
  It keeps its own speed up to its last whole frame before the clip's end, as in the game's own clips. What is not in the glb
  (the ped's own movement, the step phase) and the clip's events are spread over the new time, so at half the length the ped goes the same
  way in half the time. A difference of up to a 24th of a second is no new length, as Blender saves whole
  frames, and an animation of a 24th of a second or less gives none: the clip keeps its length and holds the last pose, and `mod pack` says so.
  In a `.glb` that vicerpf 0.18.0 or older made, the slow parts end late. Convert the clip again before you change its length, or
  the late end becomes the clip's. If your last key lies after the clip's end, but not after the end of its slowest part, it's a new length only when a bone moves
  on there. If nothing does, the clip keeps its length and `mod pack` says so. If the glb has several animations for the clip and one ends
  before the others, its bones wait in their last pose, and `mod pack` tells you which one. A glb in which nothing moves is a pose, and the clip holds it for its own length. In all other clips and in dictionaries
  the length stays: keys after the end are left out, the last pose is held to the end, and `mod pack` says why in a warning. The
  motions (`.zpm`) and matchers (`.zmmd`) that use a walk have its length too, and those are not changed. A clip of a new length was
  not tried in the game yet.
  Up to 0.18.0 an edited clip could have the ped's own movement (its root motion) read from the wrong place. To repair one,
  put your `.glb` on the game's own clip again and take the old edited clip out of the mod. With the old one as the base
  the fault stays, and nothing tells you. The fix was not tried in the game yet.
  Up to 0.18.0 a bone, or the ped itself, could also snap for one frame where it turns past half a turn. Putting your `.glb` on
  the game's own clip again repairs that too. This was not tried in the game yet either.
- `<entry>/new_<name>.glb`, a clip added to a `.zcd`: `anim.rpf/.../walks.zcd/new_strut.glb` adds the clip `strut` to `walks`. The glb is one that
  `convert --clip` wrote, edited, with one animation or one named `strut`. vicerpf copies the clip of the file that is most like it and
  puts your animation in the copy: the clip that has the name of your glTF animation, else one that plays what `convert` gave that name, else the one that
  moves the most of the same bones. Of two alike it takes the one nearest to your animation's length. A note says which one it took. The new clip plays your animation from its start to its
  end and is as long as it. What a glTF doesn't have, like the ped's own movement and the events, comes from the clip it is a copy of, over the new time.
  Most of the game's clips play only a piece of a long animation. `convert --clip <file>/<clip>` gives you that piece alone. Without the clip's name you get
  the whole animations of the file, one take for all its clips, and the fingers can be at another time than the body there. If you
  leave that as long as it was, the new clip plays all of it. `mod pack` usually warns you then, but not always. The file's own clips don't change. One folder can have several new clips, also beside an `<entry>.glb`.
  When two mods add a clip of the same name to a file, the later one's is used, and a note says so.
  A name has letters, digits, `_`, `@`, `-` and `^`, up to 100 of them, and can't be one the dictionary has. Nothing plays the new
  clip by itself: a script or a mod has to ask for the dictionary and the clip's name, and the note has both. The dictionary is the file's name, but a file that
  starts with `mega_` holds several, and there it is the one of the clip that yours is a copy of. A `.zad` takes no new clips. This was not tried in the game yet.
- `<entry>.swf`, a menu (`.gfx`): the movie, edited in a Flash tool, saved uncompressed or with zlib. An unedited one gives
  back the entry's own bytes. The tool has to keep tags it does not know: the game's menus have two kinds of their own
  (1000 and 1009, which names a picture), and a movie that lost all of one kind is refused. Not tried with a Flash
  tool or in the game yet.
- `<entry>.json`, an animation network (`.mrf`): the file written again. Sizes and offsets are worked out, so nodes, states and
  transitions can be added or taken out: give a new node a number of its own and use that where others point at it. The first
  node stays the first. How many nodes a state has and their ids are worked out too. A node belongs to one state. In a state
  with `wiring`, give a new node an `id` that no other node of that state has, and when you take a node out, take its record out of
  `wiring` too. A dictionary that a clip comes from should be in `dictionaries` too, as in the game's files. A key that is not known is an error. An unedited
  one gives back the entry's own bytes. Not tried in the game yet.
- `<entry>.json`, frame filters (`.zfd`): the file written again. You can change weights and add or take out entries and whole
  filters. If each entry of a filter has a bone and a kind and nothing else but its weight, their order does not matter. In any
  other filter the first entry that fits a bone wins, so put the general ones last. A key that is not known is an error. An
  unedited one gives back the entry's own bytes. Not tried in the game yet.
- `<entry>.json`, the pieces of a fragment (`.zft`): the numbers written in place. In each group you can change `strength`, `pass_up`,
  `pass_down`, `health`, `least_damage`, and the `min` and `max` of a `turn` or a `slide`. A `strength` of `null` means the group never
  breaks off. A group that never broke off can get a number. All but the turns and slides are from 0 to 65504, and the file keeps about 3 digits of
  them (2001 stays 2001, 20010 becomes 20016). Only the `axes` of a joint move, so a range on another axis does nothing. The file also says for each group how
  weak its weakest spot is, and vicerpf works that out again as the game does. Any other change is an error: the weight, the shapes, the bones and the
  number of groups stay as they are. It can go in with an edited `.glb` of the same model, and two mods can each change numbers of one fragment. An unedited one
  gives back the entry's own bytes. Not tried in the game yet.
- `<entry>.json`, particle effects (`.zpt`): the numbers and hashes written in place. You can change the numbers of every key and field, a
  value like `+78`, and the `texture` of a shader (a hash, or the name of the texture). A field that is left out is 0. You can add it if the file
  has a place for it, but you cannot add or take out keys, curves, events, particles or anything else in a list. The times of a curve's keys
  go from 0 to 1 and never down. Names, ids, options and the hashes in `+40` and `+58` stay as they are. The file has most curves
  twice, as keys and baked into a small texture, and vicerpf bakes a changed one again. The numbers of such a curve go from
  -65504 to 65504, because the texture holds no more. Two mods can each change numbers of one file. An unedited one
  gives back the entry's own bytes. Not tried in the game yet.
- `<entry>.json`, motion matchers (`.zmmd`): the costs and flags written in place. You can change what a `position`, `rotation`,
  `velocity` or other part of a feature costs, from 0 up, and the `flags` of a range. A higher cost makes the game look for a clip
  that is closer in that part. Only how the costs compare counts, so vicerpf scales them to add up to 1 again, and at least one has to be
  above 0. A range with `flags` 0 is never picked. Any other change is an error: the clips, the ranges, the bones and `measured_from`
  stay as they are. Two mods can each change numbers of one file. An unedited one gives back the entry's own bytes. Not tried in the
  game yet.
- `<entry>.json`, audio settings (`.dat<number>.rel`): you can change these, and any other change is an error:
  - The `value` of an audio config item. A text can have up to 63 bytes.
  - The `name` in `uses`, so an item plays or uses another one. It has to be of the type that `in` says. vicerpf does not check
    that it exists.
  - The `bank` and the `sound` in `banks`, so an item plays another sound. For one you added as `new_<name>.wav`, write
    `<name>`. vicerpf does not check that they exist.
  - The names in one of the `groups` at the end. Every item with that group's number changes with it.
  - The `group` number of an item. To give one item a group of its own, add a list at the end of `groups` and use its number. The first
    one is 0. A group can have as many names as the longest one of the file.
  - The `data` of an item, as long as its length, its kind and the places of its names and groups stay. What most of these bytes
    mean is not known, so expect surprises.

  Two mods can each change one file. If both change the `data` or `value` of one item, or the names of one group, the last one wins. An
  unedited one gives back the entry's own bytes. Not tried in the game yet.
- `<entry>.json`, data tables (`.zdatb`): written in place. You can change a `text` (up to 33 bytes), a `place`, the two names in
  `script`, and the bytes of the other columns, as long as their length stays. Any other change is an error: the rows stay in their
  order, with their `key`, `page`, `slot`, ids, `name` and `kind`. Two mods can each change one file. If both change the same number,
  name or text, the last one wins. An unedited one gives back the entry's own bytes. Not tried in the game yet.
- `<entry>.json`, navmeshes (`.znv`): written in place. You can change these, and any other change is an error:
  - The `kinds` of a polygon: `road`, `main_road`, `highway`, `pavement`, `interior`, `foliage`, `shelter`, `isolated` and `escalator`.
    A `main_road` has to be a `road` too, and a `highway` both of them. `water`, `object` and `cell_edge` stay.
  - The `depth_class` of water, from 1 to 4.
  - The numbers in `clearance` and `object_clearance`, from 0 to 7.97 in steps of 1/32 m. The game compares them with how wide the ped is.
    `clearance` stays 0 on an edge with nothing on the other side, and `object_clearance` stays 0 on a polygon an object stands on.
  - The `climb` (up to 3.94), `drop` (up to 15.75) and `heading` of a link. A link to another cell stays as it is, for that cell's
    file has it too.

  The polygons, their corners and their `neighbours` stay, so new ground cannot be made this way. `convert` writes a `.glb` beside the
  `.json`. Nothing is taken from it, and `mod pack` says so when it is there. Two mods can each change one file. If both change
  the same number, or add and take out the same kind, the last one wins. An unedited one gives back the entry's own bytes. Not tried in the game yet.
- A sound from any common file: `<NNN_hash>.wav` (PCM of 8 to 32 bits, or float, any rate and channels),
  `.ogg` (Ogg Vorbis), `.flac` or `.mp3` is decoded (lewton, claxon, puremp3), given the stream's channels
  (mono is the average) and rate (linear interpolation), and encoded as the stream holds it: Ogg Opus in
  20 ms frames by ropus (a pure-Rust port of libopus, so the pre-skip is libopus's 312) for an Opus stream,
  a 16-bit mono WAV for a PCM one. A 16-bit mono WAV at a PCM stream's own rate is taken as it is. The
  peak levels (tag 0x36) of a replaced Opus sound are measured again from the new sound, as for PCM, and
  so are its loudness records (tag 0xB2: a level for each 400 ms window, every 4,800 samples). In issue #14
  the old peaks cut words out of a dubbed scripted line: in a blind test under Darner, lines given the old peak
  list dropped exactly the syllables where it says 0, and lines given the old loudness records did not drop any.
  Measuring the peaks again (since 0.5.0) is the fix. The loudness records do not decide whether a line is heard,
  for scripted speech under Darner nor for Jason's ambient speech under larp, where a replaced line played at its
  own level with every record set to -100 dB (the sixty-second launch in [TEST-LOG.md](TEST-LOG.md)); they are written again anyway.
  `convert --wav` writes Opus sounds as 16-bit WAV at 48 kHz (pre-skip left out). A WAV with the same samples as that one
  gives the sound's own packets back, so an unedited one changes nothing. On the real package the
  pause menu's music pack decodes, and a stream replaced from a 3 s WAV tone reads back 3.02 s long at the
  tone's loudness (`a_game_sound_is_replaced_from_a_wav`).
- A new sound in a pack: `<entry>/new_<name>.<ext>`, any of the sound files above. Only in a streamed pack:
  a pack the game loads whole (746 of the 5,125, listed in its audio metadata) must keep its size, so a mod that
  changes it, by a new sound or a longer one, is refused with that reason (FORMAT.md, AWC sounds). To replace a sound in
  one, give a `.wav`, `.ogg`, `.flac` or `.mp3` that is as long as the old sound or shorter. vicerpf puts silence after a shorter
  one, cuts less than 20 ms off one that is that much longer, and encodes it at the bitrate that fills the 2 KiB pages of the old one, so the pack keeps its size. A sound that is longer by more is refused. An `.opus` goes in as it is, and is
  refused when its pages are more or fewer. Not tried in the game yet. Its stream's id is the
  joaat of the name in 29 bits, as the pack's ids are, or the name itself when it is 8 hex digits
  (`new_0f59ec87.wav`). The new stream is a copy of the pack's first Opus sound (or PCM one, when it has
  no Opus sound) with the file's sound in it, and goes where its id sorts: all 71,676 packs of the
  package keep their streams in the order of their ids (4 have one id twice). The header's tables grow
  with it: its first tag in flag 0x10000's, and a 0 in flag 0x200000's (what those values are is not
  known; the music stream's is 0, and sounds replaced in the tenth launch kept theirs and played). An id
  the pack has is refused, and so is a pack with no Opus or PCM sound (the music packs, and banks of
  codec 0x02 or 0x05). On the real package two sounds added to a prop's pack of 117 read back as the
  tone, and the 117 keep theirs (`a_sound_is_added_to_a_game_bank`). The game finds a sound through the
  sound metadata, so a new one plays only once something there names it: `banks` in the JSON of the audio settings, below.
- `<entry>.opus`, or `<entry>/<NNN_hash>.opus` for one sound of a pack: Ogg Opus, mono or stereo as the
  sound was (`ffmpeg -i in.wav -c:a libopus -frame_duration 20 out.opus`). An AWC stream has no place
  for the Opus pre-skip and is read with libopus's 312 samples, so a file of another pre-skip (libopus's
  low-delay mode, or 2.5 ms frames: 120) is refused, as it would play 192 samples off. NNN picks the
  sound; the hash is the stream's id and must be it (builds up to d0e58a3 wrote another number for
  packs with flag 0x10000, which is taken too, so their folders still go back). The packets go
  into 2 KiB pages with a new seek table and sample count. Music streams (radio songs, score stems) take
  one file per channel and are laid out again block by block; a one-channel stream laid out from its
  own packets is byte for byte the stored one (all 243 music streams of a sample check out).
  A replaced sound's old bytes do not stay in the file: the file is laid out again as the game's own
  are (each tag's data after the one before, in the original's order and with its padding, nothing after
  the last), so replacing a sound or a music stream with one of the same size gives a file of the
  original's length.

Tested: a 36,888-label table, a BC3 dictionary of 45 textures and a 28-sound AWC come back byte for byte
unedited; edits read back as made (an ffmpeg-encoded sound decodes to the same PCM as the file given).
`vicerpf mod check` lists what would not go back before anything is written. Three packs with PCM sounds
(horns, whose other 155 sounds are Opus, and two more) converted and packed unedited gave their own
bytes; sounds of horns replaced by WAVs of 6,377 (the same), 5,000 and 30,000 samples read back as
given, the entry gaining exactly the change in the data and the padding of the game's own files, and a
music stream whose eight channels were replaced by Opus files of the same packets came back at its own
length, differing only inside the packets.

**Blender add-on.** `tools/blender/vicerpf_import.py` adds File > Import > GTA VI model (vicerpf) to Blender (4.2 or
newer; checked on 5.1). It runs vicerpf on your game folder to convert one model, a vehicle with its wheels and
paint, a prop or a ped part, with an animation clip if you give one, and imports the glTF. Install it with Edit >
Preferences > Add-ons > Install from Disk, then set vicerpf.exe (empty: the one on PATH) and the game folder in its
preferences. From Blender, File > Export gives FBX and OBJ of what came in; vicerpf itself writes glTF only.
`blender -b --factory-startup -P tools/blender/test_import.py -- <vicerpf.exe> <game folder> [model] [picture.png]`
imports a model with it headless and says what came in: picador_hi.zft gives 11 meshes, 147,531 vertices, 34
materials and 9 images.

## Plugins

A format vicerpf does not know can be added without changing it. Plugins are programs, and they run with
your rights: they are loaded only from `VICERPF_PLUGINS` or the `plugins` folder of vicerpf's data folder
(never from beside a name list a command is given), and a run that loads any says on stderr which and from
where. A JSON manifest in that folder names the entries it takes and two commands, in any
language. `convert` runs the first with the entry on stdin and writes its stdout to `<entry>.<ext>`;
`mod pack` runs the second with the edited file on stdin (and the original entry in the file named by
`VICERPF_ORIGINAL`) and stores its stdout. A plugin comes before the built-in converters.

In the window (`vicerpf gui`) an entry a plugin takes gets a tab named after the plugin, which shows its output: as
a picture when its extension is png, jpg, gif or svg, else as text. A plugin the window runs can read the rest of
the package itself: `VICERPF_GAME` is the game folder, `VICERPF_EXE` the game's executable and `VICERPF_BIN` this
vicerpf, so `"$VICERPF_BIN" cat "$VICERPF_GAME/audio.rpf/core.metadata.rpf/config/packlist_rel.txt"` gives another
entry and `"$VICERPF_BIN" whatis <hash>` a name. A plugin's output that is text also goes into `search build`'s
full-text index (in place of vicerpf's own reading of that entry) and into `refs build` (the names in it count as
the entry's).

```json
{ "name": "zdr-obj", "match": "*.zdr", "magic": "", "ext": "obj",
  "convert": ["python", "zdr2obj.py"], "back": ["python", "obj2zdr.py"] }
```

A Python file in the same folder is a plugin by itself (a hook). It names what it takes and makes in
module-level names (`MATCH`, `EXT`, optionally `MAGIC` as bytes; one of `MATCH` and `MAGIC` is needed, each a
literal) and defines `convert(name, data)` and, to go back, `back(name, original, data)`; both return bytes.
vicerpf reads the file to see that (Python's `ast` parses it; nothing in it runs) and runs it, with the
system's Python (`python`, else `python3`) through a runner it carries, only when it converts an entry, so it
needs no manifest. The extension has no dot in it (`obj`, not `lf.txt`):

```python
MATCH = "*.txt"   # the entries it takes (a glob on the name)
EXT = "rev"       # convert writes <entry>.rev
def convert(name, data):
    return data[::-1]
def back(name, original, data):   # mod pack: the edited <entry>.rev gives the entry
    return data[::-1]
```

What a hook prints, and anything it or a program it starts writes to standard output, goes to stderr; a hook
that raises fails its entry with the exception's message. A `.py` file without a top-level `convert`, or with
neither `MATCH` nor `MAGIC` as a literal, is left alone (it may be the helper of a command plugin, and its
top-level code never runs when the folder is looked at); one that does not parse is
skipped with a message and does not stop other commands. When a hook and a manifest both take an entry, the
one earlier by file name runs. Each call starts Python, so a hook adds about a quarter of a second to every
run and to every converted entry. A machine without Python says so once and keeps the built-in converters.

Programs built on vicerpf-core implement `vicerpf_core::plugin::Converter` instead, and vicerpf itself
calls all its plugins through that trait (the command plugins above are one implementation). The window shows
what a plugin makes in a tab with the plugin's name (a PNG, JPG, GIF or SVG as a picture, anything else as text),
and text a plugin makes goes into the `search` and `refs` indexes when they are built. A plugin takes one entry
and makes one file, with no access to the archive, other entries or names (only `VICERPF_ENTRY` and the entry's
bytes).

## Mount

```
vicerpf mount D:\Games\GTA6              # serves http://127.0.0.1:8090/ until Ctrl+C (--port for another)
net use V: http://127.0.0.1:8090/                     # Windows: the package as drive V:
```

The package becomes a read-only folder tree: every archive, nested ones included, is a folder, and
every entry is a file decoded when it is read, under its name. Any program can then open game files
directly (`dir V:\common.rpf\data`, an editor, a texture tool, ripgrep). It is a WebDAV share on
127.0.0.1, so no driver is needed: Windows maps it with `net use` (the WebClient service; files over
50 MB need its `FileSizeLimitInBytes` registry value raised), macOS Finder connects with Go > Connect
to Server, Linux with `gio mount dav://127.0.0.1:8090/` or davfs2. Startup reads every archive's table
(about 30 s for the whole package).

## Catalogs

`vicerpf catalog weapons <game folder>` lists the game's weapons from their metadata: each one's display name (as the
game shows it) and its base model, then the counts. With `--json`, an object a weapon:

```
vicerpf catalog weapons D:\GTA6
weapon_pistol_service  Duke 1922  w_pi_duke_01
...
112 weapons: 73 with a name (64 of them with a model), 39 without (not held by a player)
```

A weapon without a name is one no player holds (vehicle weapons, animals, kinds of damage), and says so. The
fields are in FORMAT.md, "Weapons".

`vicerpf catalog items <game folder>` lists every item the game gives a name to, from the 22 `idb_*` text tables of
data.rpf's `data/lang/american_final.rpf`: the kind (the table's name after idb_), the hash the game keys it by and
its name. 1.0.2.1 has 13,197: vehiclemod 4,955, clothing 3,207, shop_menu 1,396, cosmetic 1,039, vehicle 644,
weapon_mod 562, fee 484, weapon 362, weapon_decoration 219, consumable 97, commodity 47, phone_mod 45, document 31,
ammo 24, narration 23, tool 23, vehicle_weaponspec 12, valuable 10, container 9, bundle 6, core_item 1 and
currency 1. Props and interiors have no such table; they are catalogued from where their models are (below).

`vicerpf catalog export <game folder> -o <folder>` writes the things a mod or a menu picks from with keys that stay the
same in every build, as `<kind>.json` (a list of objects) and `<kind>.csv` for each kind. ViceHook's runtime catalogs
use the same form. Each entry is `kind`, `key` (the id the game takes for it, in lower-case hex: 8 digits for a joaat,
16 for a name64), `id` (its internal name where vicerpf knows it), `label` (the joaat of its text, 8 digits) and `name`
(that text in English, from the `idb_*` tables of `data/lang/american_final.rpf`); a part and a paint also have
`slot`, `models` and, for a step, `values`. Each kind comes from the file the game reads it from, so its count is the
game's. In 1.0.2.1 it writes 63,663 entries in 17 s, and as many of each kind from the PS5 build 01.002.001 (a run by
the author of #28, not by us):

- `weapon` (131), `clothing` (4,859) and `kit` (1,452): the items of those groups of the item database,
  story000.rpf's `data/itemdatabase/catalog_sp.rpf/catalog_sp.zmt` (an item is a `kEY`, its bytes low first, and a
  `Group`: E68A4A98, C2286F01 and B9B40A57). The key is the item key the scripts use, and also its text's label (a
  weapon's is the joaat of its WEAPONSPEC_ name: 63701876, "Duke 1922"). Most clothing and every kit have no text.
  The WEAPONSPEC_ names are not in the executable or the tables, so a weapon's id is empty.
- `vehicle` (327): each folder of packs.rpf's `vehicle_metadata.rpf` with a vehicleinfo, keyed by the name64 of its
  name (banshee: 4892be1f9e76de37, the key of the game's model table), its label the item key its metadata holds
  (member 0x73B59518, the key of its idb_vehicle entry).
- `ped` (2,715): each kit file of packs.rpf's `character_kits_streamed.rpf`, keyed by its entry's name64 (the
  model's: a_f_m_aa_corporate_formal_mixed_high_00 is 05fe32fb3876d61d), its id empty where the name list has no
  name for it (218). The game's model table has 2,714 peds.
- `part` (51,953) and `paint` (830): the records of the vehicle part catalogue, `common_vehicle` and
  `lights_and_vehicleinfo` of vehicle_metadata.rpf (52,783 between them, as the game holds), each a part id, its slot
  and its label (from data.rpf's `data/vehicles/common_vehicle` where these give none). A paint is a part whose slot
  is paint1_premix to paint5_premix. 33,855 parts have a label; it is not a key of the idb tables, so they have no
  name.
  `models` lists the vehicles whose `vehicleinfo` names the part (any `0x` value in it equal to the part id): 29,763
  parts are named by one model, 8,628 by several and 13,562 by none (wheels, tyres, paints, stickers and 25 parts
  named nowhere). So a part fits a car when the car is in `models` or `models` is empty. That is the data's answer;
  the game's own add routine checks neither.
  `values` is for the 356 step presets (rim size, wheel size, width, camber and the like): the record the step's
  member 0x61E1E572 names, with only the members that differ between the steps of its slot. Rim step 3459b82d is
  `{"3d37e0df": 0.7, "af61c6da": 0}`; wheel sizes are member 50a76e0e (-0.1 to 1.2), widths `width` (-0.18 to 1.0).
  The CSV has both as one field each, `banshee;deviant` and `3d37e0df=0.7;af61c6da=0`.
- `shopitem` (1,396): the entries of idb_shop_menu.

It needs no name list: the idb tables, the part catalogue and the vehicles' folders are found by their names' hashes
(the 327 folder names are built in, from vicerpf's own list), and a kit with no name in the list keeps its key with an
empty id. With an empty list the files are the same but for those ids.

Checked against what ViceHook read in the game (17 entries of weapon, clothing, kit, vehicle, ped and part, in
1.0.2.1 under larp): every key is in the export, with the same id, label and name where the game gave one.

`vicerpf catalog glb <game folder> <kind> <key> -o <file.glb>` writes the model of one entry of the export as one
glTF binary to make a thumbnail from. The kind is `vehicle`, `weapon`, `ped` or `clothing` and the key is the export's. It exits
0 with the file written, or non-zero with a one-line reason. The file holds only the highest level of detail (a ped or
a clothing item: the one its kit names), with no glass, skins or animation, and each material keeps only its base colour texture,
embedded as PNG at 512 pixels a side or less (the rest of a material keeps its colour factor). Only a person needs the
name list: some textures of their parts are found by the part's name. With an empty list the barstaff `301ae4367f491ee3`
has a texture on 11 of its 37 materials, not on all 37, and the command says so.

- A vehicle is its body, `<folder>_hi.zft` in one of the 45 vehicle archives of levels.rpf, with its rims and tyres
  at the wheels and its paint, as `convert` gives it. The banshee takes 3.5 s and comes to 7.8 MB.
- A weapon is put together from its parts. Its weaponinfo lists the parts and, for each slot (frame, barrel, grip,
  magazine, slide, sights), the options. An item can have a build of its own: the hammer's weaponinfo holds the
  wrenches and the mallet too. A slot takes its first option whose condition holds, with the tags of the default parts
  on. A slot whose first option is a shared attachment (a scope, a light, a muzzle device) stays empty, so a mount for
  a scope does too. Each part goes where its root bone `AAP_<x>` meets the bone `WAP_<x>` of a part already placed
  (the frame on the root's WAP_Frame, the barrel on the frame's WAP_Barrel). Melee and thrown weapons are props: a
  wrench, a gas can or a volleyball. In 1.0.2.1, 116 of the 131 weapons come out. The other 15 have no model: Unarmed,
  the Sticky Bomb and 13 items with no name. A gun's own textures mostly don't come through yet, so its parts have
  their colour factor; a prop's do.
- A ped is what its kit (`character_kits_streamed.rpf`) wears, put on the skeleton its definition in
  `packs/base/data/metapeds.zmt` names, as `convert --join` does it. An animal wears the first outfit of its kit: the
  tiger is its body, head, eyes, teeth and two fur layers, with their textures. A person wears the first outfit tagged as
  a character, and the head and the body that outfit names. A part names its drawable by name64, or the part it is a
  style of. The drawables are `.zdd` files of the 33 metapeds archives of packs.rpf. A person takes 3 to 6 s and comes
  to 2 to 4 MB. In 1.0.2.1, of every tenth ped of the export (272), 269 come out. The other 3 name drawables that are
  not in those archives, and exit non-zero. The two playable characters, `player_story000_00` and `_01`, are refused for
  the same reason. So is a ped with no body to draw: the kit of nine, `cs_tomas_kid` for one, holds only a hidden polygon
  of two triangles, and that of `m_rob_veh_m_03` only a mask.
- A person's picture is not how they look in the game. Most people of one sex have the same face, the base head,
  because the game shapes and colours a face when it builds the ped. Only the eyes are the ped's own. A few have a head of
  their own. Most have no hair or beard. The colours and the skin tone are stand-ins and can differ from one part to the next. Skin shows through
  clothes and shoes in places. A watch is left out, because its model lies at the ped's feet.
- A clothing item is one piece on its own, with nobody in it: for now, one that is a part of a playable character's
  kit (`player_story000_00` or `_01`): 269 of the export's 4,859, and one more whose drawable is not in the archives. The item's part names the part it is a style of,
  and that one lists its shapes, each with a drawable. The picture is of the shape named Base, or of the first one
  where there is no Base. Styles of one part share the drawable, so their pictures are the same: the game puts a
  style's own colours on with its material system, which this does not read. Any other item exits non-zero.

`vicerpf catalog peds <game folder>` lists the peds' base fragments, packs.rpf's
`packs/base/models/metaped_fragments.rpf` (a ped is one of them dressed with the parts its kits list), each with its
kind by the prefix of its name: 330 in 1.0.2.1, 122 mammals (crm_), 77 birds (crb_), 57 fish (crf_), 31 reptiles
(crr_), 22 human bodies (ambient_), 7 amphibians (cra_), 6 crustaceans (crc_), 6 animals of the older naming
(a_c_) and 2 insects or spiders (cri_). `--glb <folder>` converts each one there, for `tools/render_glb.py`.

`catalog weapons`, `catalog items` and `catalog peds` read the PS5 build 01.002.001 too, with the same counts (a run by the
author of #29 with a name list from `vicerpf names build`, not by us).

`vicerpf catalog props <game folder>` lists every prop model, the `.zft` fragments and `.zdr` drawables of the
archives under levels.rpf's `levels/americas/props/<category>/`, each with its category (the folder), its archive and
its kind. 1.0.2.1 has 36,457 in 27 categories: commercial 5,793, signs 5,014, roadside 4,846, level_design 3,063,
furniture 2,972, batchslod 2,856 (whole groups of props in one low-detail model), interiors 2,116, lighting 1,939,
building 1,681, storage 1,071, industrial 952, doors 848, recreational 765, vehicles_static 660, garden 305,
electronics 295, destruction 257, motorsport 248, tools 223, vfx 152, statues 134, rural 131, vendor 46, structures
44, secmotion_hair 26, code 18 and animation 2. The `_metadata` archives beside them hold the archetypes, not models,
and are left out. `--glb <folder>` converts each prop there.

`vicerpf catalog interiors <game folder>` lists every interior, an archive under levels.rpf's
`levels/americas/interiors/<kind>/`, with its count of models: 91 in 1.0.2.1, 52 unique and 39 instanced (one
building used in several places). `--glb <folder>` writes all of an interior's models together as `<name>.glb`. Its
picture shows the interior's outer shell from the side, so it says what the place is shaped like, not what is in it.
The largest (dn_interiors, 2,318 models) take minutes and several GB each.

Each model is one file of the `--glb` folder: a `/` in its name, or a character a file name cannot have, becomes
`_`. When that is the file of a model already written, `catalog` stops with the error `<file> is already the file of
<other name>: their names come out as one file name, so <name> is not written`.

Pictures: `--glb <folder>` also writes each named weapon's base model (its `_hi` entry) there as `<id>.glb`. A
`.glb` of the same name in the folder is replaced, also for peds, props and interiors.
`tools/render_glb.py` renders every `.glb` of a folder to a PNG beside it with Blender (any recent version, no
add-ons): `blender -b --factory-startup -P tools/render_glb.py -- <folder> 384`. It looks along the model's
thinnest axis (a weapon side-on) and crops the picture to what is drawn. The 64 weapons with a model render; most
guns come out as dark grey shapes: the textures their models name are 4 x 4 (weapon_pistol_service's base colour is
a flat (63, 64, 63)), so the full-size ones are somewhere these models do not point to.

## Search and compare

```
vicerpf index D:\Games\GTA6            # once (2.4 s): find then reads the index
vicerpf find  D:\Games\GTA6 "*picador*"  # 0.7 s instead of 1.7 s
vicerpf grep  common.rpf VERSION_NUMBER -i           # entries whose decoded contents hold a string (not those over 64 MB: --max-mb)
vicerpf diff  old\common.rpf new\common.rpf          # or two game folders; --json for one object
vicerpf diff  old new --changelog changes.md --mods   # a Markdown changelog; installed mods it breaks
                                                    # (when changes.md is there already: --overwrite)
vicerpf diff  old new --things                      # vehicles, weapons, items, labels, natives added or removed
vicerpf refs-native D:\Games\GTA6 SET_PED_CONFIG_FLAG   # every script call of a native, with its arguments
vicerpf refs  D:\Games\GTA6 build        # once: what every entry mentions
vicerpf refs  D:\Games\GTA6 picador      # entries that mention it; for an entry path,
                                                    # also the entries it mentions, and for a
                                                    # model the textures its shaders name
vicerpf search D:\Games\GTA6 build       # once: the full-text index
vicerpf search D:\Games\GTA6 picador     # entries whose text holds the words, with the line
vicerpf hash  picador                                 # joaat and name64 of a text
vicerpf hash  joaat picador                           # only that hash, bare (also murmur, name64)
vicerpf whatis 0x59E0FBF3 --exe game_scarlett_master.exe   # names with that hash
vicerpf whatis -131971534                           # decimal, negative for a signed joaat
```

`refs build` reads every entry once, except those over 64 MB (resources: the virtual block, where references are)
and records each known name it finds: as text, as the joaat of a listed name (aligned u32), or as an entry's name64
(aligned u64). `refs <name>` then answers from a memory-mapped file. A 32-bit hash (`refs <game>
0x59E0FBF3`) is the joaat of the listed names that have it: it lists the entries that mention any of
them; a hash no listed name has is looked up in the full-text index below, when there is one (it finds
a label's hash in the tables that hold it). An entry's own list leaves joaat matches out (a u32 matches
one of a million names by chance about once in 4,000 values) and the text matches of names shorter than
6 characters (random bytes in a model spell `5c` and `69`, the names of sound packs) and of names that more
than 8 entries have (one word of a model found a `standing.zmt` in each of 52 folders: it does not say which
is meant) unless `--all`.
For a model (`.zdr`, `.zdd`, `.zft`) `refs` also lists the textures its shaders name, every map (the
diffuse, bump and specular maps and the rest of a shader's texture entries), each once with the maps
that name it, by hash (and name where the name list has one) and with where it is held: a texture store
(`data/ttdb/...ttpf` beside the executable) or a texture dictionary, found through the full-text index
below. The index records the archives and the name list it was built from, as the full-text index does,
and `refs` says when they have changed since.

`search build` reads every entry once (up to 64 MB; models, collision and vertex buffers are not read)
and builds a full-text index ([tantivy](https://github.com/quickwit-oss/tantivy)) of each entry's path
and decoded text: PSIN and RBF0 files as the XML `convert` writes, text tables as label and text, the names of a
texture dictionary's textures with their name64 (so a texture's hash finds its dictionary; a dictionary
whose textures do not all decode, 9 of the 2,612 in 1.0.2.1, is indexed by its path only), and entries
that are UTF-8 text. The other PSO resources (259,783 in 1.0.2.1: map files, vehicle metadata ...) are
indexed by their path only, and the summary says how many; `search <game> build --resources` indexes
their XML too. It is not the default: they decode to about 47 GiB, against the 1,074 MB index of the
rest. `search <game> <words>` lists the entries whose path or text holds all the words
(whole words, any case; `"two words"` in quotes is a phrase), each with the line that matched. Han, kana
and hangul are written without spaces, so there each character is a word and a run of them in the query
is a phrase. A hash is found with or without its `0x`. A query that begins with `-` (a word left out)
goes after `--`: `search <game> -- -word other`. Both indexes are kept in `index` beside the name list
(`--names` moves them with it). Neither is rebuilt by itself when an archive or the name list changes:
`refs` and `search` say so and answer from the index they have; an index built by an older vicerpf is
refused until `refs <game> build` or `search <game> build` is run again. `whatis` of a hash that no name has
looks in these full-text indexes: a label's hash answers with the table it is a label of and its text, a
PSIN field's hash with the files that write it (`whatis` takes no game folder: it reads the index of every
game folder built beside the name list, and does not say which one a path is from). Eight or sixteen digits of 0 to 9 can be hex or decimal:
both are looked up and each answer says which reading it is.

`find`'s package index (`index`) is kept beside the name list and used only while no archive (and not the name list) has
changed since it was built. `diff` matches entries by name and calls an entry changed when its trailer
digest or size differs, so it reads no file data; each side's keys come from its own executable.
Names are kept by hash, so the list made for one build names the same entries of the next; when a new
build adds entries the list does not name, `diff` and its changelog end by saying how many, and that
`names build <new folder>` adds the new build's names to the same list. `--mods` names each installed
mod that changes an entry the new build changed or removed, whole files and converted edits alike.

`diff <old> <new> --things` compares what two game folders hold instead of their entries, one line a change
(`+` added, `-` removed, `~` changed) and the counts of each kind after them; with `--json` one object a change,
`{"change", "kind", "key", "id", "name"}` (and `old_name` for a change), then the counts. A key is lower-case hex: 8
digits for a joaat, 16 for a name64 or a native's id. The kinds:

- `vehicle`: each folder of packs.rpf's `packs/base/data/vehicles/vehicle_metadata.rpf` (342 in 1.0.2.1), keyed by
  the name64 of its name.
- `weapon` (362), `clothing` (3,207) and `item` (9,628): the entries of the `idb_*` text tables of data.rpf's
  `data/lang/american_final.rpf`, keyed by the item key the table gives (a weapon's is the joaat of its
  WEAPONSPEC_ name: `WEAPONSPEC_PISTOL_SERVICE_DEFAULT` is 63701876, "Duke 1922"). An `item`'s id is its table
  (`vehicle`, `shop_menu`, `vehiclemod` ...).
- `label`: every text of those tables (323,915), keyed by its label's joaat and identified by its table. A text
  that differs is a change.
- `native`: each native handler of the executable (6,829 in 1.0.2.1), keyed by its id. Handlers are found by their
  shape, as ViceHook binds them: `cmp dword [rcx+10h], 0` (`[rdi+10h]` where the first argument is passed in rdi),
  then a `js` to a block that writes the id with `mov r64, imm64`; an id found at two places is left out. When one
  side's executable gives none, a warning says so and natives are not compared. In 1.0.2.1, 6,826 are at the address ViceHook's table
  gives (the other 3 are unnamed). VICERPF_NATIVES (ViceHook's `data/natives-<build>.json`) names them. A handler's
  address changes with every build, so only added and removed natives count.

Each side reads its own executable and file extensions, and the PS5 build's `packs_concat.rpf` and `data_concat.rpf`
stand for packs.rpf and data.rpf, so the Xbox build against the PS5 one works. Vehicles and the item tables are found
by their names' hashes where vicerpf knows them (the 22 idb tables and the 327 vehicles of 1.0.2.1), so it needs no
name list for them; a table it does not know and the list does not name is compared by its hash as labels only. The Xbox build against itself gives no change in 3 s.
The Xbox build (1.0.2.1) against the PS5 one, in 7 s: the same 342 vehicles, 362 weapons, 3,207 clothing items and
9,628 other items; 47 labels added (the PS5's own: the PS Store, the DualSense's adaptive triggers, the voice
languages), 1 removed and 37 changed; and 6,829 natives against 6,828, the one the PS5 lacks unnamed
(e977b07be268d581). The PS5's handlers take their first argument in rdi.

`refs-native <game> <native>` lists every call of a native in the game's script programs, a line a call: the
program, the code offset and the arguments in order (JSON with `--json`, then the count). The native is named as
VICERPF_NATIVES names it (NAME or NAMESPACE::NAME) or given by its id (`0x` and 16 hex digits, with no table). Its
handler is found in the executable as `diff --things` finds them, and a call is a `native` instruction with that
handler. Each argument is the instruction that pushed it as the listing writes it (a constant, a local or an
argument, a static, a string), a nested native call as `NAME(its arguments)`, or `?` (with its cells when more than
one) for a value the program computed some other way, after which nothing earlier is taken. In 1.0.2.1
`SET_PED_CONFIG_FLAG` has 22,829 calls in 594 programs, in 4.6 s; each is at a `native PED::SET_PED_CONFIG_FLAG 4 0`
line of the listing `convert` writes, every last argument that is one instruction is the line before the call, and
18,308 calls have all their arguments. The PS5 build's scripts are not tried.

## Scripting and AI agents

`--json` works with every command: lists come one JSON object per line (`ls`, `find`, `grep`,
`search`, `refs`, `verify` problems, `names stats`), summaries as one object (`info`, `verify`, `diff`, writes).

```
vicerpf --json ls common.rpf | jq -r 'select(.size > 100000) | .path'
```

`vicerpf mcp <game folder>` is a Model Context Protocol server on stdio, with `list`, `info`, `read`,
`find`, `convert` (PSIN and PSO resources as XML and text tables as JSON returned), `refs` and `hash`
tools, so an AI agent can browse the package; the paths it gives stay below the game folder. It writes
nothing unless started with `--out <folder>`: then `extract` is offered and `convert` takes an `out`
(textures and sounds written), both only below that folder, and the tools that write are marked
destructive. `extract`, `convert` and `patch` leave a file that is there, unless the call has `overwrite`. With `--out` it also offers `check` (a mod folder or zip below it, checked as `mod check` does, its
errors and warnings returned), `pack` (a mod folder packed as `mod pack` does, into `dest`) and `patch` (a copy of
`archive` with `entry` replaced by `file`, or added with `add`, written to `dest`). Their `mod`, `file` and `dest` are
paths below `--out`. Nothing is written in the game folder: `--out` may not be in it, and when `--out` is a folder above
it, a path that leads into the game folder is refused. The same goes for any folder with a game's executable and
common.rpf in it, and for a file that is there and has the name of a game's executable. For Claude Code:

```
claude mcp add vicerpf -- vicerpf mcp D:\Games\GTA6
```

## Writing

```
vicerpf replace common.rpf/data/version.txt version.txt -o mods/common.rpf
vicerpf add     common.rpf data/hello.txt hello.txt -o added/common.rpf
vicerpf repack  common.rpf out/common.rpf -o repacked/common.rpf      # every file under the folder
vicerpf replace data.rpf/data/credits/credits.rpf/scroll_final/writing.zmt writing.zmt -o mods/data.rpf
vicerpf delete  textures.rpf/textures/ui/ui_pausemenu.rpf/pausemenu_map.ztd -o mods/textures.rpf
vicerpf rename  added/common.rpf/data/hello.txt hi.txt -o renamed/common.rpf
```

Each line reads the archive you name first and writes a new one to `-o`. If a file is there already, the command stops, leaves
it as it is and exits 1. `--overwrite` writes over it. `-o` can't be the archive being read, with or without the flag.
For `repack` it can't be a file that is there in the folder it reads either.

`--overwrite` puts a new file in the place of the old one when the new one is whole. If the old file has a second name (a
hard link), that name keeps the old contents.

`delete` takes an entry out. `rename` gives one another name: it keeps its contents, its type and its other
columns. In a mod, a file named `<entry>.delete` (empty) takes the entry out, and `<entry>.rename`, holding the
new name, renames it (`textures.rpf/textures/ui/ui_pausemenu.rpf/pausemenu_map.ztd.delete`). An entry the game
doesn't have is refused.

A new name without a folder keeps the entry's folder: `data/hello.txt` renamed to `hi.txt` is `data/hi.txt`.
With a folder it is the entry's whole path in its archive (`other/hi.txt`), and `/hi.txt` puts it in no folder.
When the entry is named by its hash and vicerpf doesn't know its name, it doesn't know its folder either, so
give the whole path. Two entries of one type cannot take the same name.

An entry the archive doesn't have is added. A resource can be added from a plain file only where its type has no
physical block, as text tables don't: a new `.zldbmt` in a language archive takes the location of one of its tables, with its own
sizes. The game loads a table its language's `textdatabases.zmt` names, so add its name there too (an `<Item>` in
the list, `n` raised). A resource with a physical block (a model, a texture dictionary) is added from a loose resource
file, as `cat --loose` writes it, or a sized one (`VRES`), since those say where its virtual block ends.
A new resource is checked as a replacement is: `mod check` and `mod pack` (with `--loose` too) refuse one that doesn't
read as what its name says, that holds no model, texture or vertex buffer, or that is of another kind than the archive's
own ones of its type. An empty texture dictionary with a good header passes, since the game has some. A damaged file is
an error that names the file, or its entry's hash. A clip (`.zcd`) and an animation dictionary (`.zad`) are read to
their last value. A file under `stream/` has no archive to compare its kind with, so that is not checked. A resource of
a type vicerpf does not read goes in unread.

`add`, `replace`, `repack` and MCP `patch` refuse a resource that does not read too, but not a model file in which they
find no model. They and mods also refuse a resource with a part across two of the game's memory blocks, since the game
crashes on it: a region of PSO data, a sequence of a clip, a texture of a dictionary, or the vertices or meshlets of a
model, at every level of detail. Skeletons, collision data and other parts of a model are not checked.

A model's archive also lists its textures (column 0x97C27D974803FFEC). The game makes the listed ones ready for the far
levels, and a model without the list draws blank from about 10 m. Thanks to GTSuya-Studio for finding that (#18, #19).
vicerpf writes the list for you, from the textures the model names, when you add a model or replace one with a model
that names other textures. `add --textures a,b` gives a list by hand. An added model from a pack of your own
draws in the game (below). One added to an archive of the game has not been seen to draw yet.

Collision (`.zbn`) can be added too. It is stored as a resource, also in an archive whose
`.zbn` files were all taken out. The game loads it by a box in the archive's own table, which vicerpf writes from the
file's outer shape, for an added file and for a replaced one. An archive whose table has no such box takes no `.zbn`:
use one that has some. When the box of a replaced file changes, `mod pack` rebuilds the archive instead of writing
it in place, and `mod live` asks you to restart the game. It goes in with or without its `RSC8` header. An
interior also has a `.zmt` of the same name, and the game finds the interior's collision by a list on that entry. When you add
the two, or replace one, vicerpf writes that list if the entry has none, and rebuilds the archive for it.
It holds the one name: a second, finer `.zbn`
(`hi@` and the name) is not put on it. An archive whose table has no place for the list takes no such pair: use one that
has interiors. Renaming the two leaves the list as it is, with the old name. Added collision has not been tried in the
game yet.

`repack` takes a file named by its hash (`0123456789abcdef.zmap`, as `extract` names an entry without a known
name) for the entry with that hash and that extension. Two entries may share a hash and differ in extension only.
A file with no extension is for the only entry of its hash, or for the one whose type has no extension when others
share the hash. When more than one entry fits, or two files are for
one entry, `repack` stops, names them and writes nothing. A hash with an extension the archive has no entry of is
a new entry.

`repack --only` makes a new archive: the folder's files are its only entries, laid out as the archive you
give is (its columns and storage). Give a standalone archive, such as one `extract` wrote, or the whole chain
is written:

```
vicerpf extract data.rpf -p data/lang/american_final.rpf -o x
vicerpf repack x/data.rpf/data/lang/american_final.rpf extra/ --only -o vicerpf_extra.rpf   # a folder without files is refused
```

When the archive you give is a standalone one, the new archive gets an id of its own (header +0x10), made from its file
name. Two archives the game mounts with one id may clash, so give each a different name. An archive inside another
keeps the id it had.

A new map (`.zmap`) gets its row in the archive's table from the file itself: its boxes, the interior it places, the map it
belongs to, and the type files (`.ztyp`) that describe what is in it. The game reads those before it opens the file. vicerpf
finds a type file by what the map uses, first among the files you add with it, then in the same archive. For one it can't find
there you get a warning and the row goes without it, so put yours in the same archive as the map. A map can place one interior, and it needs an archive whose
table has a place for interiors: use one that has some. A new map that names other maps (field 0x75D16ADF) is refused
there when vicerpf doesn't know the full name of one: add that map too, under its name. With `--like` these three things
(columns 0x5A9C2ED48D5E0959, 0xEA2E64902A50E4B8 and 0xEACDFB5A68C99445) still come from your file, and every other column comes from the entry you name.
The type files of that entry are added after yours, up to the 31 the game reads. A map you replace keeps the row it had, so
its boxes stay as they were.

The type file of a map must not have the tag `DLC_ITYP_REQUEST` (column 0x90456C0FBC4D5746). The game doesn't load a map
that names one with it, and vicerpf warns about that. A new `.ztyp` has no tag, unless you make it with `--like` from an
entry that has one. None of the game's own maps uses a type file with the tag. A house and a bridge added with these rows
were drawn in the game (LARP), and the player stood on them. With the tag on the type file the same map did not load.

`--like <entry>` is for new models: they take the other columns of that entry of the archive, such as a stock prop's.
The list of an interior's collision is not taken along, as it names the other interior's file.
`repack --like` stops when no added file is of that entry's type. `add` has it too, and in a mod folder a text file
`<new entry>.like` holding the stock entry's name does the same. It needs the new entry's own file beside it.

Each writes a new copy of the archive on disk (never the original; the folder of `-o` is made when it
does not exist), rebuilding nested archives on the way out, then reads the changed entries back to check them. The copy is written under a temporary name beside `-o` and
takes its name only when that check passed, so a command that stops leaves the file that was there as it was.
If another program holds the `-o` file open, the command can fail and the old file stays. A command that is killed can leave
the `<name>.<number>-<number>.partial` file, which is safe to delete.
Entries left alone keep their bytes as
stored, encryption included. New contents are stored unencrypted, in the storage form of the entry they
replace (docs/FORMAT.md, "Storage forms"): a resource as 16 zero bytes and chunks cut at its memory
blocks, an ordinary file as 64 KiB chunks, a sound or nested archive as it is. A replaced entry keeps
every column it had except the cipher, the chunk table and the trailer digest. The table of
contents is written in the clear: the executable carries only the decrypting half of its keys. The
archive's signature is kept but no longer matches its contents, so the game loads such an archive only
with its signature check off, which the mod loader does (below). A resource without a physical block may
change size; one with a physical block (pixels, vertices) keeps its length, because the whole file doesn't say
where its virtual block ends. A sized resource file says it, so both blocks may change length (a model written
anew): `VRES`, u32 1, u32 virtual block bytes, u32 physical block bytes, then the two blocks, each a multiple of 16
bytes. `mod pack`, `mod install` and `--loose` take one in place of the whole entry and write both sizes into the
resource's location. `mod pack` and `mod install` also take an `RSC8` file, as `cat --loose` writes it. The `VRES` format is VicePeds' (its importer writes it); thanks to VicePeds for it. Without it, a longer
whole file of a resource with a physical block works only with an edit (`.zmt.xml` and so on) on top of it. Alone it is
refused, and so is one shorter than the physical block.

`vicerpf texture encode --header grc.bin --stored old.bin image.png -o new.bin` makes the stored bytes of one Xbox
texture from a PNG, with no game folder and no archive, for a tool that writes a texture into the running game
(ViceHook's W27). `--header` is the texture object's bytes as they are in memory, at least 0x48 of them. It's read as a
dictionary's texture is: width at +0x38, height at +0x3A, format code at +0x3F, tile mode at +0x40, levels at +0x42,
and the stored size is the u32 at +0x08 times the u16 at +0x0C masked to 0xFFF. `--stored` is the texture's current
stored bytes, exactly that size. The image must be the texture's size, and every level is made from it, block
compression and tiling included, as `replace` writes them into an archive. What the image doesn't change keeps its
bytes, so an unchanged PNG gives back the stored bytes. Without `--stored` the texture starts from zeros. `-o -` writes
the bytes alone to standard output. A failure exits non-zero with one line on standard error. Only a single 2D
texture is written (kind 1, depth 1), and only the Xbox build. Checked on pausemenu_textures.ztd's index_brief
(64x64, format 77, tile mode 5): the unchanged PNG gave the stored 4,096 bytes back.

A texture of a store (`.ttpf`) is read by the game in chunks, each one DirectStorage request: the file offset, the
compressed size, zlib or BCPack, and the size it inflates to. `vicerpf texture chunks <store.ttpf> <key>` lists a
texture's chunks that way, with the levels each holds (`--json` for a tool), and `--offset N` instead of a key names
the texture and chunk a request at that file offset reads. `vicerpf texture encode --store <store.ttpf> --key <key>
image.png -o <folder>` writes each chunk's new bytes as they inflate, `<file offset>.bin`, and `chunks.json` with
the same fields, so a tool can answer the game's read of a chunk from memory. BCPack chunks are decoded on the way
(vicerpf writes stores as zlib, never BCPack, but these bytes are already inflated). Checked against six reads
ViceHook logged of `ttdb_vehicles_loose_1_1.ttpf` under larp: each offset found, with the same compressed and inflated
sizes, and with the texture's own image every chunk equal to the game's chunk inflated
(`ttpf::tests::a_stores_chunks_are_the_reads_the_game_makes`, VICERPF_GAME_DIR).

### A pack of your own

New props can go in a pack of your own, so no big archive of the game has to be built again. Two such packs drew their
prop in the game (LARP, with a test build of the mod loader). It needs mod loader v0.2.6 or newer. Older ones can't add an archive, so the pack isn't
mounted: the last row of the table says what happens then. The two ways below differ in when the pack is mounted and
in how the game is told to load the `.ztyp`.

1. Make the two inner archives with `repack --only --like`: one from a stock archive of props with your `.zdr`, one from
   a stock `_metadata.rpf` with your `.ztyp`. `--only` leaves the stock entries out. Give each file its real name.
2. Write `setup2.xml`, `content.xml` and `changesets/<name>.meta` after those of a stock pack. The change set names the
   two archives as `$(target)/data/<file>.rpf`, type `RPF_FILE`, and `setup2.xml` puts it in `GROUP_DEFAULT`.
3. Build the pack from a folder with those files in it: `repack <stock pack .rpf> <folder> --only -o <name>.rpf`.
4. Copy it to `rpf/pack/<name>/<name>.rpf` in the mods folder. `mod install` can't carry a whole new pack yet.
5. Add three pairs to the mount table (`appdata0.rpf/install.dat`): copy the three of a stock pack, give each a key of
   its own and change the fields FORMAT.md names under "Which archives the game mounts". Then add the keys to one
   install set. Write the names and paths as plain text, not as `hex="1"`: vicerpf then stores a path of 15 characters
   or more the way the game's own files do.

Ship step 5 as a patch, `appdata0.rpf/install.dat.patch.json`, and not as a whole `install.dat.xml`. Two mods that each
give the whole file can't both win, but two patches can each add a pack:

```json
{
  "patches": [
    { "xpath": "/_0xD457AB07/_0xB0A4DA95", "add": "<Item new=\"1\" key=\"0x11111111\"><value type=\"_0x6D94E06E\">...</value></Item>" },
    { "xpath": "/_0xD457AB07/_0xB0A4DA95", "add": "<Item new=\"1\" key=\"0x22222222\"><value type=\"_0x80AA47E6\">...</value></Item>" },
    { "xpath": "/_0xD457AB07/_0xB0A4DA95", "add": "<Item new=\"1\" key=\"0x33333333\"><value type=\"_0x82E51B81\">...</value></Item>" },
    { "xpath": "/_0xD457AB07/_0xC897AF02/Item[@key='0xAEE74B7D']/value/_0xB0A4DA95/Item[text()='0x235F5E24']",
      "replace": "<Item>0x235F5E24</Item><Item>0x11111111</Item><Item>0x22222222</Item><Item>0x33333333</Item>" }
  ]
}
```

- Copy the three `<value>` parts from a stock pack in the XML `convert` writes for `install.dat`, then change the folder,
  the archive and the names.
- The last patch puts your keys right after `0x235F5E24`, a stock pack in the session start set.
- Pick three keys no other pack has, such as the joaat of `<your name>_folder`, `_archive` and `_pack`.
- Leave out `sha256`. With it, the second mod is refused, because the first one already changed the entry.

One pack added this way was in the game (LARP). Three such mods together were only installed and checked, not run.

| | At session start | At game start |
|---|---|---|
| Install set | `0xAEE74B7D`, where `core_restofworld` is | `0xC1FA30C2` |
| Group in the pack's pair | 0 | `GROUP_DEFAULT` |
| The `.ztyp` | made with `--like` from an entry that has the `DLC_ITYP_REQUEST` tag, such as `am_cvar.ztyp` in `am_cvar_metadata.rpf`. No line for it in a change set | a second change set in the group `INIT_LEVEL_WITH_MAP_UNLOADED_PRE`, with one line for the file: `$(target)/data/<name>.ityp`, type `DLC_ITYP_REQUEST` |
| A pack that can't be mounted | the game takes the whole set back, its own packs too, and can stop while it does | the game stops |

Start with the first one, it's how the game's own prop packs do it. A `.ztyp` with neither the tag nor the line doesn't
work for a prop that no map places: the game loads it and lets it go again before you can see the prop. A type file that a
map of yours uses is the other way round. It must not have the tag, and the map loads it. A `PERMANENT_ITYP_FILE` line in a pack of
your own does nothing. Both packs were in the game at the same time, so neither has been tried alone.

### A new ped

`vicerpf ped copy "C:\Games\GTA6" cs_ricardo_diaz my_ped -o my_peds` copies a ped of the game under a name of its own.
The game then has one more ped, `my_ped`, and no ped of its own changes. The new one has the donor's skeleton, so it
moves with the same animations, and the donor's outfits.

1. Pick a donor: a ped of the game with the right build and voice. One without outfits or kits of its own is refused.
2. Run the command. To add a second ped, run it again with the same `-o`. All the peds go in one pack, because the game
   keeps only the last table of outfits it reads.
3. Close the game and run `vicerpf ped install "C:\Games\GTA6" my_peds`. It puts the pack and the pictures in your mods
   folder. `--mods <folder>` names another one.
4. Spawn the ped by its name, with a trainer or a script.

`--install` on `ped copy` does steps 2 and 3 in one go. The install stops, and changes nothing, when the mods folder has
peds that the new folder lacks: the new pack would take their place. Make all your peds in one folder. It also stops when
`pack\q\q.rpf` in the mods folder is not the pack that came with the installed mod. Move that file away if you don't need
its peds. `vicerpf mod install "C:\Games\GTA6" my_peds\package` puts both in too.

Without more options the ped looks like its donor. `--picture my_ped.png` gives it a picture of its own on the donor's
body: a PNG of 1024x1024, opaque. `--body DIR` with `--picture` gives it a body of its own too. DIR has the donor's
piece at its three levels of detail under the donor's file names, for cs_ricardo_diaz:
`cs_ricky_diaz_legacypedcs_mr1_000_fullbody_ws00_full.zdd`, `...+hi.zdd` and `...+lo.zdd`. For both options the donor
has to wear one piece for its whole body, or the command says so and writes nothing.

| In the folder | What it is |
|---|---|
| `own/rpf/pack/q/q.rpf` | the pack: a ped list, the game's table of outfits with yours added, the kits, and the pieces with their lists of assets |
| `package/` | a mod for `mod install`: the pictures, and a patch of `appdata0.rpf/install.dat` that mounts the pack |

- The mod gets the name of the `-o` folder: letters, digits, `-`, `_`, `.` and spaces. You can write the version, the author
  and a description in `package/vicerpf-mod.json`. They stay when you add another ped.
- The names are 1 to 24 of `a` to `z`, `0` to `9` and `_`, and can't be those of a ped the game has.
- It needs mod loader v0.2.6 or newer. With an older one the game stops at start.
- The table of outfits is the whole one of your game's build. After a game update, make the peds again
  in a new folder: the command refuses a folder made from another build. Give the new folder the same name in another
  place, make all the peds in it without `--install`, then run `vicerpf ped install` once. It takes the place of the old one.
- Two mods that each bring a table of outfits don't add up: the game uses one of them. Put the peds in one folder.
- With `--body` the donor's bump and mask pictures make way for flat ones of the game, they are painted for its own body.
- All your peds are one pack. Mods with other packs fit next to it.
- The game has places for 3,500 peds and uses 2,714 of them, so there is room for 786 more. That comes from the game's
  files. The most that were made in one pack so far is 33.
- To take the peds out, run `vicerpf mod uninstall`. The pack goes out with the mod.

## GTA V mods

`vicerpf gta5 ls <mod>` lists what is in a GTA V mod, with no game folder. It takes an `.oiv` package, a `.zip`,
an `.rpf` archive, a folder or a single file, and reads the archives and packages inside them too
(up to 16 archives and 4 packages in one another).
Each line has the file's path and its
kind. A resource (`.ydr`, `.yft`, `.ytd`, `.ybn`, `.ytyp`) shows its version and its virtual and physical bytes once
inflated. An `.oiv` file also shows where its `assembly.xml` puts it. Edits the package makes to the game's own XML or
text files are not listed. `--json` prints one object a line.

It doesn't read encrypted archives. Take the files out with the tool you use for GTA V mods, and give the folder they
are in. An archive inside a mod that can't be read is left out with a warning, and the rest of the mod is read. If the
rest has no model or texture, the command stops with that error.

`vicerpf gta5 convert <mod> --game <game folder> -o <new folder>` takes a mod as you downloaded it and makes everything in it
that can come over: cars, vans, motorbikes, peds, a map or handling. It works like the window's button, but it installs
nothing. You get the folders and put them in the game yourself.

```
vicerpf gta5 convert "C:\Downloads\my car.rar" --game "C:\Games\GTA6" -o converted
vicerpf mod install "C:\Games\GTA6" converted\my_car
```

- It takes a `.zip`, `.rar`, `.7z`, `.oiv`, a `.rpf` that isn't encrypted, or a folder. To read a `.rar` or `.7z` it needs
  the `tar` that Windows 11 has. If that can't read it, unpack it yourself and give the folder. When a car's files are
  loose, give the folder they are in.
- Each car, map and handling gets a folder of its own in the `-o` folder, and all peds go in `gta5_peds`, because the game takes
  one mod with peds. After each one it prints what was left out and the command that puts it in the game.
- A name that the game or your mods folder has already gets a number behind it, like `my_car_2`. `--mods` says which mods
  folder that is.
- `--pick my_car` makes only that one. Give it once for each one you want. A name the mod doesn't have stops it, and the
  error lists the ones it has.
- For one thing alone, `--name` gives it a name, and `--to` says which car or ped of the game it's built on. Handling goes
  on the car of the same name or a car like it, and `--to` picks another one. A car also takes `--shown`, the name players
  see, and `--colour`.
- A map goes on an open lawn at -2426.2, -5771.2, 3.12. `--at x,y,z` puts it in another place, `--turn` turns it and
  `--no-lamps` leaves out the lamps. If you could fall through it, the command says so after it's made.
- If one of them can't be made, its folder goes and the others stay. The command ends with an error then.
- `--json` prints one object a line: what each converter says, then one with `made` and `failed`.

The commands below do one kind each and have more options. The map one also takes files of your own GTA V.

`vicerpf gta5 handling handling.meta --game <game folder> -o <mod folder>` converts every car of a GTA V handling.meta
that GTA VI has too. With `--to banshee` in place of `--game` it puts one car's handling on the GTA VI car you name.
Both write a patch of `data.rpf/data/vehiclehandling.zmt` into the mod folder.

Seen in game under larp (2026-12-22), on the banshee: the game has the file's `fInitialDriveMaxFlatVel`, mass, brake force, traction
bias, low-speed traction loss, steering lock and handbrake force. Seven values it doesn't change were read too, and
they stayed stock: speed cap, turn cap, upshift, gears, first gear, grip and wheel mass. The inertia, drive bias,
brake bias and three suspension values are converted too, but were not read back in the game. The banshee is the only
car that was looked at in the game. A whole file, and a guess, were only checked in the packed file.

Driven under larp (2026-12-29), on the banshee, with one converted file and without it. The file had less brake force, a
smaller steering lock and a higher `fInitialDriveMaxFlatVel` than the game's own values. All three changes went the way the
file says, and the buffalo, which the file does not change, drove the same both times:

| | Game's own values | With the file |
|---|---|---|
| Full stop from about 12 m/s | 3.9 to 4.3 m | 27.4 to 28.4 m |
| Full left turn at 11.5 to 12.7 m/s, median of six | 5.6 degrees per metre | 2.6 degrees per metre |
| Top speed the game estimates | 66.9 m/s | 86.7 m/s |

This is one file on one car. It shows which way the car changes, not that the size is right: the stop got longer and the top
speed went up less than we had calculated, and we do not know why. It also does not show which value made the car turn
wider. Nothing was compared with how the car drives in GTA V, and the grip curve isn't converted, so expect a difference.

```
vicerpf gta5 handling handling.meta --game <game folder> -o mymod
vicerpf mod check <game folder> mymod
vicerpf mod pack <game folder> mymod -o <mods>\loose\mymod --loose
```

A whole file, with `--game`:

- A car goes on the GTA VI car with the same name, in any case: `ADDER -> adder, 13 fields`.
- A car with no such match can go on one with a name that is alike: GTA VI's begins with the whole GTA V name of 7
  letters or more (`BUCCANEE -> buccaneer`), or only the number at the end differs (`COMET -> comet7`). The list calls it
  a guess. Only one GTA VI car may fit, counting the ones that are taken, and the masses must be within a factor of 2.
- GTA VI's file has its names as hashes. vicerpf knows the names of 1.0.2.1's vehicles, so you need no name list. A car
  it has no name for can't be a guess, but a same name still finds it, and `--pair` takes a hash too.
- If several cars could go on one, the one with no number gets it, else the lowest number.
- `--exact` leaves the guesses out.
- `--pair dominator2=dominator7` puts a GTA V car on the GTA VI car you name. Give it once for each pair. It goes before a
  same name and before a guess.
- Both cars have to be the same kind. A bike's values never go on a car, even with `--pair`. The kind comes from the
  file's sub-handling data, or from GTA VI's car of the same name if the file has no mark. If neither knows it, only
  `--pair` can put it on something other than a car, and the line says the file doesn't mark what it is.
- A GTA VI car can lack one of the records that hold the values. The list says which fields it goes without. If it has
  none of them, it takes its values from another car and is left out: police uses stanierg2's.
- A car that takes its values from one you change is changed too, so its name is in that line: `COMET -> stanierg2, 13
  fields, also changes police and 0x5B5B87E2, which use its values`. A car with its own values is not changed.
- The list ends with the cars that were left out and why. A bad number leaves out its own car only. So does a mass that
  is not above 0.
- An item with no name, or one that isn't a `CHandlingData`, is in that list too, so the counts add up to the file's items.
- If a name is in the handling.meta twice, the last one counts and the others are left out. With `--to` it is the first
  one.
- If no car can be converted, you get the list, then an error, and nothing is written.
- `--json` has `matched` (`from`, `to`, `guess`, `kind_unknown`, `also_changes`, `fields`, `left_out_records`) and
  `skipped` (`from`, `why`, `reason`, `candidates`). `why` is one of `no_match`, `several`, `taken`, `kind`, `mass`,
  `no_records`, `no_fields`, `bad_number`, `not_handling`, `no_name` and `twice`. `file` is `null` if nothing was written.
- The game folder is only read. The patch is tried on the game's file in memory before it is written.

One car, with `--to`:

- `--car NAME` picks the car when the file has more than one. Without it the command stops and lists the cars.
- GTA VI cars that take their values from the car you name change too. This way reads no game file, so it can't say which
  ones. `--game` names them.
- The GTA VI car needs its own handling records. If it takes one from another car, `mod pack` says the path finds
  nothing.

Both:

- `--loose` writes one file, `platform/data/vehiclehandling.zmt`. It rebuilds `data.rpf` in a work folder first and
  deletes it after, so keep about 500 MB free.
- The mod loader picks up loose files when the game starts, so restart the game after a change.
- The command stops if the mod folder already has that patch. Use a new folder.
- These fields carry over: `fMass`, `vecInertiaMultiplier`, `fDriveBiasFront`, `fBrakeForce`, `fBrakeBiasFront`,
  `fHandBrakeForce`, `fTractionBiasFront`, `fLowSpeedTractionLossMult`, `fSuspensionUpperLimit`,
  `fSuspensionLowerLimit` and `fSuspensionRaise`.
- `fSteeringLock` goes from degrees to radians, and `fInitialDriveMaxFlatVel` to m/s. The game's AI drivers aim for that
  speed. It does not cap the car.
- Every other field is listed with why it was left out, except `SubHandlingData`, which is skipped. The grip curve is one of them: GTA VI keeps it by tyre.

`vicerpf gta5 model bridge.ydr -o bridge.glb` turns a GTA V model into a `.glb`, with no game folder. The diffuse
textures and normal maps that are inside the `.ydr` come with it as PNGs. `--collision bridge-collision.glb` also writes
the collision that is inside it. It does not write over a file. Only tested offline.

- A prop or a piece of a building. One that moves with bones comes out as it stands, without the bones, and the command
  says so.
- Only the most detailed level is read. Each geometry keeps its shader's diffuse texture and normal map (its green as it is:
  whether GTA V's points down like GTA VI's was not checked), the first set of texture coordinates and its normals. Vertex colours, tangents, the other sets and lights are left out, and listed when
  the model has them.
- Every other texture inside is listed with why it was left out: a specular map, one in a format that isn't converted, or
  one of more pixels than 8192 x 8192. `vicerpf gta5 textures` takes the same `.ydr` and converts the specular maps too.
- A diffuse texture or normal map that is not in the `.ydr` is listed by name. A `.ytd` of the mod or of GTA V has it.
- It counts the geometries whose shader names no diffuse texture. They have no picture in the `.glb`.
- The collision's triangles are split by material, and the command lists how many each material number of GTA V has.
  Boxes, spheres, capsules and cylinders are counted, not converted. `vicerpf gta5 collision` (below) converts them all.
- It reads the `.ydr` of GTA V Legacy (resource version 165). One from GTA V Enhanced stops with an error.

`vicerpf gta5 car car.yft -o car.glb` turns a GTA V car into a `.glb`, with no game folder: the body on its bones, each
wheel at its place, and every level of detail. `--hi car_hi.yft` adds the car's more detailed model as one more level.
It does not write over a file. Only tested offline.

- Each level is a mesh of its own: `body_high_skinned`, `body_med_skinned`, `body_low_skinned`, `body_vlow_skinned` and
  `body_hi_skinned`, and `wheel_lf_high_skinned` and so on for the wheels. A part with no bones has no `_skinned` at the
  end. They all sit on top of each other, so hide the ones you don't need.
- Only the high level of the `_hi.yft` is taken, and its other levels are listed. If it has no high level, nothing of it is
  taken, and a line says so. A wheel or bone of it that the car doesn't have is listed too.
- The bones keep their names, parents and places. Each vertex follows the bones it follows in the `.yft`.
- Most cars only have the left front wheel's model. A right wheel with no model gets a copy of the left one on its own
  axle, turned half around. If that one has no model either, it gets the left rear one, then the left front one. The left
  wheels get those two in the same order.
- It lists the doors in the order of their GTA V numbers, and the extras. What a `.glb` has no place for is in its
  `extras`, under `vicerpf`: a bone's tag, a mesh's level, and a material's shader and all of its texture names.
- Diffuse textures and normal maps inside the `.yft` come with it as PNGs. Every other texture inside is listed with why it
  was left out, up to 1000 of them. If a wheel has another picture with the same name as one of the body's, both are kept.
- Most cars have their textures in a `.ytd`, so those are listed by name.
- The PNGs take up to 1 GB. The textures after that are listed.
- `vicerpf gta5 textures` takes the `.yft` too, and converts the textures of the body and the wheels. A `.ztd` has one
  texture of each name, so a second one with other pixels is listed and left out. If the textures of a wheel are damaged,
  they are listed and left out, and the others are written. The same goes for a wheel's textures over the limits below.
  For the body both stop it with an error.
- Vertex colours, the other sets of texture coordinates, tangents, damaged parts, collision, lights and how the windows
  break are left out, and listed when the car has them. If the file has data in a place that is empty in every car we
  looked at, one line says that it isn't read.
- A car of more than 3,145,728 vertices or 3,495,253 triangles, with all its levels and wheels, stops with an error.
- It reads the `.yft` of GTA V Legacy (resource version 162). One from GTA V Enhanced stops with an error.

`vicerpf gta5 body car.yft --game <game folder> --donor banshee -o <mod folder>/<archive folder>` puts a GTA V car's body
on a stock GTA VI car, the donor. It writes the donor's three files, `_hi`, `_mid` and the far one, and does not write over
a file. `--hi car_hi.yft` adds the car's more detailed model.

- `<archive folder>` is the donor's own archive in `levels.rpf/levels/americas/vehicles`, so that `mod check` and `mod
  pack` find the files. For the banshee it is `levels.rpf/levels/americas/vehicles/vehicles_cars_sport.rpf`. The zion2's is
  `vehicles_cars_convertible.rpf`, the feroci's `vehicles_cars_sedan.rpf`, the
  boxville's `vehicles_vans.rpf` and the double's `vehicles_motorbikes.rpf`. In another
  folder, like `stream`, `mod check` gives errors.
- A body in place of the stock car has not been tried in the game yet. The bodies driven there were on new cars, next
  to the stock ones.
- `mod install` writes a copy of the one archive the car is in (see "Archives in levels.rpf" under Mods). `mod pack` writes the
  whole 76 GB `levels.rpf` again for it. With `--loose` it writes only the three files, but the car
  may be black that way. A converted prop was.
- The donor is `banshee`, `zion2`, `feroci` or `boxville`. Without `--donor` a car with rear doors goes on the feroci, the
  only one of these with rear doors that open. Any other car goes on the banshee or the zion2, whichever has the closer
  wheelbase. On those two and the boxville the rear doors of a four-door car stay shut. The command names the doors that
  stay shut, on any donor. The feroci's opened on the one car we tested in the game. No car on the
  zion2 has been tried yet.
- The boxville is for vans, and you have to ask for it with `--donor boxville`. One van made this way has been driven in
  the game with a test loader. When a car's wheelbase is closer to the boxville's, the command says so.
- `--donor stanier` still works, but it isn't right yet. On a test car in the game the windows couldn't be
  seen. The wheels move more in a crash than the stock car's. How its trim and rims look has not been checked yet.
- The tail lamps of a converted car stay dark or glow weakly at night. On a two-door car in the game the tail and brake
  lamps stayed dark, only the red light on the road came on when it braked. We don't know yet why. Turn signals can be
  weak or dark too. Reverse lights haven't been tested.
- A motorbike goes on the `double`. It has to have two wheels, on the bones `wheel_lf` and `wheel_lr`. The handlebars and
  fork follow the donor's steering, and the swingarm follows the donor's. The parts the shop sells for the double are in
  other files, and this command does not change them. The collision and the rider's place stay the double's too, and the
  handlebars and swingarm can sit a few cm off. All of the bike's extras show at once, and its badges and decals are
  missing. Two bikes made this way have been driven in the game. An earlier build of one stood on its nose
  the first time it was spawned, and that is not fixed yet.
- From far away only the tail lamp of a bike is a lamp, as on the stock `double`. Its other lamps look like glass there.
  The lamps can have 1,000 vertices there. What the tail lamp doesn't use of them goes to the glass.
- `--name` gives the files a new name, for a car added next to the donor. That car needs metadata of its own, and this
  command does not write it.
- The car is sized by its wheelbase. The donor's wheels then go where the car has its own, with the radius and width of the
  car's own. The size comes from the wheels' collision in the `.yft`. A wheel without one gets the size of the other wheel
  on its axle, or keeps the donor's. This is the size of the tyre. The size of the rim comes from the donor's metadata
  and wheel parts, and a wheel part can set the tyre's size too.
- The wheels move in the donor's crash cage too. Without that they jump to the donor's places at the first hit. When the
  cage ends before a wheel's new place, it says how far the wheel can jump at most.
- Each vertex of the body gets its own place in the donor's crash cage, in the cells of the part it is on. Where a part
  is more than 5 cm outside those cells, it goes with its bone there and can't bend. So does a part that can't bend on the
  donor, or that the donor doesn't have. In the game two four-door cars stayed whole after a hard hit. One made without
  this had torn doors, a torn bonnet and a torn boot.
- This works on all five car donors. The bones of the suspension that belongs to one wheel move with it, and so
  does their collision. The donor's visible suspension is folded away with its body. An axle that two wheels share, like both
  of the boxville's and the stanier's at the back, stays where the donor has it. The banshee's, the
  feroci's and the stanier's moved wheels have been driven in the game. The zion2's and the boxville's have not been tried
  yet.
- A bike's wheels are not moved. When a car's can't be moved they stay where the donor has them too. It says why, and
  how far off each one is.
- The doors, the bonnet and the boot open around the car's own hinges. Each hinge is a bone. It moves with the collision
  that is on it, and what hangs on it, such as a mirror, stays in place and turns around the new hinge. Nothing you see
  moves until it opens. The donor says which way each one opens, so when the car has a hinge at the other end, the donor's
  stays. The banshee's bonnet is one: its hinge is at the front. It says why for each one that stays, and how far off it
  is. What turns on a bike stays the donor's. In the game the doors, the bonnet and the boot of two four-door cars opened
  and looked right.
- The game has the light of a lamp at the lamp's bone, so these bones go to the middle of the car's own lamps. When a lamp
  has two pieces that don't touch, the bone goes on the larger one. A lamp of the donor that the car has none for goes on
  the closest lamp on its side: a brake or reverse light on a tail lamp, a front turn signal on a head lamp. One in the
  middle stays where the donor has it, and it names those. In the game the lights were at the lamps on two four-door
  cars, but beside or below them on two two-door cars.
- The donor's near files list how large each lamp is, and the car's own lamps have other sizes. So each lamp gets its own
  size there, and so does what the lamps have on the body or the boot. One the car has no lamp for keeps the donor's. It
  names lamps that aren't in the list, which can stay dark. When the list can't be changed, it says why. In the game the
  head lamps of two cars and a van lit up with it. The tail and brake lamps of one car stayed dark with and without it.
- The paint, trim, glass and lamps go into geometries of the donor that have the same job. The donor's other geometries
  don't draw. Each keeps one flat triangle. One that can't be written that way keeps all its vertices, folded flat. The
  line `only folded flat` says how many did. Three cars and a van made this way looked whole in
  the game. The donor's materials and the look of its wheels stay. So do its bones and collision, except those that move with the wheels, the hinges, the lamps and
  the number plates.
- The number plates are the game's own. The game hangs them on two of the donor's bones, `plate_r` and `plate_f`, so these
  go where the car has its own plates. The small box each plate has in the collision goes with it, and so do the lamps of
  the rear one. At an end where the car has no plate, it goes straight in or out until it is on the body. On a bike that
  place can be inside the rear wheel, and then the plate goes under the tail and its lamp. A plate keeps the size and the
  lean it has on the donor. It hangs on the same part as on the donor, so a rear plate on a car's boot stays behind when
  the boot opens. A bike has a rear one only. When the plates can't be moved, it says why. All six we tried in the
  game had one at the back: four cars, a van and a bike.
- A new car has one layout, the donor's first one. When that has no number plate and another layout of the donor does, the
  new car gets that one's plate and frame. 25 of the game's cars need this, the feroci and the boxville among them. It
  goes for `vicerpf car copy` too. In the game it worked for cars from `gta5 addon` on the feroci and the boxville. With
  `car copy` it has not been tried yet.
- All paint counts as one plain panel, so the car has one colour. It was even on the three cars driven in the game. The
  donor's zones for stripes and other markings don't fit another body. A second colour the car had in GTA V is lost.
- Parts with a trim material that GTA V draws in the main colour of the body go to the paint. On the premier
  these are the edges of the doors and the frame around them. When the paint of a level then has more triangles than
  fit, they stay with the trim. In the game two four-door cars had these edges in the colour of the body.
- The trim, the glass and the lamps each take one spot of the donor's textures, so they have no pictures of their own.
  For glass and lamps it is the spot that covers the most of the donor's. Badges, decals and dials are left out.
  In the second texture set, each lamp takes the spot of the donor's lamp on the same bone. Before this the tail lamps of
  some cars were dim in the game. The new spot has not been tried there yet.
  The solid middle some rear lamps have goes with the trim, so it has the trim's colour and doesn't light up.
- Each piece of trim that hangs together gets one panel number of the donor's trim, and never one the donor's paint
  uses more. With mixed numbers, seats and plate holders got patches in the colour of the body. The far file only
  leaves out number 0. On a bike, 20 numbers of the `double` are left out in every file. The engine had two of them, and
  it came up in the colour of the body. In the game the patches were gone on a four-door car and a bike, and the bike's
  engine was dark. A hose and a small cap on the bike came out nearly white. They are black in the mod.
- Some cars draw their windows with a trim material in the lower levels. Those panes go to the glass too.
- Parts under a wheel's bone, like a brake caliper, are left out too. It counts them as wheels.
- GTA V picks which extra parts (`extra_1` and so on) a car has. Here all of them are always there, and it names them.
  Only number plates and plate holders among them that don't get the game's plate are left out, and it names those too.
  This has not been tried in the game yet.
- A level whose paint is missing or can't be written, for example with more than 65,000 triangles or vertices, is left
  out, and the next one is used. It says which. When the paint of no level fits, the most detailed one is made with fewer
  triangles.
- Trim, glass and lamps that don't fit are made with fewer triangles too. It says from how many to how many. That part
  gets a little rougher. What still doesn't fit is left out, and it says how much.
- On a car, the paint, trim, glass and lamps of one level get at most 206,000 triangles together. What is over that comes
  off the trim first and then the paint, and neither loses more than half this way. This is not what
  keeps the doors whole in a crash, the places in the crash cage do that.
- A car with only one level uses it in every file where it fits.
- The far file gets at most about 14,000 vertices: 12,000 for the paint, the trim and the wheels, and 1,000 each for the
  glass and the lamps. The 160 largest far files of stock cars have up to 14,828. What is over that is made with fewer
  triangles, so small parts look rough from far away. The command says how many are left. A part that fits is not
  changed, and neither are models you give `gta5 addon` with `--body`. Two cars looked right in the game from 80 m, but they are small in those pictures.
- `--json` gives the same: the fit, every geometry written, what is left out, what will look wrong and what is only
  folded flat.

`vicerpf gta5 prop bridge.ydr --game <game folder> --into levels.rpf/<path>/<prop>.zdr -o <mod folder>` puts the shape
of a static GTA V model in the place of a GTA VI prop. Every copy of that prop on the map gets the new shape. Tried in
game under larp (2026-12-23) with an earlier build, packed without `--loose`: a footbridge and a garage door were drawn
in the right shape, with the textures of the props they replaced. Some GTA V models have normals that point against
their triangles, and came out black from the front. The command turns such normals. Packed with `--loose` (2026-12-22,
also an earlier build) the shape was right but all black. The likely reason is that the game takes a model's texture
list from its row in the archive, and a loose model has no row.

- The prop keeps its own textures, collision and draw distance. So the new shape shows the prop's texture, and you walk
  into the old shape. Pick a prop of about the same size: its file with the box, the radius and the draw distance stays
  as it is, so a big shape on a small prop can disappear while part of it is still in view. A phone box, for example,
  has a draw distance of 60 m, which is short for a footbridge.
- Pick a prop that stands still. A prop that moves by itself, like a fan, moves the new shape too.
- Where the normals of a part point against its triangles on more than three quarters of its area, it turns the ones that
  do and prints how many.
- The parts of the `.ydr` become one mesh. The prop needs to have one part too: one with more stops with an error. So
  does a prop without a first set of texture coordinates.
- All of the prop's levels get the same full shape.
- The new shape is solid or see-through as the prop's own material is. So a pane of glass needs a glass prop of about its
  size. This command keeps the glass prop's own texture, and on a glass prop it is only tested offline. What we tried in
  game is the material of
  `levels.rpf/levels/americas/props/vfx/vfx_damage_models.rpf/vfx_dm_debris_glass_01.zdr` (broken glass, under 1 m) in
  new props in a pack, with the colour textures of GTA V mods and their alpha. A door's and a window's panes were
  see-through from both sides under larp (2026-12-23), a bit pale.
- The most it takes is 65,536 vertices and 65,535 triangles, within 127 m of the model's origin on each axis.
- The first set of texture coordinates goes into the prop's first set. The other sets and the vertex colours are the
  prop's, from its closest vertex. Where the prop has a tangent stream, its second set gets the coordinates too.
- Triangles without an area are left out. The command lists them, and also the diffuse textures, normal maps, collision,
  lights, vertex colours and other texture coordinates it left out. It does not list other textures (such as specular
  maps), bones or the lower levels of the `.ydr`. Those are left out too.
- Install it with `vicerpf mod install`. For a prop in `levels.rpf` that writes a copy of the one archive the prop is in
  (see "Archives in levels.rpf" under Mods). `vicerpf mod pack <game folder> mymod -o <folder>` writes the whole 76 GB archive
  again. With `--loose` it writes only `stream/<prop>.zdr`, which the mod loader reads, but expect the prop to be
  black that way.

`vicerpf gta5 addon-ped <ped mod> --game <game folder> -o my_peds` turns a GTA V add-on ped into one more ped of
GTA VI. It gets its own name, body and picture, and it walks with the game's own animations. No ped of the game changes.
Seen in game under larp (2026-12-23): two ped mods stood and walked under their own names. After that, 28 peds of one
mod with many peds were spawned by name in one game, and all 28 were drawn whole. Dark clothes had light patches on some,
and some had white patches where a badge or a name tag lies on the clothes. Both were fixed. On the same day 30 peds from
three mods were spawned in one game and drawn whole. The patches were gone on the others, but one dark vest still has
light spots over its front. We don't know why yet. That run had the full body at every distance. The lighter bodies
further away have not been in the game yet.

```
vicerpf gta5 addon-ped "C:\Downloads\my ped.zip" --game "C:\Games\GTA6" -o my_peds
```

1. Run the command on the mod as you downloaded it: a `.zip`, an `.oiv`, a `dlc.rpf`, or a folder with any of them in it.
   It also takes the ped's `.ydd` with the `.ytd` and `.yft` of the same name next to it. Unpack a `.rar` or a `.7z` first.
   The ped keeps its name from the mod, or give another one with `--name`.
2. For a second ped, run it again with the same `-o`. If a mod has more than one ped, the command lists them.
   `--pick <name>` takes one, and `--all` takes every ped of the mod, up to 1,000. The ones it can't make are listed with the reason,
   and the exit code is 1 then. The others are in the folder. A ped that was in the folder before is left as it is.
   To make those again, give a new folder with `-o`.
3. Close the game and run `vicerpf ped install "C:\Games\GTA6" my_peds`, as for `ped copy` above. `--install` on
   `addon-ped` does it in one go.
4. Spawn the ped by its name, with a trainer or a script.

- `--to` names the game's ped it is built on. It gives the skeleton, the walk and the voice, so pick a woman for a woman.
  If you don't say, a ped with a woman's name in the mod (`a_f_`, `g_f_`, `s_f_`, `u_f_` or `mp_f_`) is built on
  `a_f_y_aa_genpop_casual_mixed_mid_00`, and any other on `cs_ricardo_diaz`. The command prints which one. The body itself always goes in the clothes of `cs_ricardo_diaz`, because no
  other ped of the game wears a single piece. Seen in game under larp (2026-12-23) on one
  other ped too, a woman of the game.
- Many peds have a choice of hair and clothes. The ped wears the lowest number of each, or the ones you name:
  `--wear uppr_003_u --wear hair_002_u`. A ped's `.ymt` says which of its clothes go together. If the lowest number does not
  go with the shirt or the trousers, the ped wears the next one that does, or nothing there if the mod has an empty one
  for that. If there is no such piece, it is tried again with the next shirt, then with the first shirt and the next
  trousers. It changes one of the two at a time, not both. If nothing goes together that way, the ped wears the lowest numbers, and the command says so. A piece without its texture gives way to one that
  has it, also when only the first one goes with the rest. Seen in game under larp (2026-12-25) on two peds. The list of what was left out has the names. Run it again with another
  `--name` for a second look of the same ped.
- The command lists what will look wrong and what it left out. The limits are those of `gta5 ped`, below, and the
  folder it writes and its limits are those of `ped copy`, in "A new ped" above.
- A ped is one `.ydd` with its textures in one `.ytd`, or a folder with a `.ydd` for each piece of clothing and a `.ytd`
  for each texture. The second kind was tested with files made for it, not with a real mod yet.
- The bones come from the ped's `.yft`. Without one the command uses those in the `.ydd`, which can be in another order,
  and says so: the ped can look wrong then. `--yft` names the file.
- Files ending in `_p` have the ped's hats and glasses, which are left out. The command names the ones it finds in
  the mod. A mod with only those changes a ped of GTA V, and there is no body in it to take. A mod with only hair for a
  ped is the same.
- A model can name a texture the mod has under another ending, `hair_diff_000_a_uni` for `hair_diff_000_a_whi`. It takes
  the first one it finds for that piece and number. If a piece of clothing or hair has no texture in the mod, it takes
  the next one of its kind that has one, unless you asked for it with `--wear`.
- Close by you see the whole body. Further away the ped has fewer triangles: 20,000 at most, then 8,000, then 4,000. The
  game's own peds of many parts get lighter that way too. A body with fewer than that stays as it is. This is only tested
  offline.
- It reads the files of GTA V Legacy. If the mod has a version for Enhanced and one for Legacy, it takes the Legacy one.

`vicerpf gta5 addon-map <mod folder> --game <game folder> --name my_place --at x,y,z -o <folder>` turns a GTA V map mod
into one more place in GTA VI. Its models get names of their own, so no model of the game changes. A garage the
command made was tried in the game: the player stood on its floor, and it came and went by distance (2026-12-23). A house
and a bridge made in the same steps by hand did the same.

```
vicerpf gta5 addon-map "C:\Mods\my place" --game "C:\Games\GTA6" --name my_place --at=-2436,-5771,3.2 -o my_place
```

1. Take the mod's `.ymap`, `.ytyp`, `.ydr`, `.yft`, `.ytd` and `.ybn` files out of its `.rpf` into one folder. Folders
   inside it are read too.
2. Pick a spot with room for it, and run the command. `--at` is where it goes, and `--turn` turns it, in degrees. The
   point of the GTA V map that lands there is the middle of the map at its lowest height, or the one you give with
   `--from`.
3. Close the game and run `vicerpf mod install "C:\Games\GTA6" my_place\package`. It puts in the pack from `my_place\own`
   too. If another converted map is in, it stops and names it.

- It needs mod loader v0.2.6 or newer. With an older one the game stops at start.
- The command prints the box the map fills in GTA VI, and all that it left out.
- Every part of a model with a picture of its own becomes one prop. Glass, decals, leaves, railings and other parts
  that are see-through or have holes are left out, because a prop's picture is solid. A solid part whose
  picture isn't in the mod is plain grey, and the command names those pictures.
- GTA V blends up to four pictures on its ground. A prop has one, so each triangle gets the one it has most of, and you
  see hard edges between them. `gta5 model` does the same.
- Models that are GTA V's own are left out. Many maps are built from those, so a mod can lose most of itself. Models in a
  `.ydd` are not converted yet. The command names those files and says how often the maps place each, up to 40 of them.
  `--json` has them all under `not_converted`. A model that only a `.ytyp` has is there as its number, `0x` and 8 digits.
- To have those too, export them from your own GTA V with a tool such as OpenIV, and give the folder with `--gta5`. It
  reads plain `.ydr`, `.yft`, `.ytyp`, `.ytd` and `.ybn` files and GTA V's gtxd files, in folders inside it too, and never GTA
  V's own archives. The `.ytyp` files say which pictures and collision a model has, and the gtxd files say where the rest
  of its pictures are, so take those along. A gtxd file is named `gtxd.meta` or `gtxd.ymt`, also with something in front
  or `.xml` behind. When the command can't read one it says so, and then export it as XML. That is not checked on a real
  export yet. The folder can hold more than the mod needs, because only what the maps use is taken. Keep it outside the
  mod's folder: with one inside the other, or one folder for both, the command stops.
- A `.yft` is a prop that can break, such as a barrier or a parasol. It is placed with its cloth and the collision inside
  it, but it stands still and doesn't break. When the mod has a `.ydr` and a `.yft` of the same name, the `.ydr` is used.
  A part that has a model of its own, as a car's wheels do, is left out and counted. Tested offline only, not tried in
  the game yet.
- What the mod has itself always comes first. What you leave out with `--skip` counts as not there, so when the maps
  still use it, GTA V's own file of that name comes in its place.
- When the folder has two files of one name that differ, and the maps need that one, the command stops and names both. It
  also stops when two `.ytyp` files differ on a model that the maps use, and gives the joaat of the model's name. Keep
  the one from the newest update. Pictures that a gtxd file leads to are the exception: when two of those differ, the
  command uses neither and tells you.
- A picture of GTA V only goes on a model whose `.ytyp` or gtxd files lead to it, or that has the name of its `.ytd`.
  Without those files more parts are grey.
- What is still missing is listed by the joaat of its name, and `--json` has the whole list, and the files it used. If
  the maps place nothing else, it stops with an error that names them all. CodeWalker shows the names when you open the
  `.ymap`.
- A map made with `--gta5` has GTA V's own models and pictures in it. That is for your own game, so don't share it.
  `--gta5` is only tested offline.
- A mod that changes a building of GTA V often has the model but not the map, because GTA V's own map places it. The
  command names the models that no map of the mod places. Export the `.ymap` that has them into the mod's folder.
- An interior comes as its models and its collision, not as rooms. GTA VI's own light does not reach into it, so it is
  dark without lamps, also by day. The command hangs one of the game's ceiling lamps at each light of the mod that has
  a ceiling at most 1 m above it in the same model. Then it looks for rooms: a floor you can walk on, a ceiling 2 to 8
  m above it, and walls or glass around most of it. What the mod's own lights leave dark there gets more lamps under
  the ceiling. Each room without a lamp gets one before any gets a second. It hangs up to 128 in all, the mod's own
  lights first. They are all the same white lamp, and each lights about 5 m around it. The housing of a street or wall
  lamp counts as a ceiling too, so such a lamp outdoors can get one. The lamps for dark rooms were tried in the game
  in two houses. The rooms were lit at night, also after going 500 m away and coming back. Ceilings and far corners
  can stay close to black. `--no-lamps` hangs none. `--lamp x,y,z` hangs one where you say, in place of those, and you
  can give it more than once. The point is one of GTA VI, at the ceiling. In the game, the lamps lit the rooms of a
  house at night, both the ones hung with `--lamp` and the ones at the spots the command finds. In our last run, all 7
  rooms were lit on the first visit, and again after the player had gone 480 m away and come back. That was one house.
- Many mods bring changed copies of GTA V's own maps, with the ground of a whole block. Only the part of a mod's
  ground within about 1 m of its models goes in, and yards up to 2,500 square metres that have this ground on most
  sides. GTA VI's own ground is past that. The command says how many square metres that is. An interior's collision
  stays whole. `--whole-ground` keeps all of the ground. The command names collision that reaches far past the models.
  Leave a folder or file out with `--skip`, as in `--skip vanilla`. The cut was tried in the game with two houses.
- Ground that the mod shows nothing for gets a plain grey surface. No option turns it off. It is made from the mod's
  own collision, with a picture that comes with vicerpf. It ends where the mod's ground ends. Its edge is jagged and
  goes 0.5 m down, so you can see under it where the map stands higher. Bridges, small hilltops and the ground over a
  cellar or tunnel may not get one. A roof with ground under less than half of it, such as a carport at the edge of
  the ground, can still get it. What doesn't get it is still solid, so you can bump into it or stand on it without
  seeing it. We haven't tried that in the game. A glass floor with nothing under it gets it 3 cm below the glass.
  Under 20 square metres, or under a twentieth of the ground, it is added without a line, and `--json` has the number.
  It was tried in the game with one map. Glass floors, steep banks and how far away you see it were not tried.
- The command checks that the floors of the models have collision under them, at most 1 m down. A line that starts
  with `WARNING:` says where you could fall through: a model where more than 20 square metres of floor, and over half
  of all its floor, has nothing under it, or a `.ybn` that can't be read or is near no model. It also says so when the
  floors were not checked. Other collision that is left out gets a line without `WARNING:`. The check doesn't look at
  the floors of models that are left out. The window doesn't add a map with a `WARNING:` line, or one with collision
  more than 50 m past its models.
- The last lines have a spot to go to, in whole metres: open floor of the map near its largest room, with nothing of
  the map above it. Without such floor it is on the mod's ground, which can be plain grey. When only a roof is open,
  it is on the roof. There is no line when the command finds no such spot. On a map too large to look for its
  rooms, only the four parts of 100 m by 100 m that show the most are looked at. With `--json` it is `go`, three numbers or
  null, and `lamps_in_rooms` says how many of the `lamps` are not at a light of the mod. The spot was tried in the
  game with two houses, not on a map that large. Both times the player stood outside, by the house.
- With `--json`, `refuse` lists each reason the window would not add the map. Every one has a `why` and the `text`:
  `unreadable` and `not_near` have the `file` that is left out, `too_far` has the `file` and how many metres it is
  `past` the models, `bare_floor` has the `models`, each with its `name`, `all` its square metres of floor and how
  many are `bare`, and `not_checked` says the floors were not looked at. `bare` has nothing at most 1 m down,
  `bare_30cm` nothing at most 30 cm down. The list is empty when all is well.
- A part that reaches 127 m or more from its model's zero point goes in as more than one prop.
- A map can have up to 4,096 collision files and 512 MB of collision, with a copy for each place an interior stands. With
  more, the command stops and writes nothing.
- Trees and grass of the game stay where they are, also inside a house. Pick a clear spot.
- One map can be in the game at a time. All other lights, doors that open, sounds and water are left out.

`vicerpf gta5 ped ped.ydd --donor part.zdd --skeleton body.zft -o <mod folder>/stream/part.zdd` puts a GTA V ped's body in
a part of a stock GTA VI ped, the donor. It moves the body onto the donor's bones, so it walks with the game's own
animations. Seen in game under larp (2026-12-22): one ped mod in the place of a stock ped that is a single part. It stood
and walked with no stretched limbs.

- Write the donor's part and the skeleton to files with `vicerpf cat --loose` first. A file from `vicerpf extract` doesn't
  say how long its blocks are, so a part from there stops with an error.
- A part has up to three files, `<name>.zdd`, `<name>+hi.zdd` and `<name>+lo.zdd`. Run the command once for each. All
  three get the same mesh here. `addon-ped` gives the ones for further away fewer triangles.
- `--empty other.zdd` writes another part of the donor with nothing in it, next to `-o` under its own name. Use it for a
  donor that wears more than one part. This is only tested offline.
- The bones come from the `.yft` next to the `.ydd`, or the one given with `--yft`. They are matched by name. A `.ydd`
  with bones of its own only uses those when there is no `.yft`. It says how many of them were used and how tall the ped is.
- It takes the lowest number of each part, for example `uppr_000_u`, and lists the others as left out. With a `.ymt` of the
  same name next to the `.ydd` it picks clothes that go together, as `addon-ped` does. There is no `--wear` here. A part of one or
  two triangles is a placeholder in GTA V, for a ped that wears nothing there, so all of that kind is left out.
- The body gets one picture, because the donor's part has one. It lists the textures the body needs, and says so when
  there is more than one, because the others will look wrong without `--picture`.
- `--picture face.png` puts up to 16 of the ped's textures next to each other in one PNG of 1024 x 1024, and moves the
  body onto it. Put the PNG in your mod in the place of the donor's colour picture. The textures come from the `.ytd` of
  the same name next to the `.ydd`, or the one given with `--ytd`. Seen in game under larp (2026-12-23) on two peds.
- A texture that isn't in the `.ytd` is taken from inside the `.ydd` by its name, also when it is inside another model of the
  ped than the one that uses it. If models have different textures of one name, all of them get the first one that can be read,
  and the command says so. All of these together can take up to 1 GB. A texture that is in neither, or can't be read, is grey
  in the picture, and the command says which.
- The picture is solid. What lies on the rest, like a badge, a tattoo or the logo on a cap (`ped_decal`, `ped_alpha`), gets the colour of the clothes or skin under it where it is see-through, one colour for each
  picture. On a cap with a pattern you can see that colour around the logo. Hair (`ped_hair_spiked`,
  `ped_hair_cutout_alpha`, and a few other pieces with these shaders) is cut along the edge of its strands. It gets more triangles that way, up to 12,000 for each
  geometry or twice what it had, and single strands come out as locks. One that has more than 65,535 before that stays solid. Not seen in game yet. Other see-through places come
  out in the colour their texture has there.
- Run it with the same `--picture` choice for all three files of a part, each with a PNG of its own name. The three PNGs
  are the same, so you need one of them.
- With `gta5 ped` the donor's pictures for bumps and shine stay, so folds and shine are the donor's and not the mod's.
  `addon-ped` puts the mod's own bump pictures (the textures of `BumpSampler`) in one, in the same places as the colours.
  Not seen in game yet. Where such a picture holds no direction, like black in a place nothing uses, it is smooth. One
  that was saved as colours, with 188 for flat and not 128, is put right. So is one with part of the direction in its
  alpha, where the red is all 255 or all 0. If the `.ytd` doesn't have the picture the
  piece is smooth, and the command says which one is missing. A piece whose shader has no bumps in GTA V stays smooth.
  Pieces that share a picture of colours get the bumps of the first one that has some. A badge or a logo
  without one is smooth too, also where the cloth under it has folds.
- `addon-ped` takes the shine from the mod's pictures for it (the textures of `SpecSampler`), in the same places as the
  colours too. Seen in game under larp (2026-12-25) on four peds, three of them with bare skin. Where such a picture is
  bright in red the ped is less rough. Skin, which has a blue far over its green there, is kept about as dull as on the
  game's own peds. It can still look wet when the mod's picture is grey there. The green, which is how sharp a
  highlight is, and the numbers of the shader aren't used, and nothing is metal. If the `.ytd` doesn't have the picture the
  piece is dull, and the command says which one is missing. With no such picture at all the ped is dull all over.
- A shirt can still poke through the jacket over it when the mod has no `.ymt` for the ped, or the `.ymt` does not say that
  they don't go together. With `addon-ped`, `--wear` picks other clothes.
- A part gets the texture its model names. If that is for another skin than the head's, and the mod has one for the
  head's skin, the part gets that one: hands `hand_diff_000_c_bla` for a head `head_diff_000_a_bla`. Seen in game under larp (2026-12-25) on one ped.
- The logo on a cap had a black or white panel around it in the game, or did not show. It is on the colour of the cap now.
  Seen in game under larp (2026-12-25) on two peds.
- Clothes that are almost pure black can show faint light spots in the game. One vest of 30 peds did, its texture is about
  8 of 255. Only about 1 in 200 of the game's own ped pictures is that dark. A lighter texture in the mod may help, not
  tried yet.
- Cloth, props, expressions and the ped's own voice and behaviour are left out.
- A part of the game holds 65,535 triangles, 65,536 vertices and 2,047 meshlets. Most bodies with more are made
  with fewer triangles, 65,000 or less, and the command says from how many to how many. The flat places lose theirs
  first. A body of more than 1,000,000 triangles stops with an error, and so does one that can't be made smaller, like
  one where each triangle has its own normals. The game hasn't been run with one that was made smaller yet.
- It reads the files of GTA V Legacy: a `.ydd` of resource version 165 and a `.yft` of 162.
- It does not write over a file. `--json` gives the same as the text.

`vicerpf gta5 collision garage.ybn -o <name>.zbn` turns GTA V collision into a GTA VI collision file, with no game
folder. It also takes a `.ydr` with collision inside. The file it writes is a sized resource file (above). It does not
write over a file. Seen in game under larp (2026-12-22): the player stood in a house and on a footbridge with collision
from a `.ybn`. The other ways in are only tested offline.

- Triangles, boxes, spheres, capsules, cylinders and discs carry over in place, with each part's own position and
  rotation. A disc becomes a flat cylinder.
- The rooms of an interior carry over.
- Each GTA V material number gets the GTA VI material we picked for it, and the command lists them. A number it doesn't
  know gets `DEFAULT` and is marked.
- What a part is (ground, stairs, a river) goes by its GTA V flags, and what it meets goes by what it is. Flags with no
  match are listed with what was written. So is a part that meets something else than its kind does in GTA V. One that
  meets everything is not listed.
- A GTA V material can say more than its number and room, for example that you can shoot through it. That is not carried
  over yet. The command counts the shapes it was on.
- A triangle with no area is left out and counted. So is a sloping box or cylinder that is too thin for its own
  length, for example 1 cm over 4 km. One that lies along an axis keeps its sides.
- `--from x,y,z --at x,y,z` moves the whole file: the first point lands on the second. `--turn` turns it about that
  point, in degrees, anticlockwise seen from above. Give a `.ybn` of the map the spot `gta5 place` prints, so both land
  in one place. The collision inside a `.ydr` or a `.yft` is around the model's own zero point, so there `--from` has to be 0,0,0,
  and with `--into` it takes no spot at all.
- `--into prop.zdr -o new.zdr` puts the collision inside a GTA VI model instead, which is where a placed prop has it.
  Get the `.zdr` with `vicerpf cat --loose`, or give a sized resource file. The same kind of file comes out. The model
  itself doesn't change, and collision it already had isn't used anymore. The prop's `.ztyp` also has to say it has
  collision: the one `gta5 place` writes does.
- A mesh of more than 16,000 shapes is split.
- It reads its own file back before it writes it, and stops if a corner moved by more than half a step. A step is the
  size of the mesh over 65,534: 1.5 mm for one of 100 m.
- It reads files of GTA V Legacy: a `.ybn` of resource version 43, a `.ydr` of 165. A `.ybn` can hold up to 64 MB once
  inflated. Converting takes about 6 to 18 times that size in memory.

`vicerpf gta5 map place.ymap place.ytyp` shows what a GTA V map mod places, with no game folder. It only reads.
`vicerpf gta5 place` (below) writes GTA VI placement files.

- For a `.ymap` it lists each model placed and how many times. Things a map file can hold besides models (parked cars,
  grass, occluders, lights) are counted by kind. Counting grass and lights is not tested yet.
- For a `.ytyp` it lists each model with its kind of file, its texture dictionary and the distance you see it from. An
  interior also shows how many things, rooms, portals and entity sets it has.
- `--json` prints one object per file, with everything it read: positions, rotations, scales, flags, LOD parents, boxes, rooms with their boxes
  and portals with their corners.
- GTA V stores names as numbers. The command knows a name when a file next to the one you give it has that name, and
  shows the number when not.
- A rotation is shown as the file stores it. For a model in a `.ymap` that is the inverse of how it stands.
- It reads GTA V's compiled files (resource version 2), up to 64 MB once inflated. It does not read XML ones.

`vicerpf gta5 place place.ymap place.ytyp --game <game> --name <name> --at x,y,z -o <folder>` writes GTA VI placement
files: `<name>.ztyp` with the kinds of model, and `<name>.zmap` with where each one stands. An interior also gets a room
file (`.zmt`) and a `.zmap` of its own. Give it all the `.ymap` and `.ytyp` files of the map at once. Seen in
game under larp (2026-12-22): a house and a footbridge stood where it put them.

- `--at` is where the map goes in GTA VI. `--from` is the point of the GTA V map that lands there. Without it that's the
  middle of the map, at its lowest height. `--turn` turns the map about that point, in degrees, anticlockwise seen from
  above.
- It prints the spot it used as `--from`, `--at` and `--turn`. Give `gta5 collision` the same three for the map's `.ybn`
  files. The collision inside a `.ydr` goes in the model's `.zdr` with `--into`, without a spot.
- It needs the game folder because the new files start from small ones of the game. It writes nothing there, and
  stops if `-o` is in it.
- Pick a `--name` the game doesn't have. The command doesn't check that.
- Positions, rotations, scales and LOD distances carry over. The boxes that say when the map loads are worked out anew.
- A model needs its name, not only its number. So keep the `.ydr` files next to the `.ymap`: names come from the files
  there.
- Each `.ymap` gets its own `.zmap`, and one with more than 1,500 models is split. With more than one they are
  `<name>_1.zmap`, `<name>_2.zmap` and so on.
- A model or a placed thing with a number past 1,000,000 is left out and counted.
- Not done yet, and counted in the output: models that aren't in one of the `.ytyp` files (GTA V's own
  props), `.yft` models, far LOD models, models that only show at some hours, parked cars, occluders, grass, far lights,
  and extras on models such as lights and ladders.
- GTA V's flags on models and placed things don't carry over. It counts how many had some.
- It doesn't convert the models, textures or collision. `gta5 model`, `gta5 textures` and `gta5 collision` do that.

An interior in the `.ytyp` comes along with its rooms, portals, entity sets and the things in it. No game run has tried
one yet.

- The files are `<interior>.zmt`, which says where each room is, and `<name>_interior_<interior>_milo_.zmap` for each
  place it stands. All placed interiors are counted together, and from the second on the number comes first:
  `<name>_2_interior_<interior>_milo_.zmap`. The interior itself is in `<name>.ztyp`.
- It keeps the name it has in GTA V, so make sure GTA VI has no interior of that name. If its name isn't known, it's
  `<name>_interior_1` and so on, and the output says so.
- Its collision is a file of its own. Make it with `gta5 collision` without `--from` and `--at`, name it
  `<interior>.zbn` and add it to the same archive as the `.zmt`. vicerpf then writes the list the game finds it by.
- A room is the box GTA V gives it. A room that isn't a box, such as an L, reaches further than its walls. A room with no
  box gets the whole interior's, and the output says so.
- Every room gets the same light, one of the game's own settings. GTA V's names for them mean nothing in GTA VI.
- Of a portal's flags only 2, 8 and 64 carry over, and mirrors and a portal's own sound setting don't. Neither do a
  portal's opacity (`opacity`), a room's flags and exterior visibility depth (`exteriorVisibiltyDepth`), and places with
  their own light and colour. It counts these.
- A placed interior's group and floor are always 0, and its scale is always 1. It counts the ones with another scale. A
  room keeps its floor.
- A placed interior's `MLOInstflags` is not read. The new one has the value of the game's file it starts from.
- A thing in no room and no portal goes with the outside, and it counts them.
- It has no sound settings and no far model yet. The game's own interiors nearly all have both.
- Left out, with the reason: an interior with no room besides the outside, with more than 31 rooms, with a portal that
  doesn't have four corners, and with a number past 1,000,000. Also one with more than 10,000 things, rooms, portals and
  sets, or more than 4,000 in one list, such as the things of one set. In all interiors together it takes 50,000 of
  those. It takes 1,000 interiors, and places 1,000.
- A portal that leads to a room that isn't there stops the command, and nothing is written. `gta5 map` stops on it too.

`vicerpf gta5 textures car.ytd -o <mod folder>/data.rpf/<path>/<name>.ztd` turns a GTA V texture dictionary into a
GTA VI one, with no game folder. The file it writes is a sized resource file (above), so `mod pack` puts it in place
of the whole entry. Seen in game under larp (2026-12-22) with an earlier build: DXT1, DXT5 and A8R8G8B8 textures, on a
car's instrument cluster. DXT3 and BC7 are only tested offline. We only tried it on `.ytd` files we made ourselves, not
on one from GTA V.

- DXT1, DXT3, DXT5, BC7 and A8R8G8B8 textures carry over with their names, sizes and pixels. Nothing is compressed
  again.
- A8R8G8B8 mip levels carry over down to 1 x 1. DXT and BC7 ones stop at the last level with both sides at least 4
  pixels, because GTA V stores the smaller ones as less than a whole block. The rest are dropped and counted, and so are
  levels past the end of the file.
- The mip levels of a texture whose size isn't a power of two aren't proven, uncompressed ones included. We have no GTA V
  file that shows how it stores them.
- A texture in another format is listed with why it was left out. So is a second texture of the same name, and one whose
  name isn't UTF-8 text.
- A `.ytd` that holds more than 512 MB once inflated stops with an error, and so does one whose textures would take more
  than 512 MB of pixels in the `.ztd`. Split the textures over several dictionaries.
- Two textures of a `.ytd` can use the same pixels, and each gets its own copy. When such copies add up to more than 64 MB
  it stops with an error. Save the `.ytd` again so that each texture has its own pixels.
- The game asks for a texture by name. The new dictionary replaces the whole old one, so it needs every texture name
  the old one had.
- A GTA VI car's body textures are not in a dictionary. They are in the texture stores (`.ttpf`): use `--map`, below.
- It also takes a `.ydr`, for the textures inside that model.
- It reads the `.ytd` of GTA V Legacy (resource version 13). One from GTA V Enhanced stops with an error.
- The dictionary is laid out for the Xbox build only.

`vicerpf gta5 textures car.ytd --map names.txt --game <game folder> -o <mod folder>` puts the textures into GTA VI's
texture stores instead. You say which texture replaces which in `names.txt`, one a line: the GTA V name, a comma, then
the GTA VI name or its 16 hex digits. Lines that start with `#` are skipped.

```
# GTA V name, GTA VI texture
adder_body, e2a94fec5fcbceb5
adder_livery, my_new_livery
```

`vicerpf refs <game folder> <path of the model>` lists the textures a GTA VI car uses. Each texture is written as
`<mod folder>/<store>.ttpf/<16 hex digits>.png`, in the store the game keeps it in. Run `mod check` next: it reports a
texture its store can't take. Tried in game under larp (2026-12-22) with an earlier build and one picture on two
vehicles: on the bulldozer's wire mesh its colour and its holes both showed.

- On a part with layers of paint and dirt, only some of your picture may show. On the wastelander's bed the holes showed,
  but the colour did not.
- At the game's own size a texture keeps the store's format, mostly BC7. So the picture is compressed again and loses a
  little quality, and its mip levels are made from the largest one. BC1 has no half-transparent pixels, and BC5 keeps only
  red and green.
- At another size it takes the format of another texture of that size, BC7 sRGB first. That suits a colour texture. A
  normal or specular map would most likely look wrong, so give those the game's own size. The command says which
  textures have another size.
- A few textures are in two stores. The PNG is written for each of them. If `mod check` says one of the two stores can't
  take the size, delete that PNG.
- Many cars share textures. A changed one shows on every car that uses it.
- A name the game doesn't have becomes a new texture, in `ttdb_vehicles_loose_0_1.ttpf` or `_1_1` by its hash. Nothing
  shows it until a model or a sticker asks for it.
- The new size may differ from the old one, but the store needs another texture of that size.
- The `.ytd` can hold up to 512 MB, listed or not. Split a larger one first.
- `mod pack` writes the whole store again, and the vehicle stores are 195 to 890 MB. To use
  two mods that change one store, put both in with `mod install`.
- DXT3 textures and ones of more pixels than 8192 x 8192 are left out. Normal and specular maps go in as they are, but
  GTA VI may use their channels differently.

`vicerpf gta5 addon <folder> --to banshee` turns a GTA V add-on car into a mod that adds it to GTA VI.
Three add-on cars and a van made with `gta5 addon` alone have been driven in the game with a test loader. The cars were on
the `banshee`, the van on the `boxville`. The new car needs mod loader v0.2.6 or newer.

The new car is a copy of the game's car that `--to` names. It gets the add-on's values, handling and body. The game's
own car stays as it is.

```
vicerpf gta5 addon <car folder> --to banshee --name mycar --shown "My Car" --game <game folder> -o mymod
vicerpf mod install <game folder> mymod
```

- `<car folder>` is the add-on as you downloaded it, unpacked. Its `vehicles.meta`, `handling.meta`, `<model>.yft` and
  `<model>_hi.yft` can be anywhere in it. `<model>` is the add-on's own model name. If it has only a `dlc.rpf`, take the
  files out with OpenIV first.
- A mod that replaces one of GTA V's cars has the `.yft` files and no `vehicles.meta`. It becomes a new car too. Only the
  body is the mod's. The handling, seats, sound and everything else are those of the car that `--to` names, also when the
  mod has a `handling.meta`. Its name is the one of the `.yft`, so give it another with `--name`. The command goes by the
  wheels in the `.yft`: it takes cars with four wheels and motorbikes, and stops at a truck with more than two axles, a
  trailer or a plane. It also stops when there is a `dlc.rpf` in the folder, because the whole car can be in it. Any other
  `.rpf` is skipped, and the result names it. We tried three in the game: a four-door car, a two-door car and a motorbike. All three drive.
- `--to` is the game's car to build on: `banshee` for a car, `feroci` for a car with four doors, `boxville` for a van or
  `double` for a motorbike. The feroci's rear doors opened on the one car we tested in the game. `stanier` still works,
  but it isn't right yet (see `gta5 body`). With `--body` it can be any car without a folding roof. Pick the one closest in
  size then, with the same doors.
- The body is made the same way as `gta5 body` above makes it, from `<model>.yft` and `<model>_hi.yft`. The stock car's
  wheels go to the add-on's places and sizes too. That has not been tried in the game on the boxville yet. The double's
  wheels stay where they are. Without a `<model>_hi.yft` it uses the one there is. The command says what will look
  wrong. It stops when there is no `<model>.yft`, and when two of them have the same name. It also stops at a `.yft`
  from GTA V Enhanced.
- `--body <models>` takes models you converted yourself instead: a folder with `mycar.zft`, `mycar_mid.zft` and
  `mycar_hi.zft`. All three can have the add-on's model name or the stock car's too. The command stops when one is
  missing or broken, and it says which files it took.
- `--car` picks the car when the folder has more than one. Without it the command stops and lists them.
- `--name` is the new car's name, 1 to 15 of `a-z`, `0-9` and `_`. Without it the car keeps its model name.
- `--shown` is the name players see, in English only. Without it they see the new car's name.
- `--colour C81E1E` is the body colour as RRGGBB. Without it the car has the stock car's.
- `--mods <folder>` says which mods folder to look in for a mod that already has the name.
- `-o` is a new folder or an empty one. The command never writes over a file.

These carry over:

- from `vehicles.meta`: the class, plate, wheel type, swankness, buoyancy, most flags, and the numbers and switches the
  game has a known field for. The command lists every field it leaves out.
- the make in `vehicles.meta`, if GTA VI has it too, such as `OBEY` or `KARIN`. Before, only the stock car's own make was
  kept. We have not looked at it in the game yet.
- from `handling.meta`: the same fields as `gta5 handling` above. Without a `handling.meta` the car drives like the
  stock one, and the command says so. If the stock car takes the record a value is in from its parent, the new car gets a
  whole copy of the nearest parent's record with your value in it. The stock car and its parents stay as they are. If no
  parent has the record, the value is in the list of what is left out.

These don't:

- its own collision, tuning parts, sound and textures. The new car has the stock car's.
- its liveries. The new car has none, and none of the stock car's wraps either.
- on a motorbike, the `double`'s shop parts that have a model, such as mudguards and exhausts. They are made for its own
  body, so the shop doesn't offer them for the new bike.
- on a motorbike, how it leans, wheelies and stoppies (`SubHandlingData`). Those stay the `double`'s.
- a make GTA VI doesn't have. The new car has none then, and the command says so. A car without a `vehicles.meta` never has one.
- flags that go with the stock car's parts, such as the ones for extras and liveries.

A `.meta` file that is broken or over 4 MB is skipped, and the command names it. It stops when the car itself can't be
read, when two files give the same car different values, and when the add-on is not a car or a
motorbike. It also stops when a motorbike is given a car to build on, or a car the `double`.

## New cars

`vicerpf car copy` writes a mod that adds one of the game's cars again under a new name. Every stock car stays as it is.
The new car needs mod loader v0.2.6 or newer. Copies of a car, a bike, a truck, a boat and a helicopter have been driven in
the game without a crash. The copies of the `banshee` and the `double` took yellow paint like the stock ones. Only yellow
has been tested. `mod install` rebuilds `data.rpf`, `script.rpf` and `common.rpf` for it. Have 2 GB of disk free.

```
vicerpf car copy banshee vrcar1 --game <game folder> -o mycar --shown "My Car"
vicerpf mod install <game folder> mycar
```

- The first name is a stock car's model name. The second is the new car's: 1 to 15 of `a-z`, `0-9` and `_`.
- `--shown` is the name players see. Without it they see the new car's name. It goes into the English
  text table only, so a game in another language doesn't show it.
- The new car has the same model, sound and parts as the stock one. It has one kit and one layout of it. It gets a car
  record, a kit, a layout, class items, handling and a shown name of its own.
- It has the stock car's wraps too. The wraps, the parts they are in and their pictures get names of the new car. The game
  drops the pictures with the car they came with, and it crashed when two cars had pictures of the same name. In the game
  a copy of `banshee` kept its stripes, also after the stock one was gone. The wrap of a copied motorbike hasn't been seen
  yet.
- The new car always has the stock car's first layout. The game picks one of a stock car's layouts each time, so the two
  can spawn with a different colour or wrap.
- The mod folder has the new car's data files (up to six), its lines in three lists of `vehiclecontent.zmt`, its handling
  records and its shown name under two labels, `<name>_name` for its kit and `<name>` for its record.
  If the stock car is on the list of light files or the priority list, the new car goes on it too. Its three models go in `stream/`.
- The command stops when the game or an installed mod already has the name, or when the folder of `-o` holds
  something. `--mods <folder>` says which mods folder to look in.
- It also stops for a stock car it can't copy, such as one with no kit. The message says why. Pick another one then.
- Game version 1.0.2.1 has room for 350 cars, which is 23 more than it has. `mod install` counts them in the list it would write,
  whichever way the mods change it, and refuses the mod that goes past 350.
- `mod install` rebuilds `data.rpf` (481 MB) for the car's text and handling. The game's lists of cars are one small archive
  in `packs.rpf`. `mod install` puts a copy of it, with your cars added, in `script.rpf` as `vicerpf/addon/vehicle_metadata.rpf`.
  Then it changes the one line of `common.rpf`'s `changesets/ccs_core_vehicle.meta` that names the game's own. `packs.rpf`
  (4.8 GB) stays as it is, and so does `levels.rpf`.
- That can't be done when a mod or a game update has changed that line. `mod install` then says so and rebuilds the whole
  `packs.rpf`, as it did up to 0.16.0. That needs about 6 GB of free disk. `mod pack`, and `mod live` into a folder without
  installed mods, always do it that way.
- Cars that 0.16.0 or older installed move to the small way at the next `mod install`, `mod uninstall` or `mod redeploy`.
  vicerpf's own `packs.rpf` is removed from the mods folder then, unless another mod changes it.
- Don't use an older vicerpf on that mods folder afterwards. `mod live` in 0.16.0 and older doesn't know the small way and can leave a
  game that doesn't start. `mod redeploy` with this version puts it right.
- `mod uninstall` of the last car stops with an error when another program has the mods folder's `common.rpf` open. The car
  stays installed. Close that program and try again.
- The handling is a copy of the record the stock car uses. That record can have another name: `blazer4` and 19 other
  stock cars don't use one with their own name.
- A handling record only has the values that differ from its parent's, the record named in `_0x49A01A86`. The game takes
  the rest from the parent. The one of `blazer4` has none of its own. To change a value the copy doesn't have, first copy
  the `Item` it is in from the parent's record.
- To change how the car drives, edit the values in the mod's `vehiclehandling.zmt.patch.json` and install it again.

## Mods

`vicerpf mod pack <game folder> <mod folder> -o <mods>\rpf` rebuilds every archive that the mod's
loose files go into (laid out like the package: `common.rpf\data\version.txt`, nested archives
included), each once. The mod loader ([vicerpf-modloader](https://github.com/0x000NULL/vicerpf-modloader)) is a mod (`vicerpf_mods.dll`) for every Xbox layer (VIctory and its
forks, darner, larp and its forks) that makes the game open those rebuilt archives in place of its own, so the
install is never changed; see its README. Which layers it was run under, and when: ViceHook's
[docs/COMPAT.md](https://github.com/0x000NULL/vicehook/blob/main/docs/COMPAT.md).

One `mod pack` at a time puts files into an output folder. Each builds its own archives first, so two can build at the same
time. With `--loose` the whole run has the folder to itself. Another `mod pack` waits about a second, then stops with an
error: run it again when the first is done, or give it another `-o`. The lock is the file `.vicerpf-pack.lock` in that
folder. If a command was killed, the file can stay there, but it does not stop the next one.

`vicerpf mod pack <game folder> <mod folder> -o <folder> --loose` writes the mod as loose files instead, which the mod
loader 0.2.0 and newer reads in place of the game's with no archive rebuilt in place: `common/data/version.txt` for a
file of common.rpf (`platform/` for data.rpf, `audio/` for audio.rpf, and a pack's own mount, such as `story000/` for
story000.rpf and story000_script.rpf), the whole changed archive for a file inside a nested one
(`platform/data/credits/credits.rpf`, or `story000/data/itemdatabase/catalog_sp.rpf`: 6.8 MB, not the 20 GB story000.rpf),
and `g/<path>` for a texture store or an archive with no mount. The packs' mounts are the ones the mod loader's log shows
the game asking for (`mount story000: is ...`), since their names follow no rule: story000_bvh4.rpf is `story000_bvh`,
core_bvh4.rpf `bvhpack` and core_licenses_data.rpf `core_licenses`. A nested archive is copied out of the game's
archive and rebuilt on its own, so the top archive is not rebuilt for it: the item database's catalog_sp.rpf packs in
8 s with about 20 MB of work space, where rebuilding story000.rpf took 38 s and 20 GB. A file of the top archive itself
still rebuilds the top archive in the work folder. Not working in the game: an archive the game mounts through a content changeset, served loose.
Those include `packs/base/data/weapons/weapon_metadata.rpf` (ccs_core_weapon) and the language archives such as
`american_final.rpf`, both read through `platform:`. Four larp launches crashed at start after the loader served one,
the game's own unchanged weapon_metadata.rpf among them. A trace showed the game reads such an archive's header and table
of contents from the loose file and then never reads its entries from anywhere, so its files never load. An archive
the game's own code opens, as the item database opens story000.rpf's catalog_sp.rpf, loads loose. So a change to a
changeset archive ships in a rebuilt top archive: pack it without `--loose` (a rebuilt data.rpf is about 481 MB, a
rebuilt packs.rpf 4.8 GB). `--loose` warns when it writes an archive under `platform/`. A
streamed resource (a model, a texture dictionary, a `.ztyp`) isn't read through a mount, so it goes to
`stream/<its file name>` instead: the entry under a 16-byte header, as the game reads a loose resource (FORMAT.md, "Loose
resources"); the mod loader reads these from 0.2.1 on. It is made from the game's own entry, or from the mod's
whole file for it with the edits that come after that file, so no archive is rebuilt
for it, not even a 76 GB levels.rpf. A
new model that sits directly in a mounted archive goes to `stream/` too. A loose file has no texture list and no other
columns of an archive. A
file the mod already has under `stream/` is copied when it is a loose resource, its contents read and
no part of it lies across two of the game's memory blocks; else it is refused. `mod check`
looks at the files under `stream/` too, and names one whose header or length is wrong, whose contents don't read or with such a part. A `.zbn` that covers another
area than the game's own is refused: its box is in the archive's table, so pack it without `--loose`. One already under
`stream/` is copied with a warning, because `mod pack` does not know which entry it is for. A new `.zbn` directly in a top
archive with a mount is refused too. Anywhere else its whole archive goes out, with the box. `vicerpf cat --loose <entry>`
writes one from an entry of the game, which is how a mod adds a model under a new name
(`cat --loose ...\mint_sign_biohazard_01a.zdr > stream\vh_sign.zdr`, plus its archetype in a `.ztyp`). The folder is
the `data/` of a ViceHook mod package with loose files, and goes into `mods\loose\<mod>\` as it is.

`mod install` puts a mod's `stream/` files in `<mods>\loose\<mod>\stream\`, and `mod uninstall` takes them out again.
It refuses a file name another installed mod already has, and a `loose\<mod>\stream` folder it did not make itself.
It keeps a list of the files it put there and never deletes or replaces any other, in `stream` or next to it. If a new version of
the mod has a file with the name of one of yours, it isn't installed until you move yours away. A file under a name on
that list is the mod's, so don't edit it there. On most disks it is the same file as the one vicerpf keeps for the mod, so
an edit changes both, and an uninstall removes both. Else the next `mod` command puts the mod's own back. To change it,
change it in the mod's folder and install the mod again. After an uninstall the
game still reads the files you left in `stream`. `mod pack`
without `--loose` leaves them out and says so.

What was tried in the game, run by run, is in [TEST-LOG.md](TEST-LOG.md). The short list is
[Tested in the game](wiki/tested-in-game.md).

**Texture stores.** Many textures the game draws (the models' textures: vehicles, peds, buildings;
much of the UI) come from the texture stores beside the archives, `data/ttdb/**/*.ttpf` and
`pack/*/data/ttdb/**/*.ttpf`; a dictionary may hold a smaller copy. The map screen's filter icons are an example: `pausemenu_map.ztd` in
textures.rpf has `filter_story` at 64 x 64, `data/ttdb/ui/ttdb_ui.ttpf` at 128 x 128, and a repainted
dictionary copy stayed unpainted on screen in two launches. A mod changes a store's texture with
`<store>.ttpf/<texture>.png` (the store's path in the game folder; the texture by name or by 16 hex
digits, as `convert` names it), and `mod check`, `pack`, `install`, `uninstall`, `list` and `live` take
it as they take a dictionary's texture: the store is rebuilt whole, in the place it has in the game
folder, under the mods folder's `rpf` (`rpf\data\ttdb\ui\ttdb_ui.ttpf`, 845 MB, about 3 s), read back
after it is written, and removed by `uninstall`; two mods that change textures of one store both take
effect, the later one where they change the same texture, and `install` and `list` name the store. The
mod loader gives the game a file under `rpf` for the one at the same path below the game folder,
archives and stores alike (the whole path: `data\ttdb\ui\ttdb_ui.ttpf` and the store of that name in
`pack\core_restofworld` are different files). In the game: the sixth launch drew the map screen's
filter icons from a store rebuilt this way ([TEST-LOG.md](TEST-LOG.md)).

**Live edits.** `vicerpf mod live <game folder> <mod folder>` packs the mod for the loader, then watches
the folder: an edit that keeps an entry's size (a texture, a PSIN value, a raw file of the same length)
is written into the rebuilt archive the running game has open. A resource's virtual block has to keep its size too. Its
file may have its header or not: RSC8, as `cat --loose` and the window's RSC8 button write it, or VRES, as other tools
write it. That goes for a file that is there when `mod live` starts and for one you save later. Changed entries are stored in uncompressed
(codec 0) chunks for this where the entry has a chunk table (a resource after its 16 lead bytes), as they are for one without; an entry stored as one deflate stream cannot be edited live, and the loader opens rebuilt archives with
write sharing. The new bytes are in the file at once. The game showed them the next time it read the
entry for one dictionary, the pause menu's (it read it again when the menu was opened again); the map's
filter icons, read just after their edit, did not change, as the game draws them from a texture store
(above). Textures the game keeps
loaded were not tried. An edit that changes an entry's size (most text and sound edits) needs a restart, which
`mod live` says. So does collision that covers another area than before.
A store's texture is packed in stored chunks, so a picture of the texture's own size is written in
place. A picture of another size goes in when you start `mod live` again, but only if the store has a texture of that size.
`mod live` finds a save by the file's modified time, so it misses one by a program that puts the old time back. A whole
file and an edit of the same entry (`LANG` and `lang.json`) are written together, as `mod pack` does.
Each edit reads the archive's table of contents again from the file; when something else has rebuilt the
archive since (an install, the window's build) and the entry has moved, `mod live` stops and says so
rather than write. Into the mods folder's `rpf` (the default) the installed mods are packed together with
the live folder (it comes last in the load order; an installed copy of the same mod is left out
meanwhile, and an archive that only that copy changes is taken out; the game is sure to read its own from
its next start), an edit is written on top of the installed mods' edits of the same entry, and the archives are listed in `mods.json`.
An install, an uninstall or a redeploy meanwhile stops `mod live` with a line that says so: start it again.
When `mod live` is stopped with Ctrl+C it rebuilds them from the installed mods alone (killed otherwise, the
next `mod install`, `uninstall` or `redeploy` does, and `mod list` says so until then).
With a list from 0.9.9 or older only `redeploy` clears an archive that no installed mod uses. `install`, `uninstall`
and `order` leave it. If that rebuild fails,
the archives still hold the live folder's edits: fix what the error names, then run `mod redeploy`. The error also
names each file of yours that is still called `.kept`: give it its old name back. A file
saved while `mod live` still packs is written right after. One that another program holds is tried again until
it can be read. A file of your own where `mod live` writes an archive is kept as
`<archive>.kept`. `mod live` says its full path, and the file gets its own name back when `mod live` stops, unless an
installed mod goes into that archive. If it is killed while it puts its archives in place, the next `mod` command puts your
file back, or leaves it as `<archive>.kept` and says so. If it is killed later, your file stays `<archive>.kept`: run
`mod redeploy`, then give it its old name back. The same goes for `--out` to a folder named `rpf` that has
vicerpf's list or the loader beside it, or that already holds files, also with no mod installed. In any other `--out`
folder the archives are replaced and nothing is kept, so use another folder name to write the same folder again and again. A file of your own that you put in place of an archive `mod live` wrote stays, or is
kept the same way when a mod goes into that archive. vicerpf tells it apart by its size, so one of exactly the same size
counts as `mod live`'s. A raw file that is the entry itself (`x.xml` of the
game's own `x.xml`) is edited live like any other.

**Mod packages.** A mod is a folder laid out as for `mod pack` (loose files and converted forms) with a
manifest, `vicerpf-mod.json` (name, version, author, description, the game version it is for, its
files, and optionally `order`: the place in the load order it asks for, 1 being the first), which
`mod init` writes (`--order N` for the place, and `--version`, `--author` and `--description` for the rest).
Run it again after you add files or the game updates: it changes the files and the game version, and keeps
every other field, such as `version` and `requires`. To change one of those, edit the file:

```
vicerpf extract common.rpf -p data/version.txt -o mymod   # a mod folder: the files it changes, as laid out in the package
vicerpf mod init    mymod --name my-mod --game D:\Games\GTA6
vicerpf mod check   D:\Games\GTA6 mymod     # every problem, nothing written
vicerpf mod install D:\Games\GTA6 mymod     # into VIctory's mods folder (--layer, --mods)
vicerpf mod install D:\Games\GTA6 mymod.zip # the same from a zip
vicerpf mod list    --game D:\Games\GTA6    # load order; entries changed by more than one
vicerpf mod order   D:\Games\GTA6 my-mod 1  # 1 = first, lowest priority
vicerpf mod off     D:\Games\GTA6 my-mod    # out of the game, but its files are kept
vicerpf mod on      D:\Games\GTA6 my-mod    # back in, at its old place in the load order
vicerpf mod uninstall D:\Games\GTA6 my-mod
vicerpf mod redeploy  D:\Games\GTA6         # after a game update
```

A manifest can name other mods. `requires` lists mods that have to be installed first. `conflicts` lists mods
that can't be installed with this one, and it counts both ways. `load_after` and `load_before` set its place
next to those mods when both are installed:

```json
{ "name": "my-mod", "version": "1.2", "files": ["data.rpf/data/lang/american_final.rpf/global.zldbmt.json"],
  "requires": ["base-fixes"], "conflicts": ["other-labels"], "load_after": ["base-fixes"] }
```

An install that would break one of these is refused, and the message names both mods ("my-mod and
other-labels conflict"). A new mod goes after the mods it loads after, even when its `order` asks for an
earlier place. `mod uninstall` won't remove a mod another one requires, and `mod order` won't move a mod to
the wrong side of one it names.

`mod off` rebuilds the archives without that mod, and `mod on` rebuilds them with it. While it is off, its files are in
`<mods>\vicerpf\off\<name>`, and a pack that came with it (peds, a converted map) is there too. `mod list` shows it with
`off` in place of a number. Two mods whose packs have the same place can both be installed when only one of them is on.
`mod off` won't turn off a mod that another one requires, and `mod on` won't turn on a mod while one it requires is off. If either fails, nothing
has changed. `mod uninstall` takes out a mod that is off too, and installing a new version of it turns it on. vicerpf 0.17.0 and older don't know a mod that is
off: they don't list it, but they leave its files alone.

`vicerpf mod zip <mod folder>` writes the folder as one zip, `<name>-<version>.zip`, with the manifest at its
top, to share it. `mod install` takes that zip. A zip of that name that is there is replaced.

**A mod with a pack.** New peds and converted maps come with an archive of their own, the pack. It is in the folder `own`, in
the mod folder or beside it when the mod folder is called `package`: `own/rpf/pack/q/q.rpf` for peds and
`own/rpf/pack/v/v.rpf` for a map. `mod install` puts it at the same path in the mods folder, a new version replaces it, and
`mod uninstall` takes it out. It all happens in one change, so if a step fails, both are as they were.
The manifest's `"pack"` is the SHA-256 of the pack. `mod init` writes it, and `mod zip` puts the pack in the zip.

`mod install` refuses a mod, and `mod check` has an error for it, when its pack is missing, is another one than the manifest says,
or comes with other files in `own/rpf`. With `--mods` the check also has an error when another mod has its pack in the same
place, or when a file is there that is not from an installed mod. `mod install` never replaces that one. vicerpf 0.17.1 and
older left the pack out and still said `installed`. `mod list` says so when an installed mod's pack is not there.

Next to ragetools' or_loader.dll: both loaders can sit in one mods folder, and both take the game's file
opens. or_loader serves the mods in the game's own `mods` folder through the game's file functions, so where
one of them changes an entry an installed mod changes too, the game reads or_loader's. `mod list --game` and
every install name those entries (`clash: ... the game reads <mod>'s`), and the mod loader's log says when
or_loader.dll is beside it. A mod there that vicerpf can't read gets a warning with the reason, because its clashes
are not known.

`mod install` also takes other tools' packages, as a folder or a zip, and `mod check` checks one (a zip too) as the
mod install makes of it:

- ragetools' `openrage-mod/1` (`mod.json`): `data/<device>/<path>` goes to `<device>.rpf/<path>`, `files/<path>`
  to that path, and `archive_patches` (the older form's `files`) by archive and row. Its `requires`,
  `conflicts`, `load_after` and `load_before` carry over. Streamed assets (`stream/`) are left out with a
  warning, because they name no archive.
- LML's `install.xml`: each `FileReplacement` puts its `FilePath` at its `GamePath` (`data.rpf/data/x.meta`).
- forge9's `mod.toml`: each `[[replace]]` and `[[patch]]` names an entry of `target_archive` by index (`5/3`). They
  count in the order they have in the file. A `file` replaces the entry, and a warning names what was above it and is
  not used. The text, xml and bytes ops of a `[[patch]]` become a `.patch.json` (Patches, below) guarded by
  `base_sha256`. The ops of several `[[patch]]`es for one entry are all used, in the package's order. When their
  `base_sha256` differ, only the first is checked, and a warning says so.
- Keystone's `mod.json` and HorizonMods' `pack.json` are refused, with the reason. Keystone packages carry
  plugins for a framework, which ViceHook's installer installs. HorizonMods packs write only under
  `<game>\horizon`, never into the game's archives.

An `openrage-mod/1` or LML package that gives no name gets its folder's name. In a zip with no top folder it gets the
zip's file name, without the ` (1)` or `(1)` that a browser adds to a second download. That is one
or two digits: `mod (2025).zip` keeps its year. A forge9 package with no name is refused.
The installed mod's manifest says what the name was made from: `"named_after": {"zip": "mod"}`, or `folder`. Such a package only
replaces a mod that was named after the same. If another mod has the name, it is installed as `mod-zip` or
`mod-folder`, and a note says so. Mods that an older vicerpf named have no `named_after`, so they count as another mod:
installing such a package again adds a second copy. Uninstall the old one, which has the folder's name or
`vicerpf-zip-` and a number.

Every install that replaces a mod says which one, with its old version and author and the new version.

`mod install` also takes a `.zip`, under any file name, and so does **Install a mod...** in the window. The mod folder in it is the one with `vicerpf-mod.json`: at
the zip's top, in `data\` (a ViceHook package, with `vicemod.json` at the top) or in a folder further down. When a zip
has one `vicerpf-mod.json`, that is the mod, whatever is beside it. With two or more in folders further down, the zip
is refused and the message names them. Another tool's package at the zip's top, or in its one top folder, is the mod
even with a `vicerpf-mod.json` further down in it. Anywhere else it counts only when there is no `vicerpf-mod.json`,
and two of them are refused too. A Keystone or HorizonMods package next to one that vicerpf can
install is skipped. A mod in a plain folder is found the same way as in a zip. The search goes through 20,000 files
and folders, 32 folders deep. When there are more, the zip is refused, because another mod could be in the rest.

The zip is unpacked into a new temporary folder, installed from there, and the copy is removed. An entry whose path
leaves the folder, that is a link, or that has a name Windows can't hold (`What is this?.txt`, `aux.txt`,
`Notes 12:30.txt`) refuses the whole zip before anything is installed, and the message names the entry.

`mod check` finds the mod like `mod install` does, and has an error for a manifest, a file name or a link that
`mod install` refuses, in a folder, a zip or another tool's package. With `--json` it is in `errors` too. A mod
for another game version is only a warning in `mod check`, so it still exits 0. When the mod is in a folder below the
one you gave, a warning says which.

With `--json`, `mod check` also lists every archive and file that `mod install` would change in the mods folder, before
anything is written. [LAUNCHERS.md](LAUNCHERS.md) has the fields.

The manifest can be saved as UTF-8, with or without a byte order mark, or as UTF-16. Anything else you give it (a
`.rar`, a web page, a download that stopped early, a mod for ViceHook) is refused with one line that says what it is
and what to do.

VIctory's mods folder is `mods` in the folder `VICTORY_HOME` names when that is set (VIctory's own
rule, for its data on another drive), else `%LOCALAPPDATA%\victory\mods`. Every `mod` command takes it.
The window uses the launcher picked in it instead (see [Desktop app](#desktop-app)). `--mods` goes first, then `--layer`.
 `--layer` takes another layer's, by the rules ViceHook's installer uses: `larp`
`%LOCALAPPDATA%\larp\mods`, `darner` `%LOCALAPPDATA%\darner\mods`, also when `DARNER_HOME` is set (0.18.0 and older use `DARNER_HOME\mods` then, which
darner doesn't load mods from: give them `--mods "%LOCALAPPDATA%\darner\mods"`. 0.19.0 and newer print a warning that names the mods still
in the old folder. They don't move or delete them, and `--mods` with the old folder lists them or takes them out. If `darner.exe` is in the `DARNER_HOME` folder or in a
folder right in it, it stays `DARNER_HOME\mods`: by its code, darner loads mods from there too), `vodka`
`LARP_MODS_DIR` (VODKA's other folder is beside `vodka.exe`: give it with `--mods`. `vicerpf gui --layer vodka` and `vicerpf gui --layer darner` also use the folder you picked in the window earlier, the other commands don't). `--mods` names any folder. Since 0.19.0, a `--mods` with the name of a set variable left in it,
like `%LOCALAPPDATA%\larp\mods`, is refused: PowerShell doesn't fill it in, and a folder with that name would be made. Write `$env:LOCALAPPDATA` there. The load order is kept there, in `vicerpf\mods.json`: a new
mod goes to the place its manifest asks for, else last; an upgrade keeps its place; `mod order` moves it.
The files of a mod are the ones its manifest lists (a file in the folder it does not list is left out, and
`check`, `pack` and `install` say so); a file in no folder named as an archive or texture store of the
game (a readme.txt or Thumbs.db at the top of the folder) is left out with a warning by `mod init`,
`check`, `pack` and `install` alike (`mod init` also leaves out Thumbs.db, desktop.ini and .DS_Store
anywhere), and a mod none of whose files goes into one is refused. A manifest's files are relative paths
of plain names (none ending in a dot or a space, which Windows would take for another), and a mod's name
is one Windows keeps apart from every other (no trailing dot or space, no device name such as `CON`, not
an installed name in other letter case). Paths that differ only in letter case (`COMMON.RPF/...`,
`common.rpf/...`) are one archive and one entry, as they are for the game.
`check`, `pack`, `install` and `mod live` stop on a file name that not every system can use, such as
`notes: v2.txt` or `aux.txt`, and name the file.
`pack` and `mod live` refuse an `--out` that goes through a link inside the mod folder. When `--out` is in
the mod folder, a link anywhere under `--out` is refused too, and when `--out` is the mod folder or a folder
above it, any link in the mod is. Choose a folder that is not in the mod or above it.
They also refuse to replace a file that is in the game folder, unless it is in a folder called `mods`. That
goes for `pack --loose` and for a mods folder's own `rpf` too. With a mods folder in the game folder that is
not in a folder called `mods`, give `mod live` an `--out` outside the game folder.
`pack` and `mod live` put no new archive in the game folder either, unless it is in a folder called `mods` or
in a mods folder's own `rpf`. `pack --loose` can put new files there. When a folder inside the output folder is
a link into the game folder, `mod live` stops before it changes anything: remove the link and run it again.
`install`, `uninstall`, `order` and `redeploy` replace the archives in the mods folder's `rpf`. The mods
folder can be anywhere in the game folder, under any name, and it can be the game folder itself. There its
`rpf`, `vicerpf` and `vicerpf\packages` have to be real folders. When one is a link into the game folder,
the commands stop before they change anything, unless it leads to a folder called `mods`. A link to the game
folder or to a folder above it is always refused. They also stop when a folder inside `rpf` is a link into
the game folder and an archive would go there, a new one too. Remove the link and run the command again.
`uninstall` also works when `rpf` itself is such a link: it takes the mod off the list, leaves every file in
`rpf` as it is, and names the ones to look at.

An install is all or nothing: the mod's files are copied in beside its package, every archive is built
beside its place (`<name>.<number>-<number>.partial`) and read back, and only when all are built are they put in place, each
archive they replace kept aside (`<name>.vicerpf-<number>.old`) until the mod is listed; when any step fails, what was done is
undone and the mods folder is as it was. `mod uninstall`, `order` and `redeploy` work the same way (an
uninstall whose rebuild of the other mods fails changes nothing). `mods.json` names a change before it
starts and is written beside and renamed; a command that was stopped half way is undone by the next `mod`
command (`mod list` too), or when a window opens the game folder again. That says so and removes what it left (`.<number>-<number>.partial` and `.vicerpf-<number>.old` files,
packages the list does not name). `mod pack --out` keeps the archive it replaces as `<name>.vicerpf-pack-<number>.old`. If
it was stopped there, the next `mod pack` into that folder puts the archive back. The other `mod` commands leave that file
alone, and name it when its archive is missing. A file called `<name>.old` or `<name>.partial` is yours: no command writes
over it or deletes it.
When an archive is missing and its `.old` is there, vicerpf says so (an older version may have left it). The names and paths in `mods.json` are checked before a `mod` command uses them. When
one is not in the mods folder, the command stops with the error `"<path>" is not a path inside the mods folder,
so nothing was changed` (or `"<name>" is not the name of an installed mod, ...`), which names the file: correct
it there, then run `vicerpf mod redeploy`. One command at a time changes a mods folder (a lock on `vicerpf\lock`): another
waits up to a second, then says so and stops, and `mod list` then only reads.

Every change rebuilds the archives it touches (those of the mod installed, upgraded, removed or moved),
each from all installed mods' files for it, in load order, into the folder the loader reads, and deletes
the ones no longer needed; the other rebuilt archives stay as they are (installing a texture mod does not
write a 28 GB audio.rpf again). `mod redeploy` rebuilds them all, as does any change after a game update,
after `mod live` wrote into them, or when one is missing. Converted forms merge: two mods that change
different labels of a table, different textures of a dictionary or different sounds of an AWC both take
effect; where two change the same thing, or replace the same raw file, the later one wins, and `install`
and `list` name the entries more than one mod changes. When one entry gets both a whole-file replacement
and converted edits (png, json, xml, opus, wav), the mod order decides: converted edits from a later mod are
applied on top of the raw file; a raw file from a later mod replaces the entry and the earlier edits are
dropped. The conflict report says which. Two `.xml` files for one entry are an error, and so are two
`.glb` or `.swf` files, two `.json` files for one animation network or frame filter file, two
`.opus` or `.wav` files for one sound in one mod's folder (an old and a new `NNN_hash` name of one stream) and a
whole file for an archive together with files that go inside it. Uninstalling the last mod leaves nothing behind.

**Archives in levels.rpf.** `levels.rpf` is 76 GB and holds 2,050 smaller archives with the map's props, buildings and cars. For a mod that changes files
in one of them, `mod install` doesn't rebuild `levels.rpf`:

- It puts a copy of that one archive, with the mods' changes in it, in `script.rpf` as `vicerpf/addon/<its name>.rpf`. Half
  of these archives are under 11 MB. The biggest is 1.3 GB.
- Then it changes the one line in a list of `common.rpf` that names the game's own archive, so the game opens the copy.
  `levels.rpf` stays as it is.
- Two mods that change the same archive share one copy. When you uninstall one, the copy is built again with only the
  other's changes. When no mod changes it any more, the copy goes away.

Some changes still go into a copy of the whole `levels.rpf`, and `mod install` says so when that happens. That needs 76 GB of
free disk. It happens for:

- the 21 archives that no list in `common.rpf` names, and the 28 files that lie in `levels.rpf` itself
- an archive whose line a mod or a game update has changed, or that is named more than once
- a mod that replaces, removes or renames a whole archive, or names it by its hash
- two archives with the same file name in different folders

The other archives of the same mods still get their small copies.

`mod pack` always writes the whole `levels.rpf`, and so does `mod live --out` into a folder that is no mods folder. Mods that an
older vicerpf installed move to the small way at the next `mod install`, `mod uninstall` or `mod redeploy`. The 76 GB copy
is removed from the mods folder then, unless a mod still needs it. Don't use an older vicerpf on that mods folder
afterwards. If you did, run `mod redeploy` with this version.

`mod live` can write a saved file into a copy while the game runs. If you save the list in `common.rpf` that names the
copy, it asks you to start `mod live` again.

Tried in the game with larp: one prop, one building and one car. With VODKA: one prop, one sign and one car. Those were edited models. Added files
and edited map data in a copy were not tried.

Windows does not let vicerpf delete an archive that the game has open. The archive then stays, and the game still reads
it. The command warns you and names the file, and `mod list` names it until it is gone. Close the game and run
`mod redeploy`, or make any other change with `mod install`, `uninstall` or `order`. Each of them deletes it, but only
if it is still the same file: vicerpf keeps its size and write time in `mods.json`. If you put a file of your own there,
vicerpf leaves it alone, says so once and forgets about it.

If a mod goes into an archive and a file of your own is already there, vicerpf renames your file first, to `a.rpf.kept`,
or `a.rpf.kept-2` if that name is taken. The game does not read it under that name. The command warns you once with the
full path. Your file does not come back by itself: uninstall the mods that go into that archive, then rename it back.
If the change fails, your file gets its own name back. If it is stopped halfway, the next `mod` command on that mods folder does
that: `install`, `uninstall`, `order`, `redeploy`, `list` or `live`, and so does a window when it opens. After a stopped change, run `mod list` before you put
files in the mods folder. If you replace an archive that your mods use, vicerpf cannot tell, and the next change that
touches it writes over your file.

An archive that 0.9.9 or older left has no size and write time in the list. Only `mod redeploy`, or turning Live off,
deletes that one, so move the file out first if it is your own. The same goes if you go back to 0.9.8 or 0.9.9 for a change, because they drop them.

`mod check` reports unknown entries, converted files that would not go back (image size, unknown
labels, channels), raw files of another kind than the entry (PSIN, AWC, archive, text table), raw files
that do not read as the entry's format (a file for a nested archive has to open as an archive whose table
of contents passes `verify`'s checks, in the archives nested in it too; a file for a PSIN file, a text
table, a texture dictionary, a model or a sound has to read as one), PSO resources, clips, texture dictionaries and models with a part that lies across
two of the game's memory blocks (docs/FORMAT.md, "Memory map of a resource"; the game can crash on one), resources
whose physical block would change, every refusal of the writer (it runs the writer's checks on each
archive the mod touches, nested ones included, without copying them; a file cut short is one line), a
converted form of another kind than the entry's (it names the form the entry takes) and, with `--mods`,
a missing mod loader in that folder (without it the game doesn't use the rebuilt archives).
`diff --mods` writes the installed mods an update touches into the `--changelog` file too, each with what
to do (`mod check`, then `mod redeploy`).

**Patches.** Two mods that each give a whole `.xml` for one entry can't both win. A patch file changes part of
an entry instead, so two mods can each add to one list. Name it after the entry with `.patch.json`
(`data.rpf/data/ui/ui_content.rpf/map_scripted/screens/map_scripted_main.zmt.patch.json`). Patches apply in
load order, on top of what the mods before did:

```json
{
  "sha256": "26e54b41625b6f256d5c1b98c2096ad108a4c26bf2b0b81170977ed79b7a35f4",
  "patches": [
    { "xpath": "//Item[Name='SP_Index']/Children", "add": "<Item type=\"rage__fwuiGrid\">...</Item>" },
    { "xpath": "//Item[Name='TXT_Label']/Text", "set": "PROG_WEAPONS" }
  ]
}
```

- `xpath` works on the XML `convert` writes for PSIN files, PSO resources and RBF0 files, and on the game's
  own XML files. `add` puts the XML in each element found, last; in a PSO map whose keys are in order
  (the colour table's, by joaat) each item goes at its key's place, so two mods can each add keys. `replace` puts it in their
  place, `remove` takes them out, and `set` changes their text or, for a path that ends in `/@name`, an attribute. A PSO
  array's `n` follows the items in it.
- The order of a map's keys is that of their type: numbers and enums by value, 32-bit hashes by the hash (a name counts as
  its joaat), 64-bit hashes by the number their 16 digits make, lowest byte first. A key the map has already is refused, but
  where the map's own keys repeat, the new item goes after the equal ones. A map whose keys are not in order takes the item
  last. So does a map that the same patch file put in, and one whose items can not move one place on; `note:` with the file and the
  keys says so for the second. After an `add`, in this patch or a later mod's, pick items by key (`Item[Key='...']`), not by
  `[2]` or `[last()]`: they may be one place on, and the change would go to another item. A `set` with
  `expect` is refused when that item's value is another.
- The XPath is a subset: `/a/b`, `//b`, `*`, and on a step `[2]`, `[last()]`, `[@k]`, `[@k='v']`, `[k]` (has
  that child), `[k='v']` (that child's text) and `[text()='v']`. A name or value can be written as `convert`
  shows it with names, or with the hash it has without them (`_0x1234ABCD`).
- `{"offset": 64, "find": "01 00", "replace": "02 00"}` changes bytes of the entry, the same number of them, and
  `{"find": "...", "replace": "..."}` changes text that is in a text entry exactly once (or `count` times).
  `set` also takes `expect`: the value or text it has to find there first, in quotes even when it is a number.
- `sha256` is the entry's, as the patch was made against it. When the entry differs (after a game update, or
  under another mod's whole file), the install is refused and says both hashes. A byte or text patch needs
  it, and the refusal for a missing one gives this game's hash to copy. A path that finds nothing is
  refused too.

- A patch may still give the hex an earlier build showed for a value that is text now. A patch file that does that and
  also takes an item out of a list (`delete="1"`) or puts one in at its place (`new="1"`) is refused when a later path goes
  through that list, as it could hit the wrong item. It is also refused when that can't be ruled out: a later path with
  `//`, with a test in `[ ]` that is not a number, or to an element that holds the list. Write that value as text.
- In a value that points at text, `set` with 16 hex digits sets the reference and not a text. A null one is shown with
  `hex="1"`, which `set` keeps, so use `replace` with the whole element to give it a text.

Example: a car mod adds its own line to the list of car files in `vehiclecontent.zmt`. Name the patch after that
entry, with `.patch.json` on the end. In the list, write the path to the car file without its `.zmt`:

```json
{
  "patches": [
    { "xpath": "/*/_0xBDA5F9F5", "add": "<Item>vrcar1/vehicleinfo</Item>" }
  ]
}
```

A second car mod does the same with its own path. `mod install` puts both lines in the list, after the game's own.
Remove one mod and the other's line stays. A list changed like this has not been tried in the game yet.

**What the game read.** `vicerpf mod reads <game folder>` reads the mod loader's log in the mods folder
after the game ran. It lists, for each rebuilt archive, how many entries the game read and which of them
mods changed. `--dstorage <file>` adds VIctory's DirectStorage request log (`--set
VICTORY_DSTORAGE_LOG=<file>`). For a rebuilt texture store, it says which textures mods added or replaced
were read, at which bytes, by name when a mod's file names them:

```
data/ttdb/ui/ttdb_ui.ttpf: 203 reads, 192 textures read, 4 of them changed by mods
  changed (added), read: vr_added_tile (03b3d899f5b51445) at 0x325f9200..0x325f9b00, 1 requests: 0x325f9200+0x864
  changed (replaced), read: filter_story (101c585e0968ce4a) at 0x325f8a00..0x325f8d00, 5 requests: ...
```

## Verify

`vicerpf verify <store>.ttpf` checks a texture store's tables as the game reads them (docs/FORMAT.md,
"Texture stores") and that every texture vicerpf reads starts and ends on a chunk; all 57 stores of the
package pass, as did the stores `mod pack` wrote in testing. With `--data` or `--deep` it also reads every one
of those textures, so a damaged chunk is reported.

`vicerpf verify <archive or folder>` reports, one line each: archives that do not open, signatures (TOC
chunk 6) that do not verify under the executable's RSA key (the game's own check: docs/FORMAT.md,
"Signature"; an archive vicerpf wrote cannot pass it, so for an archive whose table is in the clear this
is a note, printed and counted apart from the problems), entries outside their
archive or overlapping another, entries whose type says they are an archive but that don't start as one,
resources the game could not place in memory (it replays how the game
fills a resource's memory blocks from its chunks: docs/FORMAT.md, "Memory map of a resource"), named
entries whose joaat column disagrees, with `--data` entries that do not decode to their size (zlib's
Adler-32 covers compressed contents), and with `--deep` also entries of a kind vicerpf reads that do not
read as it (text tables, PSIN files and PSO resources, RBF0 files, a texture dictionary's header and
texture table, an AWC file's header and pages, a model's header, every value of a clip or an animation dictionary, every entry of a frame filter, every joint limit, every command of a compute graph and its constants, every row of a motion matcher or a small table, every item of the audio settings, every rig, every script object, every polygon, link and object of a navmesh, every piece of a fragment), each with the reason `convert` would
give, and PSO resources, clips, texture dictionaries and models with a part that lies across two of the game's memory blocks. `--deep` takes about three and a half times as long as `--data` (table below), so it is not part
of `--data`; `mod check` and `mod pack` read every entry they write that way. It exits with 1 if there is a problem; notes alone leave it at 0,
so the exit status tells a rebuilt archive that is in order from one that is not. The whole 1.0.2.1 package (1,255,039
entries) checks in 1.7 s without `--data` and has no problem; an archive written by vicerpf 0.2.1
or older with a changed resource is reported (`the game cannot place this resource`), which is the form
that stopped the game.

**The game's stops met in testing.** Every time the game stopped while rebuilt archives were tried
(launches of 2026-12-01 to 2026-12-02 under VIctory; `image+` is an offset in the game's executable as
VIctory maps it), its cause where it is known, and what reports it now (this build's output on the files
kept from those runs):

| When | What the game did | Cause | What reports it |
|---|---|---|---|
| 2026-12-01 13:29 | stopped in System Init, one second in, on an assertion (`int3` at image+0x1CE6E13) | a rebuilt `common.rpf` opened with the game's archive signature check on: the loader of that run did not yet switch it off (its log has no `archive signature check off` line) | `mod check <game> <mod> --mods <folder>`: `warning: the mod loader (vicerpf_mods.dll) is not in <folder>: without it the game stops on a rebuilt archive (its signature no longer matches)`; `verify` of the rebuilt archive: `note: signature does not match (TOC in the clear: an archive vicerpf wrote, which the game loads only with the mod loader's signature switch)` |
| 2026-12-02 08:24 and 08:44 | stopped in the texture dictionary's place function: its pointer fix-up stopped on a field read 16 bytes too far in, and VIctory logged `dstorage: request failed: zlib` (docs/FORMAT.md, Memory map of a resource) | resources written by vicerpf 0.2.1 or older, which stored them as files: the game reads a resource's chunks from 16 bytes into the entry | `verify` of such an archive: `the game cannot place this resource: its chunks start 0 bytes into the entry, and the game reads them from 16`, `1 problems`, exit 1; the same archive written by this build: `0 problems, 1 notes` (the signature note), exit 0 |
| 2026-12-01 13:00 and 13:03 | two assertions (`int3` at image+0x4DCBC9D) | not known: VIctory's logs of that day are no longer kept, and no file of that hour says what the game had loaded | nothing: no check claims to catch it |

The launches after these (the third, fourth and fifth, on archives rebuilt by this writer) logged no
exception and no failed request.

## Performance

On the whole Xbox Series 1.0.2.1 package (22 archives, 4,373 with the nested ones, 1,255,039 entries;
209 GB), Windows 11, NVMe drive, files in the OS cache:

| Command | Time |
|---|---|
| `verify` (every table, signature and entry location) | 1.7 s |
| `verify --data` (decode every entry) | 2 min 28 s, 0 problems |
| `verify --deep` (decode every entry and read those vicerpf reads) | 8 min 58 s, 0 problems (measured before it read clips) |
| `find` without an index / with one | 1.7 s / 0.7 s |
| `index` | 2.4 s |
| `extract common.rpf` (418 entries) | 0.6 s |
| `names build` (reads every entry up to 32 MB, then tries names made from the known ones) | about 9 min |
| `refs build` (every entry up to 64 MB: 59.8 million references, an 853 MB index) | 2 min 47 s |
| `refs picador` (168 entries that mention it) | 0.7 s |
| `refs` of a model's path (picador.zft: what it uses, and its shaders' 22 textures) | 0.9 s |
| `search build` (every entry up to 64 MB but models and collision: a 1,074 MB index) | 1 min 24 s |
| `search picador` (329 entries) | 0.4 s |

Archive files are memory-mapped once and read in parallel (rayon).

## Installers and updates

Besides the zips, `packaging/` makes an installer for each system: `vicerpf.nsi` (an NSIS setup for Windows that
installs for you alone, without admin rights, into `%LOCALAPPDATA%\Programs\vicerpf`, puts it on your PATH and in
Apps & features, and whose uninstaller takes all of that back out), `deb.sh` (a .deb, `/usr/bin/vicerpf`),
`appimage.sh` (an AppImage) and `dmg.sh` (a .dmg to copy vicerpf out of). The `installers` workflow builds each one
on a fresh GitHub runner, installs it, runs `vicerpf --version`, removes it and checks it is gone.

`vicerpf update` asks GitHub whether a newer release is out. Nothing does that unless you run it. When there is
one, it says so with a link to what changed, and asks before it downloads the release's archive for your computer,
checked against the release's SHA256SUMS, into the current folder (`--out` elsewhere, `--yes` without asking). It
never replaces the program that is running: you unpack the archive where the old one was.

## Testing

`cargo test --release --workspace --exclude vicerpf-py` runs without game files: hashes, chunk formats, the
cipher (tables built from standard AES-256 for a made-up key, checked against the `aes` crate),
archives written from nothing and read back, and 20,000 damaged tables that must fail cleanly.
`fuzz/` holds a cargo-fuzz target for the table parser (`cargo +nightly fuzz run toc`). With
`VICERPF_GAME_DIR` set, tests also read the real package (`-- --ignored` decodes a sample of every
archive). The ignored tests also repack 4,041 entries of every storage form from their own contents and
check that each comes out with the game's table format, chunk sizes, lead bytes and location words, and
that every chunk descriptor of the 22 archives re-encodes exactly
(`the_games_entries_come_out_as_they_went_in`); and they serialize every table of the package with no
change and with one entry replaced, comparing every array and block of the 1,926 archives that have
array columns (`the_games_arrays_come_out_as_they_went_in`).

Every texture of the package converts as `convert` writes it. `every_store_texture_converts` (run in parts with
`VICERPF_STORES=<part of a path>`) takes the 57 texture stores: 356,415 PNG and 699 DDS, 1 not read (a store array
laid out in a way vicerpf does not know), none failed. `every_dictionary_texture_converts` (`VICERPF_ARCHIVES=` for
parts) takes the 2,612 dictionaries of 4,373 archives: 6,557 PNG and 173 DDS, 8 volumes not read, none failed.
Both as of 2026-12-17.

## Limits

- Tested on Xbox Series 1.0.2.1, and PS5 01.002.001 for reading: archives (`ls`, `cat`, `extract`, `verify`;
  give the PS5's `eboot.bin` with `--exe`) and textures (`convert`, dictionaries and stores). No address in the
  executable is fixed (keys, tables and IVs are found by their shape), so later builds should open too. PS5
  dictionary textures in 64 KiB tiles (tile mode 9) are untried, vicerpf does not write PS5 texture stores, and
  mods for PS5 are not tried.
- Platforms: what may differ on PC or PS5 (the executable's name and container, how its keys are found, the
  extension letter, texture tiling and format codes, and the texture stores' magic, tile modes and level
  counts) is kept in one place (`vicerpf_core::platform`): a second platform is one more value there, and
  tests with a made-up one show that the value is what is read (an executable of another container, a store
  of another magic, its letter, extensions and keys). They do not decode, lay out or write a texture of that
  platform: the store's chunk layout and the texture code are Xbox's, so a platform that lays those out
  otherwise needs code beside its value. Xbox Series and PS5 are filled in; no PC file has been seen. An executable or archive of another
  platform is refused with what was found; docs/FORMAT.md "Platforms" says what the Xbox executable shows
  of the others.
- The game accepts written archives only with its signature check off (the mod loader does this).
- Only zlib and stored chunks; other codecs (if any turn up) are reported, not decoded.
- Writing refuses: an archive with a table column vicerpf does not know (none in 1.0.2.1: the array
  columns of 1,926 archives, the map metadata archives' among them, are carried; docs/FORMAT.md,
  "Array columns"; a rebuilt map metadata archive loaded in the sixth launch); a replacement of a resource that has a physical block
  with contents of another length (unless it is a resource file with its header, RSC8 or `VRES`) or one that is not a nonzero multiple of 16 bytes; an added entry of a type whose entries in that archive are all
  resources, unless it is an RSC8 or `VRES` file; an RSC8 or `VRES` file for an entry that is stored as an ordinary
  file; a file over 64 KiB under a format-4 table; a replacement of a raw deflate entry that does not
  deflate smaller. `mod check` shows these before anything is written.
- An edited text table is padded to a multiple of 64 KiB and must stay under 32 MiB.
- Texture stores: textures of one slice only (arrays, cube maps and volumes convert out, but are not
  replaced), replaced by PNG or DDS of their own size, or of a size the store has a texture of (above);
  replacing a pixel texture in 64 KiB tiles, read since 0.5.0, is not tested yet; a store must stay
  under 4 GiB (the game reads its offsets in 32 bits), hold at most 65,535 textures and keep a virtual
  space under 8 GiB; `mod check` reports these. Its replaced chunks are zlib, not BCPack, which
  vicerpf cannot encode; the game's request builder takes zlib chunks for any texture (918,223 of the
  package's 1,026,833 chunks are zlib); a store written by vicerpf was drawn in the sixth launch.
- PSIN and PSO resources: values change, references do not (a reference to a text is shown as the text, and that
  can change to any length); items can be added to an array or a
  map, anywhere in it (a map file's entities: copy the last `<Item>`, edit it, set `n`), but not in a
  PSIN file of the older form. An item is taken out when its `<Item>` gets `delete="1"` (not the root, nor
  anything inside an item the same XML adds: both are refused with the line). When the same XML adds an item, one of its
  shape has to stay in the array to copy. Two arrays that share their items need the same ones deleted in both.
  Where they share only some, nothing can be deleted from them. An item is also refused when something else that the
  XML shows points at it or at one after it (a reference shown as hex is not checked). The later
  items move down in place and the count goes down, so the entry keeps its size (a value that points at
  items by their number is not renumbered; a map file's high-detail entities are pointed at only from
  their low-detail parents in other files). An empty array gets none. A new item copies what the item
  it copies points at (its structs, arrays, maps and hash maps). New pairs for a hash map go in as `<Item new="1" key="...">`, but not in an item that is itself new. An array
  shown as hex stays shared. An item put in before the end moves the later ones, so a value that
  points at them by index (a parent index) must be renumbered by hand; an item marked `new="1"` goes
  in at its place, others at the end. An
  added entity was drawn in the sixth launch (one of a building, under a low-detail parent, was not
  seen). Also
  some member types show as hex (in the older PSIN form also the vectors the game gives no type).
  Text tables gain labels only up to 7/8 of their map.
- RBF0: the binary text of the 30 float arrays (an element with a `content` attribute) is shown as
  hex, its element type is not read; a comment token and an element with words other than 0 after its
  name are refused (none in the game's files).
- A ped's parts are joined to
  the ped's skeleton only with `--join` and `--skeleton`, which you name. A joined
  ped's colours are stand-ins: clothes come out in their texture set's base colour, not in the
  colours the game composes for them, and skin in one of the tones a kit lists, by file order where
  the part's normal map does not pick one, so head, hands and feet can differ. A head that no kit
  lists and whose shaders name no texture (the player's, a cutscene head that names none of its
  own) and a child's skin stay plain.
- `verify` does not check the per-entry trailer digest (column 0xB6F5BDB2C66DA2E9, MurmurHash3 of the
  stored bytes, see Columns in FORMAT.md), and the game does not check it either: its column hash is nowhere in the executable, and the game used
  a rebuilt entry that has no digest (the writer leaves it out for new contents). The signature covers it.
