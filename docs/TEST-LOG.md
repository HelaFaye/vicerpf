# Test log

Every run of a vicerpf mod in the game, in the order it was written down. The short list is
[Tested in the game](wiki/tested-in-game.md).

In the game so far (Xbox Series 1.0.2.1 under VIctory): on 2026-12-01 a rebuilt archive with one changed
ordinary file (`data\version.txt`) loaded. On 2026-12-02 two launches crashed on resources written by the
old writer (up to 0.2.1, which stored them as files); a later launch that day ran for about 13 minutes on a rebuilt data.rpf,
audio.rpf (28.5 GB) and textures.rpf, made by two installed mods and one `mod live` pack, with ViceHook
loaded as well, and was closed normally. VIctory's request log (`--set VICTORY_DSTORAGE_LOG=<file>`)
shows 813,549 DirectStorage requests, none failed. The archives were written by the writer as it is now
but for one thing: a label that two mods changed still had the losing text in the table, with nothing
pointing at it (a later edit of a label now replaces an earlier one). What that run showed, and what it
did not:

- Text table (JSON): the game read the rebuilt `global` of american_final.rpf (one zlib chunk, 1,435,717
  stored bytes for 3,932,160), and a scan of the emulator process's memory found the mods' edited texts
  in the decompressed string page. No edited label was seen on screen.
- PSIN (XML): the game read the rebuilt `main_colortable.zmt` whole, and the scan found its edited
  bytes in memory.
- Textures (PNG): the game read three rebuilt texture dictionaries stored in uncompressed chunks by
  `mod live`, their pixels unchanged until the live edit.
- Live edit: the PNGs of two pause menu dictionaries were painted while the game ran, and `mod live`
  wrote both into the open archive. When the menu was opened again the game read pausemenu_textures.ztd
  again (its three chunk requests, 74 seconds after the first read and 27 seconds after the edit) and
  drew the painted icons of the menu's first page, without a restart. The other one,
  pausemenu_map.ztd, was read once, after the edit, and the map screen still showed its filter icons
  unpainted: the game draws those icons from a texture store, `data\ttdb\ui\ttdb_ui.ttpf`, not from that
  dictionary (texture stores, in REFERENCE.md).
