- Install a mod from the window. Click Changes, then "Install a mod...", or drop the mod's `.zip` anywhere in the window. It
  says what it installed, warns when two mods change the same thing, and asks first when the mod is for another game version.
  A zip it can't install changes nothing and the window says why. Other files dropped with a zip are named as not installed.
  If you close the window during an install, it finishes first. If Live is on too, Live then stops and puts your archives
  back before the window closes.
- A mod package from another tool that gives no name now gets its zip's file name. Installing it again replaces it, where
  before each install added one more copy. A second download, `mod (1).zip` or `mod(1).zip`, replaces `mod.zip`
  too. If a different mod has the name already, both stay: the new one is called `mod-zip`. `mod check` of a zip shows the
  name too.
- If you installed a package without a name with 0.9.9 or older, installing it again adds a second copy, so uninstall
  the old one. It has the folder's name, or `vicerpf-zip-` and a number.
- In `vicerpf gui`, editing an entry's XML now keeps the changes of a whole file you staged for that entry before. The edit
  was made from the game's file, so it undid them. If your staged edit can't be read, the window says so and leaves it as
  it is.
- You can't stage a whole file for an entry that has a staged edit any more, or edit a text table that has a whole file
  staged. One undid the other. The window says which to remove first. The same goes for a picture, or one
  of several sounds, and the whole file it is in. An entry with one sound still takes a new sound after a whole file, and
  a build puts it into that file. A whole file after the sound is refused.
- In `vicerpf gui`, a text table now opens with the labels you staged before, so you can edit one, look at another entry and
  come back. Before, the second edit dropped the first.
- In `vicerpf gui`, picking another entry while a text table or an XML was still loading no longer mixes up the two. The
  Stage button could stage the first one's text.
- Two files dropped on the window at the same time are no longer checked against each other's text.
- An install that replaces a mod now says which one, with its old version and author and the new version.
  "Build and install" says it too when that mod has another author.
- Redeploy and Live don't start while an install runs. The window says to wait.
