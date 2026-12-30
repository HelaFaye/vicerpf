- Closing the native app (app/, not in the release zips) no longer cuts off an install, an uninstall or a redeploy. vicerpf
  finishes it and then ends.
- `vicerpf gui --serve --stop-on-stdin-close`: for a program that starts the server. It ends when its standard input closes,
  after the change it is making to the mods.
- If you close the `vicerpf gui` window during a change that hangs, you can close it again after 30 seconds to stop the change.
  Before, the window stayed open for as long as the change hung.
- Closing vicerpf while a file is being staged no longer loses your earlier edit. A change that waits for another one no longer
  starts once vicerpf is closing.
- A staged file that is marked read-only can be replaced.
- The app's editors keep a staged edit: a table starts from it, a staged file or a list of them that does not read shows why and has no Stage
  button, and an open editor loads again after you replace its file.