- Two mods: both were installed together, the install named the text table both change and said that
  the later mod wins where they change the same label, and the scan found the texts of both. Which text
  the shared label has in the game was not read back there (the rebuilt table decodes to the later
  mod's). After `mod uninstall` of both, and with the `mod live` pack's archive and the loader taken out
  by hand, the mods folder listed as before (names and sizes).
- Not shown: the replaced sound and the replaced loading spinner texture, which the game did not ask
  for in that session (its requests fell in 383 other sound packs of the rebuilt audio.rpf, 324 of them
  read whole, none failed); and a texture
  stored in zlib chunks by `mod pack`, since the textures drawn were `mod live`'s.

A fourth launch that day (16:52 to 17:05) ran on a data.rpf, audio.rpf and textures.rpf rebuilt by
`mod install` of two mods (labels of the text table, one of them changed by both; the colour table; two
pause menu dictionaries, 110 textures stored in zlib chunks; one sound). The screen was locked, so no key
reached the game and it stayed on its start screen until it was closed: 9,767 DirectStorage requests,
none failed. On that screen the game had read the rebuilt `global` (one zlib chunk, 1,435,708 stored
bytes for 3,932,160) and the rebuilt colour table whole. A scan of the process found the label texts of
both mods in the string page, with the later mod's text for the label both change and not the earlier
mod's, and the edited colours inside the game's own colour table, between its other groups and not behind
the file's header: the PSIN file was parsed, not only read. The textures and the sound were not asked for
on that screen, and no edited label was on screen. `mod uninstall` of both mods then removed everything
vicerpf had put into the mods folder: its listing (names, sizes, times) was the one taken before.

A fifth launch (2026-12-02 23:01 to 23:12) ran on a data.rpf, audio.rpf and textures.rpf (459 MB,
27,221 MB and 184 MB) rebuilt by `mod install` of two mods (three and two labels of the text table as
JSON, one label changed by both; the colour table as XML; 110 PNGs of two pause menu dictionaries; one
sound as Ogg Opus): 132,873 DirectStorage requests, none failed. What it showed:

- Text table (JSON), on screen: the pause menu showed two edited labels, among them the label both mods
  change, with the later mod's text.
- Textures (PNG), on screen: every icon of the pause menu carried the square painted into its PNG, from
  the pack `mod install` made (zlib chunks; the dictionary's three chunks were requested when the menu
  opened).
- PSIN (XML): the game read the rebuilt colour table whole (37,888 of 37,888 stored bytes), and a scan of
  the process found its four edited values in memory.
- The map's filter icons stayed unpainted there too: the game draws them from the store (above), and
  `mod` takes a store's textures since then (texture stores, in REFERENCE.md).
- `mod uninstall` of both mods left the mods folder as it was (the same names, sizes and times).
- Not shown in the game: a replaced sound (the sound chosen is in one of the 4 of the 231 packs of
  `sfx/core.resident.rpf` that the game does not read at start), a texture made from a DDS, an edit of a
  texture store, an edit of an RBF0 layout, and a mod made in the desktop window (all but the layout
  shown in the sixth launch, below).

A sixth launch (2026-12-11 08:32 to 08:45) ran VIctory from a home of its own (`VICTORY_HOME`: its own
mods folder, a copy of a test save) with the mod loader from the v0.3.0 release zip, on a data.rpf,
levels.rpf (76 GB), textures.rpf, audio.rpf and `data\ttdb\ui\ttdb_ui.ttpf` rebuilt by `mod install` of six
mods: 23 labels of the text table (JSON); two pause menu icons as DDS; 60 textures of the texture store
(PNG); the pause menu's music, its 8 channels replaced by tones (Ogg Opus); a map file
(`ss_07_hd_11_104_154.zmap` of suburbs_south's `ss_metadata.rpf`) with four entities added, copies 25 m
above originals with IDs of their own; and a mod made through the desktop window's server (two icons
staged as PNGs and built with its Build, driven over its HTTP API rather than by hand): 443,973
DirectStorage requests, none failed, and no error in VIctory's log. What it showed:

- Map file (XML, items added), on screen: a copy of a portable cabin stood on the elevated metro track,
  25 m above the original, which stood on the ground below it. The game read the map file from the rebuilt
  map metadata archive (one request of its 11,820 stored bytes, 2,434 requests in that archive). The copy
  of a building (`ss_07_boatyard`, whose entity has a low-detail parent) was not seen; the camera could not
  be turned towards it, so whether it was drawn is not known.
- Texture store (PNG), on screen: every filter icon of the map screen carried the square painted into its
  PNG (2,384 requests on the rebuilt store).
- DDS, on screen: the pause menu's map icon was the DDS given.
- The window's mod, on screen: the pause menu's settings icon was the PNG staged in the window's server.
  Its icon and the DDS one are in the same dictionary: the two mods' edits merged.
- Text table (JSON), on screen: the labels of the pause menu and of the map screen's tabs.
- Sound: the game read the replaced music stream while the pause menu was open (33 requests, 16.8 MB of
  its 64.3 MB) and logged no decoder error; the tones were not heard, as VIctory's sound recorder
  (`VICTORY_AUDIO_CAPTURE`) is only in a build with its `diagnostics` feature.
- `mod uninstall` of all six left the mods folder as it was (the same names, sizes and times).
- Not shown in the game: an edit of an RBF0 layout.

A seventh launch (2026-12-16, VIctory-NVIDIA 14:46 to 14:50, larp 15:01 to 15:08) ran each layer from a home of its own
with a copy of a test save, the mod loader from the v0.3.4 release zip, and `data\ttdb\ui\ttdb_ui.ttpf` rebuilt by
`mod install` of one mod that adds two textures the store does not have (`index_help` and `index_photomode`, 128 x
128 PNGs painted green). What it showed:

- Under both layers the loader served the rebuilt store, the game read its new head (the table and the index with
  the two added textures in hash order), went into the world and opened the pause menu. Under VIctory the game made
  164 DirectStorage requests on the rebuilt store, none failed: its other textures still read through the rewritten
  index.
- Not shown: an added texture on screen. The pause menu draws those two icons from its dictionary
  (`pausemenu_textures.ztd`) and never asks the store for them, so the green ones did not appear and no request fell
  in the added bytes. A UI asks a store for a texture its flow declares as a tiled texture resource; the textures
  added that way to a phone screen drew in the game, as the change's author reported (texture stores, in REFERENCE.md).

An eighth launch (2026-12-16, VIctory-NVIDIA 16:28 to 16:32, larp 16:32 to 16:38) did the same as a player of 0.4.0
would: `vicerpf mod loader --yes` put the loader into an empty mods folder from its own release (vicerpf-modloader
v0.1.0, SHA-256 `0d09b392...0310ea69`, checked by vicerpf), and `mod install` took the same mod as a zip. The store it
built is byte for byte the seventh launch's. Under both layers that loader served the store and the game read it
(VIctory: 164 DirectStorage requests, none failed).

A ninth launch (2026-12-16, VIctory-NVIDIA 17:50, 18:08, 18:53 and 19:19, larp 18:13 and 19:25) ran one mod: five
filter icons of `ttdb_ui.ttpf` given as 256 x 256 PNGs (the store's are 128 x 128), `vr_added_tile`, a 512 x 1024
texture the store does not have, named in place of `TILE_LRG_P_WEAPONS` by the map screen's layout and its flow
(`map_scripted/screens` and `map_scripted/flow/map_scripted_main.zmt`, edited as XML), and the pause menu's labels
in `global` "translated" through `lang export` and `lang import` of a PO file. What it showed:

- Resized textures, on screen: the map screen's filter column drew the 256 x 256 icons, under VIctory with their
  frame and the corner the 128 x 128 ones cannot hold.
- An added texture, on screen: the Progress tab's Weapons tile was the added texture's yellow and black stripes,
  under VIctory and under larp.
- PO file, on screen: the pause menu and the map's tab showed the translated labels ("[PO] Karte", "[PO] Spiel",
  ...) under both layers.
- Under VIctory, 195 DirectStorage requests on the rebuilt store, none failed.

A tenth launch (2026-12-16, VIctory-NVIDIA 20:03 without mods and 20:06 with one, larp 20:11) checked sounds from
WAV. The mod put a 44.1 kHz WAV in place of each of the 8 stems of the pause music (pack `02d70d891ec849a9` in
`sfx/core.streams.rpf`). Each WAV is a steady tone at its own pitch (571 Hz to 2714 Hz), at the same RMS as the stem
it replaces. `mod install` turned them into Opus at 48 kHz. VIctory's diagnostics build recorded what the game played
in both of its runs. What it showed:

- The tones play: 55 seconds of the pause menu hold all of them, in the game's own mix.
- At the right loudness: the gain the game gave each tone, applied to the original stems, predicts the music in
  the run without mods within 3% from 10 s to 35 s into the pause (0.00126 against 0.00123, 0.00408 against
  0.00403). Before that the game fades the music in, and after it fades it out. The game sets each stem's level
  itself (from about 0.08 for the first stem to 0.01 for the last), so a stem's own loudness is kept and the game's
  mix is left as it was.
- Under larp the loader served the rebuilt `audio.rpf` (561 opens, none failed), and the game reached the world.
  larp does not record its sound.

An eleventh launch (2026-12-16 and 17, VIctory-NVIDIA's diagnostics build 20:56 to 21:10, larp LARPTIMES) rechecked
the seventh to tenth launches the stricter way: every check a test, against a control run, twice. Four mods
went in together: the ninth launch's (five filter icons of `ttdb_ui.ttpf` at 256 x 256, `vr_added_tile` and
`vr_added_arrow` added to the store and named by the map screen's layout and flow, the pause menu's labels
translated through a PO file), two patch mods that each add an item to the Brief tab's index list
(`map_scripted_main.zmt.patch.json`, on top of the first mod's whole XML of that file), and the tenth
launch's tones. The control runs had the same loader, ViceHook and steps, and no vicerpf mod. How it ran:

- The menus were walked by state, not by a timer. After each key, a picture of the window (PrintWindow) is
  read for the state it should lead to: the pause list, then the Map, Brief and Progress tabs (the pink
  label in the header). The next key waits for that state, and a key is sent again (up to 3 times) when
  the state doesn't come within 15 s. Under VIctory the keys go through its keys file; under larp, as pad
  presses through ViceHook's control pipe (`pad`, ViceHook main at 7f1000d, built for this).
- Three pictures of each state were checked by `check.py` (in the launch folder), each against a line:
  the share of the icons' magenta and green in the Map tab's filter column; the share of near-black there
  (the selected filter's icon is drawn as a black silhouette, a whole square for the mod's opaque icon);
  the share of the added tile's yellow on the Progress tab; the width of the header's second label ("[PO]
  KARTE" against "MAP"); and the rows of text under the Brief tab's four. A check passes when every
  picture of the mod run is past its line and no picture of the control run is.
- The game's reads: `mod reads --dstorage` mapped VIctory's DirectStorage requests onto the rebuilt store's
  textures and the loader's reads onto the rebuilt archives' entries. A check needs a read of the bytes a
  mod changed.
- The sound: from the mod run's recording, the gain the game gave each tone; those gains on the original
  stems predict the control run's music, which must hold that prediction at 1 +- 10% times in each 5 s
  from 10 s to 35 s after the music starts (`sound_check.py`).

Under VIctory, both pairs (control and mod at 20:56 and 20:59, then 21:03 and 21:06) passed everything:

- Resized textures, on screen: icons 0.0162 against 0.0000 (line 0.002), selected icon 0.0388 against 0.0013
  (line 0.01). The game read the new bytes of `filter_story` and `filter_vehicles`.
- An added texture, on screen: the tile's yellow 0.1064 against 0.0001 (line 0.03). The game read
  `vr_added_tile` and `vr_added_arrow`, both added.
- PO file, on screen: the label 0.0605 of the window's width against 0.0216 (line 0.045). The game read the
  rebuilt `global` of american_final.rpf.
- Patch mods, on screen: two rows ("Weapons", then "Vehicles") under the game's four, against none. The game
  read the rebuilt `map_scripted_main.zmt`.
- Sound from a WAV, at the right loudness: the control held the predicted music at 1.069 to 1.082 times in
  the first pair and 1.075 to 1.088 in the second. The game read the rebuilt pack.

Changes to checks, with the reason: the selected-icon line (0.01) was set from the first control run
(0.0013) and the ninth launch (about 0.038) before the mod runs. The rows check counted a row's one-pixel
divider as a row (3 for 2 items) and now counts only bands as tall as text. The sound check first compared
each window's RMS and failed the window where the tabs change, whose own sounds (0.0137 against 0.0012 of
music) are in the recording; it now takes the level of the predicted music in the recording, which other
sounds don't move.

Under larp (started with LARP_SAFE_MODE=0 and LARP_CONTROLS=pad), a first series at 01:30 to 01:55 on the
17th:

- The first control run never reached the pause menu: 5 tries, and larp read none of the presses. The other
  three runs walked every state.
- On screen, mod against control: selected icon 0.0377 against 0.0000, the tile's yellow 0.1052 against
  0.0001, the label 0.0599 against 0.0214, two rows against none. Each past its line.
- The icons check reads 0 in both runs. Under larp the Map tab's filter column shows only its first two
  rows, in the control run as in the mod run: the map behind it has not loaded, and the rows the check
  measures (the unselected icons) are not drawn. The resized `filter_story` is drawn: the selected row is
  the mod's whole black square where the control has the book. So V1 stands on the selected-icon check
  under larp, and the icons check is left out there, not given another line.
- The read maps said the mod runs read none of the changed entries, which the screen contradicts. The
  loader logged reads made through ReadFile, and larp's DirectStorage reads with NtReadFile, which ReadFile
  is built on. vicerpf-modloader 8a88cd2 hooks NtReadFile instead (its harness checks a read of each kind is
  logged once), and the larp series was run again with it:

Second larp series, with vicerpf-modloader 8a88cd2 (04:05 to 04:48 on the 17th; run one at a time after the
first try's queue was stopped for low memory during mod-1 at 04:15, which also ended larp:
its log runs normally to the stop, with no error): all four runs walked every state. On screen, both pairs: selected
icon 0.0377 against 0.0000, tile 0.1052 against 0.0001, label 0.0599 against 0.0214, two rows against none.
The reads still showed none of the changed entries: the loader logged 612 reads of the rebuilt data.rpf, the
same as before. larp's DirectStorage reads through a handle of its own for each read, made with ReOpenFile from
the one the title opened, and the loader knew only the title's. vicerpf-modloader 771d501 hooks ReOpenFile and
counts a reopened handle as its file's (its harness checks a read through one is logged), and a third series
runs with it:

Third larp series, with vicerpf-modloader 771d501 (05:55 to 06:19 on the 17th, one run at a time): all four
runs walked every state on the first key. On screen, both pairs: selected icon 0.0377 against 0.0000, tile
0.1052 against 0.0001, label 0.0599 against 0.0214, two rows against none. This time the read maps show what the
screen shows, in both mod runs: larp read the replaced `filter_story` (2 requests in its new chunk) and the added
`vr_added_tile` and `vr_added_arrow` (1 request each) of the rebuilt `ttdb_ui.ttpf`, both `map_scripted_main.zmt`
and `global` of the rebuilt data.rpf, and the tone pack of the rebuilt audio.rpf. The control runs had no vicerpf
mod. So P9, V1 (by the selected icon) and V2 pass under larp too, twice, with the new bytes read.

Change to the picture taking, before the second larp series: run.ps1 took the window from the process's
MainWindowHandle, which can be ViceHook's overlay while the overlay shows anything. It now takes the largest visible window of the process that is not of class ViceHookOverlay. The
first series' pictures show the game's menus, so they were not affected.

A twelfth launch (2026-12-17, VIctory-NVIDIA's diagnostics build 09:33 to 10:02, larp 10:01 to 10:12) checked
other tools' packages, a sound added to a pack, and ragetools' or_loader.dll beside vicerpf's loader. The mods,
installed in this order: the store textures of the eleventh launch (vicerpf), the map screen's layout and flow as
an LML `install.xml` package, the pause menu's labels as a ragetools `openrage-mod/1` package (`archive_patches`,
the rebuilt `global.zldbmt`), the two patch mods, and a tone added as a new sound
(`new_vicerpf_test_tone.wav`) to a sound pack. Control runs had the same loader and steps and no mod. `mod install`
took both packages as vicerpf mods, and the patch mods went on top of the LML package's whole file.

- Under VIctory both pairs (09:33 and 09:41, then 09:45 and 09:48) passed every picture check: selected icon
  0.0390 against 0.0014, the tile's yellow 0.1063 against 0.0002, the label 0.0606 against 0.0216 (the
  openrage-mod/1 package), two rows against none (the LML package's layout with both patches on it). The game read
  the changed `map_scripted_main.zmt` (flow and screens), `global.zldbmt` and the store's changed textures.
- The added sound was not shown to load: the game did not read its pack in any mod run. The first mod run had
  it in `hud.awc` of `core.resident.rpf`, which that run did not read at all (`mod reads --all`); the run
  was made again with it in `vehicle.speed.wind.awc` instead, which an earlier run read when unchanged, and
  the game read 229 other banks of `core.resident.rpf` but not that one. Why is not known yet.
- Under larp the pause menu never opened in two tries of the first control run: larp read the pad (13 XInput
  reads a press) and the game was in the world, drawn in the window's top-left corner. The larp half was stopped
  there, to be run again.
- or_loader.dll (ragetools' v0.2.0 release, its SHA-256 checked) in VIctory's mods folder beside
  vicerpf_mods.dll, with one mod of its own in the game folder's `mods` (made for the run and removed after),
  and vicerpf's mods without the labels package: the game started each time and vicerpf's loader logged
  or_loader beside it. In the first run (09:52) or_loader's mod held only the labels inside
  `american_final.rpf`, which or_loader does not serve (it serves files the game opens by path), so the label
  stayed English. Changed after that failure, with the reason: its mod also got `common:/data/version.txt`
  with the version marked `-orloader`, a file the game opens by path. In the next two runs (09:56, 09:58)
  or_loader served it (`SERVE common:/data/version.txt`, 337 bytes read) and vicerpf's checks passed (selected
  icon 0.0390, tile 0.1063, two rows, each against the control runs): both loaders' mods loaded.

The thirteenth to fifteenth launches (2026-12-17, VIctory-NVIDIA's diagnostics build and larp, each run a fresh
start from a copy of the 2026-12-13 save, larp with `LARP_SAFE_MODE=0`, the mod loader built at vicerpf-modloader
771d501) checked a write in place, a text table added and one deleted, and a sound added to a bank. Control runs
had the same loader and steps and no mod.

- Labels written in place (17 pause menu texts as W strings of the same length, so `data.rpf` keeps its size
  and its signature): in all four runs (VIctory 12:28 and 14:31, larp 15:00 and 16:25) the loader logged
  `signature check left on`, the game read the changed `global.zldbmt`, and the map tab read WWW. The tab's
  label measured 0.0244 under VIctory and 0.0243 under larp, against 0.0216 for MAP in the control runs.
- A text table added (`vicerpf_test.zldbmt` in `american_final.rpf`, the same W labels, named in
  `textdatabases.zmt`; `global` not changed): in all four runs (VIctory 14:41 and 14:44, larp 16:13 and 16:20)
  the game read `textdatabases.zmt` and then the new table, and the map tab read WWW, the same measures as
  above. So the game took the label from the added table.
- A text table deleted (`global.zldbmt` taken out of `american_final.rpf`): under VIctory (12:46 and 14:46) the
  pause list kept its icons and lost its text (no bright pixels where the rows' text is, against 0.0377 in the
  control run), and the walk stopped there. Under larp the same held in three runs (18:00 here, and 18:03 and
  18:09 on a second PC with the same layer and save copies): no text against 0.0397 and 0.0290 in its controls.
- A sound added to a bank. A bank the audio metadata lists (`core.metadata.rpf/85428c98e5b4a8a6`) is loaded
  whole at the size the metadata gives. With its records changed to the new size, the game read the changed
  table and then hung while loading (12:31, stopped after 10 minutes); with them unchanged, it skipped the bank.
  So vicerpf refuses a size change to a listed bank. A streamed bank is not listed: `draw_bridge.awc` of
  `core.script.rpf`, with a tick added as a new sound, was read in all four runs (VIctory 15:52 and 15:55,
  larp 15:59 and 16:05), and every run walked the menus to the end. An earlier pair used `10a.awc` of
  `core.dispatch.dispatch_central.rpf`, which neither run read: the dispatch banks are picked per run. Whether
  the added sound plays was not checked: the game plays a sound only where its sound metadata names it.
- An extra archive named in the language change set (`data/lang/vicerpf_extra.rpf`) was not opened (12:43),
  while the changed change set was read: that change set most likely mounts only the archive of the language
  the game is set to.
- Changed after failures, with the reason. `state.py`, which reads the menu state from the window's picture,
  never saw larp's pause menu (the twelfth launch, and the fourteenth's larp control-1 and V5 run): larp draws
  the game inside a black border (2,917 x 1,641 in a 3,712 x 2,051 window), and the checks' boxes were placed
  on the whole window. Both scripts now crop to what the game drew. Two checks were added: the map tab's label
  width (WWW against MAP) and the pause rows' text.
- The twelfth launch's larp half (other tools' packages and the two patch mods, as above): in the fifteenth
  launch (16:43 and 16:50) and on the second PC (17:50 and 17:56) larp read the changed screens, flow and
  `global` and passed the same picture checks as VIctory: selected icon 0.0383 against 0.0000, the tile's yellow
  0.1056 to 0.1068 against 0.0002, the label 0.0595 to 0.0607 against 0.0206 to 0.0216, two rows against none.
  The first of those runs stopped before the Brief tab, so its tile and rows were not seen.
