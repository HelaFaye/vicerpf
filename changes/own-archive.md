- If you put your own archive in the mods folder and a mod goes into that same one, vicerpf now keeps yours as
  `a.rpf.kept` and tells you the full path. Before this, the mod's archive replaced it without a word. `mod live`
  does the same, also with `--out <mods>\rpf` and no mod installed. Your archive gets its own name back when it stops,
  unless an installed mod goes into it. If `mod live` is killed halfway, the next `mod`
  command puts your archive back or leaves it as `a.rpf.kept` and says so.
- If that change fails, your archive gets its own name back. If it is stopped halfway, the next `mod install`, `uninstall`,
  `order`, `redeploy`, `list` or `live` does that. After a stopped change, run `mod list` before you put files in the
  mods folder.
