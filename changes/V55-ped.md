- New command `ped copy`: it copies a ped of the game under a name of its own, so the game has one more ped and none of
  its own peds changes. `--picture` and `--body` give the new ped its own look. Run it again on the same folder to add
  more peds. `--install`, or `ped install` afterwards, puts them in your mods folder.
  The new peds need mod loader v0.2.6 or newer. With an older one the game stops at start.
  With `--body` the new ped uses the game's flat bump and mask pictures. The mount table goes in as a patch, so
  it installs beside another mod that adds rows to it.
- New command `gta5 addon-ped`: it turns a GTA V add-on ped into one more ped of the game, with one command, and with
  `--install` it is in your mods folder too. It does the
  work of `gta5 ped` and `ped copy`. It takes the mod as you downloaded it: a `.zip`, an `.oiv`, a `dlc.rpf`, a folder or a
  `.ydd`. The ped's name comes from the mod. `--pick` names one ped of a mod with more than one,
  and `--all` takes all of them, up to 1,000. Peds the folder has already are left as they are. Files a Mac adds to a zip are left out, and a damaged zip is an error.
  `--wear` picks the hair and clothes of a ped that has a choice of them.
  `--to` names the ped of the game that gives the bones, the walk and the voice. Without it a ped with a woman's name in
  the mod gets a woman's. The ones seen in game are the two it picks by itself.
  A `.rar` or a `.7z` stops with what to do, and a ped without its `.yft` gets a note that it can look wrong.
  Hats and glasses are left out, and the command names the ones it finds in the mod, also when they are in another folder
  than the ped.
- Dark clothes on a ped from GTA V had light patches in the game. The new body took the wear of the old one. It is written
  without wear now.
- One archive in a mod that can't be read, like an encrypted one, stopped `vicerpf gta5 ls` and `addon-ped`. It is left
  out with a warning now, and the rest of the mod is read.
- A ped from GTA V with more triangles than the game's peds can hold was an error. It is made with fewer triangles now, up
  to 65,000, and the command says so.
- A ped made with `gta5 addon-ped` has fewer triangles further away, like the game's own peds: 20,000 at most, then 8,000,
  then 4,000. Before, it had all of them at every distance.
- `ped copy` and `addon-ped` keep the version, author and description you wrote in the mod's manifest when you add another
  ped. Before, they went back to the first ones. If a run was stopped while it replaced the folder, the next one says where the
  old folder is.
- A ped from GTA V could have light hands with a dark head, or the other way round. The hands get the texture for the
  head's skin now, if the mod has one.
- The logo on the cap of a ped from GTA V could have a black or white panel around it, or not show. It is on the colour of
  the cap now.
- The hair of a ped from GTA V was solid, so a fringe could cover the eyes. It ends where its strands end now. Not seen in
  game yet.
- A shirt could poke through the jacket over it, and trousers through the shoes. A ped from GTA V now wears clothes that go
  together, by its `.ymt`. If nothing does, the command says so. Not seen in game yet.
- The clothes and skin of a ped from GTA V were smooth. `addon-ped` takes the mod's own bump pictures now, for folds and
  seams. The body also says which way its textures run now, so light falls on the folds from the right side. Bump pictures
  that were saved as colours, or are black where nothing uses them, work too. Not seen in game yet.
- The skin, shoes and clothes of a ped from GTA V were all as dull as each other. `addon-ped` takes the mod's own pictures
  for shine now, so skin and leather catch more light than cloth. Not seen in game yet.
- A `.dds` can add a texture to a store, like a `.png` could. It takes the form of a texture of its own size and format.
- `addon-ped --all` reads a mod with many peds a few times now, and not once or more for each ped. Reading one with 31 peds took
  3 seconds.