- From the 17th run on, larp opens a 1280 x 720 window (`LARP_RESOLUTION`), as the other launches do; before,
  it took its default size. The checks measure the drawn part, so they read the same at both sizes.

The sixteenth to twenty-sixth launches (2026-12-17 and 18, VIctory-NVIDIA's diagnostics build and larp, each run
a fresh start from a copy of the 2026-12-13 save, larp with `LARP_SAFE_MODE=0` and VIctory's save copied into its
data folder, so both start in the Keys facing the billboard `prefab_am_billboard_l_10a`) checked a model replaced
from glTF (V10) and map edits (V11). The check is the spawn picture: the grey steel of the billboard's frame above
and below its red sign, against control runs with no mod (VIctory 0.2671 above and 0.2944 below; larp 0.3871 and
0.4192 below).

- A model from glTF (the billboards l_10a, l_11a and l_12a exported, their mesh nodes scaled 1.5 in the .glb, back
  with the same triangles): the game read all three changed models in every run. The frame is drawn half as big
  again, so its catwalk sits above the sign. The steel above the sign under VIctory: 0.6542 and 0.6447 (19:30 and
  19:35). The steel below it: VIctory 0.1158 and 0.1293, larp 0.1717 and 0.1680 (23:55 and 03:59).
- Deleting an entity: the billboard deleted from its map file (`ky_40_hd_8_60_90`). The game then draws its
  low-detail version, which its `_lod` and `_slod` files place by an instance matrix, not by the entity's position:
  with only the positions moved away (22:49, 22:54) the frame was still there. With the matrices moved 500 m down
  too, the frame was gone. The steel below the sign: VIctory 0.0824 and 0.0484 (00:30, 00:35), larp 0.0337 and
  0.0510 (00:41, 03:52).
