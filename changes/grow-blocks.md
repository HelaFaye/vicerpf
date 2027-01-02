- Fixed what looks like the cause of a crash while the game loads: a mod that adds items to a `.ztyp`, `.zmap` or other
  PSO resource (vicerpf 0.3.1 to 0.9.9), or gives a clip new values (0.6.0 to 0.9.9), could leave a list lying across
  two of the game's memory blocks. The crash dump and the file point to it; the fixed file has not been tried in the
  game yet. `mod check`, `mod pack` (with `--loose` too) and `verify --deep` now name such a file,
  and `add`, `replace`, `repack` and MCP `patch` refuse it. They check the textures of a dictionary and the vertices
  and meshlets of a model, at every level of detail, too. Make it again from its XML or `.glb`.
