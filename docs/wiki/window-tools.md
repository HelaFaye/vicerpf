# The Tools panel

**Tools** in [the window](window.md) has the slow jobs: checking the game's files, comparing two builds, and building the lists that search uses.

Click a button and the job runs in the background. You can go on using the window. Its output shows in the panel.

| Button | What it does | The same as a command |
|---|---|---|
| **Verify** | Checks the signatures, the layout and the names of every archive | `vicerpf verify` |
| **Verify deeply** | Also reads every file in them. This is slow. | `vicerpf verify --deep` |
| **Compare with another build...** | Lists what was added, removed and changed. You pick the folder of the older build. | `vicerpf diff` |
| **Build name list** | Finds the names of the game's files. It takes about 9 minutes on a fast PC. | `vicerpf names build` |
| **Build search index** | Makes the **Text** search work | `vicerpf search` with `build` |
| **Build reference index** | Makes the **Used by** tab work | `vicerpf refs` with `build` |

<!-- picture: window-tools | The Tools panel with a finished Verify and its output -->

## The jobs

Every job you started is in the list, with how it ended. Click one to see its output. **Stop** ends one that's still running.

The same job can't run twice at once. **Check**, **Redeploy all** and **Live** from the Changes panel show up here too.

## Which one do I need?

- **Files show numbers instead of names:** click **Build name list**, then **Show them** in the line at the top when it's done.
- **The Text search says the index is missing:** click **Build search index**. For game build 1.0.2.1 it takes about 1.1 GB of disk space.
- **Used by is always empty:** click **Build reference index**. That one takes about 0.9 GB.
- **The game stops or a file looks broken:** click **Verify**. It checks the game folder, not your mods.
- **The game was updated:** the two indexes don't update themselves. Build them again.

The time depends on your disk. On our test PC the search index took a minute and a half and the reference index three.

## Limits

- **Compare with another build** needs both game folders on your PC.
- Only the last 20,000 lines of a job's output are kept.