- Moving an entity: the billboard moved 8 m up in its own file. Under VIctory the frame shows above the sign
  (0.4785 and 0.4922, 02:39 and 03:04) and is gone below it (0.0978 and 0.0975). Under larp it is gone below the
  sign in both runs (0.1577 and 0.1541, 03:21 and 03:37). Above the sign, against the two delete runs (0.0926 and
  0.0611): 0.2545 in the second run, a pass, and 0.1744 in the first, a fail. That run's camera sat lower, and the
  top of the window cuts the raised catwalk (`shot-031-63s.png`). A move of 30 m up (19:18, 19:24) took the frame
  out of the picture altogether.
- Adding an entity: not drawn in these launches (the cause, found on 2026-12-19, is in the thirty-sixth to
  fifty-first launches below). Copies of the billboard were not drawn in a neighbouring file
  (`ky_40_hd_5_60_90`, 22:49 to 02:33, with and without its boxes grown), nor in `ky_40_hd_1_25_37`, whose boxes
  hold the view (03:11, 03:16, 03:30, 03:45), nor with a LOD distance of 200 of its own (04:27, 04:33). The game
  read the changed file every time. The game does take a map file that got smaller (23:40, a prop of the
  same file deleted along with a move).
- Changed after failures, with the reason. larp's spawn view fell between pictures taken every 10 s, so its runs
  take one every 2 s (`-ShotEvery 2`). The spawn picture is the first one before the menu walk, as a menu picture
  (red police lights) was taken for it once, and from 2026-12-18 only after the game is in the world (`world.txt`
  in each result folder): larp's loading screen also has a red sign and sky, and was taken once. The check
  `bblow` (the steel below the sign alone) was added after `bbup` failed under larp: larp's camera sees the bigger
  frame from another side, where the raised catwalk falls outside the box above the sign. Runs that stopped
  before the menu walk are read too. A copy into a file whose last entity has extensions is refused, so the copy
  tests used other files.

