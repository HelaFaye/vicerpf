- A forge9 package with several `[[patch]]`es for one entry installs all of their ops. Only the last one was used before.
- A forge9 package that has `[[replace]]` and `[[patch]]` for one entry installs them in the order they have in its `mod.toml`. An edit above the `[[replace]]` was put on top of the new file before.
- `mod list --game` and every install name each or_loader mod they can't read, with the reason. They left it out before, so a clash with it was not shown.
- `mod check --json` prints its JSON for a mod it refuses for a file name or a link, with the reason in `errors`. It printed only an error line before.
- On Linux, a `mod` command no longer says at random that another command is changing the mods folder. Every `mod`
  command now waits up to a second for the other one before it says so.
