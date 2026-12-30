# Patches

A patch changes a part of a file. Two mods can patch the same file and both work. With two whole `.xml` files, only the later one counts.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## An example

Name the patch after the file, with `.patch.json` at the end. This one is for a pause menu layout:

`mymod\data.rpf\data\ui\ui_content.rpf\map_scripted\screens\map_scripted_main.zmt.patch.json`

```json
{
  "patches": [
    { "xpath": "//Item[Name='TXT_Character_Name']/Text", "set": "PROG_WEAPONS" }
  ]
}
```

`xpath` says where in the XML, and `set` is the new value. Every place that fits is changed. To see the XML, [convert the file](data-files.md#get-one-as-xml) into another folder.

Then check it and [install the folder](how-a-mod-is-laid-out.md#build-and-install-it):

```bat
vicerpf mod check "D:\Games\GTA6" mymod
```

A path that fits nothing is an error: "finds nothing in the entry".

## What a patch can do

| Line | What it does |
|---|---|
| `"set": "..."` | Changes the text of the element. If the path ends in `/@name`, it changes that attribute. |
| `"add": "<Item>...</Item>"` | Puts the XML in the element, at the end. |
| `"replace": "<Item>...</Item>"` | Puts the XML in the element's place. |
| `"remove": true` | Takes the element out. If the path ends in `/@name`, it takes that attribute out. |

Each line of `patches` does one of these four things. An attribute only takes `set` and `remove`.

With `set` you can add `"expect": "..."`. The patch is refused if the old value is something else.

## Paths

| Path | What it finds |
|---|---|
| `/a/b` | `b` directly in `a`, from the top of the file. |
| `//b` | Every `b`, anywhere. |
| `*` | Any element. |
| `[2]`, `[last()]` | The second one, the last one. |
| `[Name='TXT_Label']` | The one that has a `Name` with that text. |
| `[Name]` | The ones that have a `Name`. |
| `[@type='x']`, `[@type]` | The ones with that attribute. |
| `[text()='x']` | The ones with that text. |

Other XPath isn't supported. For a name you only know as a hash, write `_0x1234ABCD` like in the XML.

## Text that shows as hex

A value with `hex="1"` is written as bytes, not as text. Since 0.17.1, vicerpf refuses one when it holds 15 characters of text, because the game's own files keep at most 14 there. The message shows the text. Write it plain, without `hex="1"`.

## Text and bytes

These work on files that aren't XML:

```json
{
  "sha256": "085c8c5ff15dbc54fafcc42d090f791f2e826c264563f5fde09d670a2cf3653f",
  "patches": [
    { "find": "930.048.020", "replace": "my version" }
  ]
}
```

- `find` and `replace` change a text that is in the file exactly once. For more, add `"count": 3`.
- `{ "offset": 64, "find": "01 00", "replace": "02 00" }` changes bytes. The new ones have to be as many as the old ones.
- They need `sha256`, the hash of the game's file. Leave it out once and run `mod check`. The error gives you the hash to copy.

You can put `sha256` in an XML patch too. Then the patch is refused when a game update changes the file.

## The order

Patches run in [load order](load-order.md), each one on top of what the mods before it did. If a later mod has the whole file, it replaces the earlier patches.