A release check for 0.5.0 (2026-12-18, larp 05:08 and 05:16, `LARP_SAFE_MODE=0`) did the same as a player of 0.5.0
would: `vicerpf mod loader --yes` put vicerpf-modloader v0.2.0 into an empty mods folder from its own release
(SHA-256 `6e7fdf77...1c8a008f`, checked by vicerpf), and `mod install` took V10's billboards as a zip made by
`mod zip`. Both runs read all three changed models, and the steel below the billboard's sign was 0.2028 and 0.1201
against 0.3871 and 0.4192 with no mod.

A release check for 0.6.0 (2026-12-18, larp 14:34 and 15:00, `LARP_SAFE_MODE=0`) did the same with the 0.6.0 build:
`vicerpf mod loader --yes` put vicerpf-modloader v0.2.1 into an empty mods folder (SHA-256 `342c9e71...7485c58bb`,
checked by vicerpf), and `mod install` took V10's billboards zip. Both runs read all three changed models, and the steel
below the billboard's sign was 0.1576 and 0.1918 against 0.3871 and 0.4192 with no mod. The
second run's menu walk stopped at the second tab, after the spawn picture this check reads.

A release check for 0.7.0 (2026-12-19, larp 05:11 and 05:21, `LARP_SAFE_MODE=0`) did the same with the 0.7.0 build:
`vicerpf mod loader --yes` put vicerpf-modloader v0.2.2 into an empty mods folder (SHA-256 `2726fcc2...7b0229473`,
checked by vicerpf), and `mod install` took V10's billboards zip. Both runs read all three changed models, finished the
menu walk, and the steel below the billboard's sign was 0.1857 and 0.1953 against 0.3871 and 0.4192 with no mod.

A release check for 0.8.0 (2026-12-19, larp 20:14 and 20:21, `LARP_SAFE_MODE=0`, ViceHook 0.25.0) did the same with the
0.8.0 build: `vicerpf mod loader --yes` put vicerpf-modloader v0.2.2 into an empty mods folder (SHA-256 `2726fcc2...7b0229473`,
checked by vicerpf), and `mod install` took V10's billboards zip. Both runs read all three changed models, and the steel
below the billboard's sign was 0.1429 and 0.1288 against 0.3871 and 0.4192 with no mod. The first run's menu walk stopped
when ViceHook's pipe did not answer at 151 s, after the spawn picture this check reads.

