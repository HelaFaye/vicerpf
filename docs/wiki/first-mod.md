# Your first mod

You change one icon in the pause menu and see it in the game. You don't type any commands for this.

You need vicerpf, the game folder and a launcher that already runs the game. [Install and update](install.md) and [Launchers](launchers.md) cover those.

## Make it

Do you play with VIctory? Then start with step 1. In 0.9.9 and older the window uses VIctory's mods folder, so for another launcher [start it with that launcher's name](launchers.md#in-the-window). Since 0.10.0, the window asks which launcher you play with.

1. Start `vicerpf.exe`. If it asks, pick your game folder.
2. Click **Files** at the top left, then **Changes**. 0.17.0 and older have no **Files** button. Click **Changes** there.
3. If it warns that the mod loader is missing, click **Download the mod loader**.
4. Type `pausemenu_textures` in the search box and open the texture dictionary.
5. Find `index_brief` and click its **PNG** button to save it.
6. Paint on the picture and save it. Keep it 64 x 64, the size it has.
7. Drop your PNG on the texture's picture in vicerpf. Changes now shows 1.
8. In Changes, give the mod a name and click **Build and install**.

## See it

Start the game like you always do and open the pause menu. The icons on its first page come from this dictionary, so yours is there.

Don't see it? [A mod doesn't work](mod-problems.md) goes through the causes.

## Take it out again

Close the game. Click **Uninstall** next to the mod in Changes. Your game folder was never changed, so there is nothing to put back.

## What to do next

- [How a mod is laid out](how-a-mod-is-laid-out.md) shows the same mod as a folder you can keep and share.
- [Textures](textures.md), [Text and languages](text-and-languages.md) and [Sounds](sounds.md) are the easiest things to change.
- [Share a mod](share-a-mod.md) makes a zip other people can install.
