- A staged whole file can't be removed while an XML edit made after it is staged. That edit holds all the file's values, so a
  build would still put them in. The window says to remove the edit first.
- In the native app (app/) a job that failed says so, with its exit code. Before, it said "finished". A job no longer stays on
  "running" in the app or the window when one request for its log fails.
- The open editor loads again when you replace or remove its staged file. Text you typed and did not stage stays, and a message
  says that staging it puts back the version it was made from.
- A text table's .json that has a label twice is refused, and the message names the label. Before, the last text won.
- An entry shown only by its hash and a file put into the work folder by the entry's name are now taken as the same entry, and
  the other way round. The Changes panel and the editors use the name that the window shows.
- A build puts a mod's whole file for an entry in before the mod's edits of it, whatever the file names are. Before, an edit
  whose name sorted first was lost.
- An edit that lies beside a whole file of the same entry in one mod now applies. Before, some of these edits were dropped
  without a word.
- If a later mod also has an `.xml` (or a `.glb`) for that entry, its install is refused, because only one can be applied.
  Textures, sounds and a text table's .json go in from both mods. Where both change the same one, the later mod wins.
- Whole files staged for two entries `x.png` and `x.dds` of one folder both stay staged. Before, the second one took the
  first one out without a word.
- "Add a label" finds a label that is in the table by its hash or in other letter case, and names it. Before, staging was
  refused later and the typed texts were lost.
- An edit is refused when the whole file staged for its entry changes while the edit is checked.
- When the server is gone the page asks for its jobs only while Tools is open or a job was running, and waits longer each time.