A release check for 0.8.1 (2026-12-20, larp 01:40 and 01:48, ViceHook 0.25.0) did the same with the 0.8.1 build:
`vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.2 into an empty mods folder (SHA-256 `2726fcc2...7b0229473`, the
file both runs used), and `mod install` took V10's billboards zip. Both runs read all three changed models, and the steel
below the billboard's sign was 0.1333 and 0.1524 against 0.3871 and 0.4192 with no mod.

A release check for 0.8.2 (2026-12-20, larp 02:32 and 02:40, ViceHook 0.25.0) did the same with the 0.8.2 build:
`vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.2 (SHA-256 `2726fcc2...7b0229473`, the file both runs used), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's sign
was 0.1423 and 0.1235 against 0.3871 and 0.4192 with no mod.

A release check for 0.8.3 (2026-12-20, larp 06:41 and 06:52, ViceHook 0.25.0) did the same with the 0.8.3 build (the
code of edfbad2): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.2 (SHA-256 `2726fcc2...7b0229473`, the file
both runs used), and `mod install` took V10's billboards zip. Both runs read all three changed models, and the steel
below the billboard's sign was 0.1292 and 0.1315 against 0.3871 and 0.4192 with no mod. A first try at 06:34 was cut
off 174 s in when the machine ran low on memory, and was run again.

A release check for 0.8.4 (2026-12-20, larp 12:21 and 12:30, ViceHook 0.25.0) did the same with the 0.8.4 build (the
code of 5523ce2): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.2 (SHA-256 `2726fcc2...7b0229473`), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's
sign was 0.1552 and 0.1920 against 0.3871 and 0.4192 with no mod.

A release check for 0.8.5 (2026-12-20, larp 14:06 and 14:14, ViceHook 0.25.0) did the same with the 0.8.5 build (the
code of e889b9e): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.4 (SHA-256 `e4d6ed85...0d7bd7c5`), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's
sign was 0.1828 and 0.1896 against 0.3871 and 0.4192 with no mod. A first try at 13:59 was cut off when the test
script was restarted, and was run again from the start.

A release check for 0.9.0 (2026-12-20, larp 20:31 and 20:38, ViceHook 0.25.0) did the same with the 0.9.0 build (the
code of d5253de): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.4 (SHA-256 `e4d6ed85...0d7bd7c5`), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's
sign was 0.2038 and 0.1561 against 0.3871 and 0.4192 with no mod.

A release check for 0.9.1 (2026-12-20, larp 21:15 and 21:22, ViceHook 0.25.0) did the same with the 0.9.1 build (the
code of 014b17a): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.4 (SHA-256 `e4d6ed85...0d7bd7c5`), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's
sign was 0.1148 and 0.1542 against 0.3871 and 0.4192 with no mod.

A release check for 0.9.2 (2026-12-20, larp 22:22 and 22:30, ViceHook 0.25.0) did the same with the 0.9.2 build (the
code of d12c9f8): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.4 (SHA-256 `e4d6ed85...0d7bd7c5`), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's
sign was 0.1367 and 0.1262 against 0.3871 and 0.4192 with no mod.

A release check for 0.9.3 (2026-12-20, larp 23:11 and 23:20, ViceHook 0.25.0) did the same with the 0.9.3 build (the
code of 22bb8aa): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.4 (SHA-256 `e4d6ed85...0d7bd7c5`), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's
sign was 0.1446 and 0.1467 against 0.3871 and 0.4192 with no mod. A first try at 23:02 read the three models too, but
the menu walk never reached the pause menu (five START presses, no state seen), so it took no pictures and the game
was stopped; it was run again, unchanged.

A release check for 0.9.4 (2026-12-20, larp 23:50 and 23:57, ViceHook 0.25.0) did the same with the 0.9.4 build (the
code of 21ad3d6): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.4 (SHA-256 `e4d6ed85...0d7bd7c5`), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's
sign was 0.1379 and 0.1632 against 0.3871 and 0.4192 with no mod.

A release check for 0.9.5 (2026-12-21, larp 09:51 and 09:59, ViceHook 0.25.0) did the same with the 0.9.5 build (the
code of ae4726f): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.4 (SHA-256 `e4d6ed85...`), and `mod install`
took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's sign was 0.1205
and 0.1454 against 0.3871 and 0.4192 with no mod.

A release check for 0.9.6 (2026-12-21, larp 10:49 and 10:57, ViceHook 0.25.0) did the same with the 0.9.6 build (the
code of 852b450, the icon): `vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.4 (SHA-256 `e4d6ed85...`), and
`mod install` took V10's billboards zip. Both runs read all three changed models, and the steel below the billboard's
sign was 0.1247 and 0.1675 against 0.3871 and 0.4192 with no mod.

A release check for 0.9.7 (2026-12-21, larp 16:31 and 16:39, ViceHook 0.25.0) did the same with the code of d0c1bff:
`vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.5 (SHA-256 `345c13d1...`), and `mod install` took V10's
billboards zip. Both runs read all three changed models with no exceptions, and the steel below the billboard's sign was
0.1988 and 0.1937 against 0.3871 and 0.4192 with no mod.

A release check for 0.9.8 (2026-12-21, larp 20:41 and 20:48, ViceHook 0.25.0) did the same with the code of 7fe1173:
`vicerpf mod loader --yes` fetched vicerpf-modloader v0.2.5 (SHA-256 `345c13d1...`), and `mod install` took V10's
billboards zip. Both runs read all three changed models with no exceptions, and the steel below the billboard's sign was
0.1412 and 0.1261 against 0.3871 and 0.4192 with no mod.

A release check for 0.9.9 (2026-12-22, larp 07:42 and 07:50, ViceHook 0.25.0 and vicerpf-modloader v0.2.5) did the same
with the code of 21e50ad: `mod install` took V10's billboards zip. Both runs read all three changed models with no
exceptions, and the steel below the billboard's sign was 0.1306 and 0.1221 against 0.3871 and 0.4192 with no mod. Before
the first launch, `mod install` refused a package with a path outside its folder.

A release check for 0.10.0 (2026-12-23, larp 14:18 and 14:27, ViceHook 0.25.0 and vicerpf-modloader v0.2.6) did the same
with the code of bf40df2: `mod install` took V10's billboards zip. Both runs read all three changed models and closed
cleanly, and the steel below the billboard's sign was 0.1210 and 0.1973 against 0.3871 and 0.4192 with no mod. Before each
launch, `mod install` refused a package with a path outside its folder and changed no file.

