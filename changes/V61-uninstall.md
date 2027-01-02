- Uninstalling a mod while the game is open no longer leaves its archive there for good. The next install, uninstall, move
  or redeploy deletes it. Before this, only a redeploy did, and the game kept reading the removed mod.
- It only deletes the archive if it is still the same file. If you put your own file there, vicerpf leaves it alone and says
  so once. For an archive that 0.9.9 or older left, only `mod redeploy`, or turning Live off, deletes it.
- The window now says when an archive could not be deleted, names it, and says to close the game and redeploy. Before this,
  it only said the mod was uninstalled.
- `mod list` names archives left from an earlier change that no installed mod uses, and says how to clear them. With `--json`
  that is one more line, `{"leftovers": [...], "note": ...}`.
- In the window, uninstalling or moving a mod only warns about conflicts that change made. Before this, it repeated the
  old ones too.
- Uninstalling the last mod while another program has `mods.json` open now waits up to three seconds for it, then fails and
  says to close that program and try again. Before this, it said the mod was uninstalled and the mod came back.
