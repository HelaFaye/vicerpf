# Text and languages

How to change the game's texts, a few of them or a whole language.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## Where the texts are

Each language is an archive in `data.rpf\data\lang`, like `american_final.rpf` or `german_final.rpf`. There are 13. Each one has 1,114 text tables, and `global.zldbmt` is the big one with the menus in it.

## Change a few texts

```bat
vicerpf convert "D:\Games\GTA6\data.rpf\data\lang\american_final.rpf\global.zldbmt" -o mymod
```

This writes `global.zldbmt.json`. Every line has a label's hash and its text:

```json
{
  "0x0001768B": "Hey Lucia! ..."
}
```

Keep the lines you change and delete the rest. A text you leave out stays as it is. That way two mods can change different texts of one table.

- Save the file as UTF-8.
- Leave codes like `~COLOR_SUBTITLE_FOREIGN_DIALOGUE~` in the text. The game uses them for colours and buttons.
- The game only stores the hash of a label, so the file can't show its name. If you know the name, you can write it instead of the hash.
- A label that isn't in the table is added. `mod check` doesn't warn about that, so check your spelling. Whether the game shows an added text hasn't been tried.

## Translate a whole language

Translators use PO files, with programs like Poedit or Weblate. This writes German with the American text next to it:

```bat
vicerpf lang export "D:\Games\GTA6" german --source american -o german.po
```

The file has 323,680 texts and is about 46 MB. One text looks like this:

```text
msgctxt "000321b17c6ea590.zldbmt/0x04097493"
msgid "This it, homie."
msgstr "Na los, Homie."
```

Change the `msgstr` lines. Then turn the file into a mod:

```bat
vicerpf lang import "D:\Games\GTA6" german.po -o mymod
```

It writes only the texts you changed, and says how many: `mymod: 1 changed texts in 1 tables`. An empty `msgstr` keeps the game's text. Then [install the folder](how-a-mod-is-laid-out.md#build-and-install-it).

Since 0.16.0, both commands stop when they would write over a file with other contents. To import your PO file again after more changes, add `--overwrite` to `lang import`. Don't add it to `lang export` while your translation is in that file, or it's gone.

You can't add a new language. You change one the game has.

## The commands

| Command | What it does |
|---|---|
| `vicerpf lang export` | Writes one language as a PO file. `--source` sets the language to translate from. |
| `vicerpf lang import` | Compares a PO file with the game and writes the changed texts into a mod folder. |

## Limits

- Text archives don't work as [loose files](loose-files.md). The game crashes at start. Install the mod the normal way.
- A table has to stay under 32 MiB.