A release check for 0.11.0 (2026-12-23, larp 16:20 and 16:29, ViceHook 0.25.0 and vicerpf-modloader v0.2.6) did the same
with the code of 06c01e9: `mod install` took V10's billboards zip. Both runs read all three changed models and closed
cleanly, and the steel below the billboard's sign was 0.1200 and 0.1882 against 0.3871 and 0.4192 with no mod. Before each
launch, `mod install` refused a package with a path outside its folder and changed no file.

Neither release check tested the `gta5` commands, the car copies or a newer ViceHook. In all four runs one picture is all
black, about 60 seconds in, where the camera changes. There is no picture of that moment with no mod to compare it with.

A release check for 0.14.0 (2026-12-25, larp 11:05 and 11:12, ViceHook 0.25.0 and vicerpf-modloader v0.2.6) did the same
with the code of bf7240b: `mod install` took V10's billboards zip. Both runs read all three changed models and closed
cleanly, and the steel below the billboard's sign was 0.1676 and 0.1905 against 0.3871 and 0.4192 with no mod. Before each
launch, `mod install` refused a package with a path outside its folder and changed no file. A first try at 10:33 stopped
in `mod install` because the disk was full, before the game started. These runs did not test the `gta5` commands.

A release check for 0.15.0 (2026-12-25, larp 13:38 and 13:45, ViceHook 0.25.0 and vicerpf-modloader v0.2.7) did the same
with the code of c0f01a6: `mod install` took V10's billboards zip. Both runs read all three changed models and closed
cleanly, and the steel below the billboard's sign was 0.1384 and 0.1792 against 0.3871 and 0.4192 with no mod. Before each
launch, `mod install` refused a package with a path outside its folder and changed no file. These runs did not test the
`gta5` commands, the window or an edited file of the kinds that are new in 0.15.0.

A launch on 2026-12-20 (larp 13:44, V43) installed V10's three billboards as sized resource files (`VRES`) with each
block 4 KiB larger than the game's, from a zip. The game read all three and drew them: the steel below the sign was
0.1274 against 0.3871 with no mod.

A launch on 2026-12-20 (larp 12:06, run by the ViceHook tests) checked items copied into a PSIN table (V40). The mod copies
the Easter Egg (0xB77A8708) in both of story000's `catalog_sp.zmt` tables as 0xC00C2F64. Its catalog file was packed loose
by 0.8.3 at first, which put the copy's records 8 bytes past the last whole record of a block of 24-byte records. The
game steps through such a block one record at a time. So when the weapon wheel moved onto the copy (11:45), the game
read the copy's array reference with its capacity written over it, 0x2700100010, and stopped at the image's +0x1A87E61.
With the catalog packed by 5523ce2, which keeps every block a whole number of records, the copy was given after the
session started and the wheel moved onto it ("2 / 2"). The wheel showed "EASTER EGG", "IN HAND" and the egg's icon,
the next move went back to "1 / 2", and the game closed cleanly with no unhandled exception.

The thirty-sixth to fifty-first launches (2026-12-19, larp with `LARP_SAFE_MODE=0`, one run each, the same save
and spawn picture) found why an added entity was not drawn, and drew one (V11).

- `_0xC8A7B90A` of an entity is not an ID: it is the name64 of its model, its bytes reversed. The billboard's is
  `2f7f4175c20531f1`, and name64 of `prefab_am_billboard_l_10a` is 0xF13105C275417F2F. The same bytes are in
  `ky_40_generic.ztyp` and in other files' billboards of that model. Map copy gave copies a new value there, so each
  copy named a model that does not exist.
- How it was found. 13:44: the billboard deleted (its LOD versions moved away as in the delete runs) and a copy added
  back at its place in its own file, `ky_40_hd_8_60_90`: not drawn (steel below the sign 0.0742). 15:09: the
  billboard kept in its own slot, with the copy's two new values and no extension: not drawn (0.0852), so adding
  an item was not the cause. 15:28: its own slot, its extension kept, only the two values new: not drawn
  (0.0459). The game read the changed files in every run.
- 16:21 (the fifty-first launch): the billboard deleted and a copy added back at its place with a new `ID` and its
  `_0xC8A7B90A` kept, built by vicerpf 25baedf: the frame is drawn. Steel below the sign 0.3566, against 0.0742
  and 0.0697 in two runs with it deleted (check `bbback`, line 0.2242 and 0.2197) and 0.3871 and 0.4192 with no mod.
  The game read all three changed files (`ky_40_hd_8_60_90`, `ky_40_lod_18_556_705`, `ky_40_slod1_23_1553_2197`).
- Changed after failures, with the reason. Nine runs (09:49 to 13:24) tried to look at copies placed beside the
  billboard with a script camera or with the player moved; the camera natives did not turn the camera, so those
  gave no answer and the check went back to the spawn picture. The 13:57 run took only black window pictures and
  was run again at 15:09. The check `bbback` was added: `bblow`'s measure, with a delete run as the control.

