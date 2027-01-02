Fixed: a mod package could write outside the mod's folder. Please update.
`mod pack`, `mod live` and `mod check` now stop on a file name that can't be used on every system, such as `notes: v2.txt` or `aux.txt`, and name the file. Rename it and run them again.
`mod pack` and `mod live` now refuse an `--out` that goes through a link inside the mod folder. They also refuse one in the mod with a link anywhere under it, and one that is the mod folder or above it when the mod has any link. Choose a folder that is not in the mod or above it.