The fiftieth and fifty-second launches (2026-12-19, larp with `LARP_SAFE_MODE=0`, one run each) checked a text table
past 1 MiB (V34, issue #10): English `global` with all 36,888 labels in Arabic letters, 2.67 MiB of text, put in
with `mod install`.

- 15:35, the table with 5 string pages (the 3 it ships with and 2 new ones, as vicerpf wrote it then): the game
  read it and stopped 8 s in, an access violation reading the bytes of a text ("hy burst") as a pointer. Russian
  `global` ships with 4 pages; whether the game takes 4 where a table shipped 3 is not tried.
- 16:29, the same table repacked into its own 3 pages (1,048,576, 1,048,576 and 521,550 bytes): the game read it,
  reached the world and walked the menus. The tab labels show the font's box for each Arabic letter, which it does
  not have. The check `boxes`: the selected tab label's text pixels as a share of the box they span, 0.5000 to
  0.5417, against 0.3343 to 0.3681 with no mod (line 0.4681, two control runs).
- Changed after failures, with the reason. The map tab's label in the mod (0x63341436, "[AR] KHARITA") is not the
  one the tab shows (0x00CF48B7 and 0x8860E613, "Map"), so the `label` check had nothing to measure; `boxes` was
  added, and its line (the control's highest plus 0.1) was set after its first measure, which put the boxes at 0.50
  to 0.54 and the letters at 0.33 to 0.37.

The sixty-second launch (2026-12-19, larp with `LARP_SAFE_MODE=0` and ViceHook 0.25.0, two runs) checked the loudness
records of replaced Opus sounds (V35, issue #14). Every line of Jason's ambient speech
(`story000.speech.player.rpf/jason_ai_main_*.awc`, 13,867 lines, all with tag 0xB2) was a steady 1,500 Hz tone of its
own length, and a plugin had him speak eight times through `PLAY_PED_AMBIENT_SPEECH_NATIVE`. A second plugin measured
the game's own sound where it leaves the game (its spatial audio objects), every half second.

- 19:50, the records vicerpf writes from the tones: each line played as the tone about 0.8 s after the call, for 1 to
  1.5 s at -20 to -30 dB (22 readings).
- 19:59, the same tones with every record set to -100 dB (a local build): the same, 23 readings at the same levels.
- So a replaced line plays at its own level, and does so even where its records say silence: for this speech the
  game does not use the records to decide whether a line is heard, and the rewrite neither helps nor hurts there.
  Scripted mission speech, the issue's case, was tried later by its reporter under Darner (issue #14,
  2026-12-20): the old peak list (0x36) cut the predicted syllables, and the old loudness records cut none.
- The speech request the native takes, as the game's scripts build it (`native.zscript` f_1bb42 sets the defaults,
  `discoverables.zscript` calls it for Jason): the native reads it from the pointer it is given plus 8; from there
  +08 the context hash, +0C the voice hash (joaat "jason"), +10 an i32 (1), +14 0xA7D938A5, +18 0, +1C 1, +20 2, +24
  the ped (16 bytes), +34 2, +38 2, +3C to +3F 1, 1, 1, 0, +40 1.
- Changed after failures, with the reason. Runs from 16:45 to 19:06 gave no answer: the pause menu's music pack and
  `hud.awc` turned out to have no loudness records; the launch kit's ViceHook (a 0.13.0 dev build) let pad presses
  go unread; another build on the same PC starved one run; and a player speech bank picked from the reads was other
  people's speech. The check was then moved to Jason's own lines with a control run.

The twenty-ninth to thirty-third launches (2026-12-18, larp with `LARP_SAFE_MODE=0`, one run each) played a clip
from glTF (V12). A ViceMenu Lua script
waits 15 s in the world, plays the female high-heel walk's `move` clip on the player through
PLAY_ENTITY_SCRIPTED_ANIM with the block ViceMenu's Animations page fills, and logs every 250 ms whether the clip
plays, its time and the left hand's place in the player's frame (bone tag joaat("skel_l_hand")). The changed clip
is the walk's glTF from `convert --clip` with the left upper arm turned about its own x, put back as
`<clip>.zcd.glb`.

- 07:04 (control, the stock clip): it played in all 80 samples.
- 07:09 (the arm turned 0.6 rad): the game read the changed clip and stopped at an assert as it loaded it. The
  clip had grown from 0x20000 to 0x46540 bytes, two memory blocks where the page map has a slot for one; the
  registers held 0x50046500. vicerpf now pads such a clip to a whole 64 KiB, as it does a grown map file.
- 07:14 (the same, padded to 0x50000): it played in all 81 samples, the game reading the changed clip.
- 07:22 and 07:27 (control and the arm turned 1.2 rad, 40 s each, the camera on the player's left): it played in
  all 161 and 160 samples. At the same clip time (within 0.004 of the clip), the left hand of the changed clip
  is 0.208 m from the control's (median of 126 pairs), where the control's own second loop is 0.046 m from its
  first (110 pairs).
- Not done: a picture check. The pictures of the same clip time differ too much between loops (the player
  hops and drifts as the game blends its own movement in, and phone messages come and go) for a colour test to
  tell the arm from the control.
- 07:37 and 07:42 (the thirty-first launch: the clip on a tourist ped spawned 4 m to the player's right, the
  camera 2.5 m off its left side): it played in all 161 and 160 samples, and at the same clip time the changed
  clip's left hand is 0.168 m from the control's (median of 105 pairs) against 0.068 m between the control's two
  loops (72 pairs). The pictures still don't make a check: the model spawns in a random outfit (a patterned shirt
  and trousers in one run, a white T-shirt and shorts in the other), so a colour test measures the clothes.
- 08:01 and 08:07 (the thirty-second launch: the clip on a ped of the player's own model, which has a fixed look):
  it played in all 161 and 161 samples, and the hand of the clip with the arm turned 1.2 rad is 0.140 m from the
  control's at the same clip time against 0.029 m loop to loop. The pictures are not apart: a turn about the upper
  arm's own x twists it along the bone, so its outline barely changes.
- 08:15 (the thirty-third launch: the arm swung 1.2 rad about its own z, against the 08:01 control): it played for
  13 s (53 samples) and the hand is 0.615 m from the control's at the same clip time; the arm shows behind the
  player's back in the pictures. Then larp's 30-second watchdog stopped the game (its main loop stood still, with a
  release build running beside it). The picture test still does not tell the arm from the control: the mean
  difference in the box around the ped (black borders cropped, the HUD corners left out, both changed after the
  first tries, as the windows came up at different sizes and the HUD changes) is 18.9 and 20.1 against 13.9 to
  20.9 between the control's two loops. Moving palm shadows on the ground outweigh one arm. Next: the game's own
  screen point of the hand and elbow logged with each sample, and the colour tested there.

The run of 2026-12-01 in detail: `common.rpf` rebuilt with one entry
changed (`data\version.txt`, `VERSION_NUMBER` 930.048.020 -> `930.048.020-vicerpf-mod`) and served by the
loader. The game mounted it and ran, and its memory then held its build string as
`Americas XboxSeriesX Master (LLVM) 930.048.020-vicerpf-mod` and a `Game Version Ext` of
`930.048.020-vicerpf-mod`: text that exists nowhere on disk except, compressed, in the rebuilt archive.
The loader has to switch off the game's archive signature check for this (a rebuilt archive cannot carry
a valid signature); it does so in memory only.
