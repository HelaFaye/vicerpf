# Add your own file format

If you have a script that reads one of the game's files, vicerpf can run it. Your format then works in `convert`, in the window, in search and in a mod folder.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

**A plugin is a program that runs with your rights.** Only add ones you wrote or have read. Each time vicerpf uses plugins it prints their folder and their names.

## Where they go

| System | Folder |
|---|---|
| Windows | `%LOCALAPPDATA%\vicerpf\plugins` |
| Linux, macOS | `$XDG_DATA_HOME/vicerpf/plugins`, or `~/.local/share/vicerpf/plugins` |

Set `VICERPF_PLUGINS` to use another folder.

## A plugin in Python

Put this in the folder as `rev.py`. It turns a text file around, so you can see it work.

```python
MATCH = "*.txt"   # the files it takes
EXT = "rev"       # convert writes <file>.rev

def convert(name, data):
    return data[::-1]

def back(name, original, data):
    return data[::-1]
```

Convert the file with it:

```bat
vicerpf convert "D:\Games\GTA6\common.rpf\data\version.txt" -o out
```

That writes `version.txt.rev`. To bring an edited one back, put it in your mod folder at `common.rpf\data\version.txt.rev` and run [`mod pack`](how-a-mod-is-laid-out.md). vicerpf calls `back` and puts the result in the archive.

| Name | What it is |
|---|---|
| `MATCH` | Which files it takes. `*` and `?` work, over the whole name, and case doesn't matter. |
| `MAGIC` | The bytes a file has to start with. You need `MATCH`, `MAGIC` or both. |
| `EXT` | The ending of the file it writes, without a dot |
| `convert(name, data)` | Gets the file as bytes and returns the new one |
| `back(name, original, data)` | Gets the original and the edited file, and returns what goes in the archive. Leave it out if your format only goes one way. |

`MATCH`, `MAGIC` and `EXT` have to be plain values in the file, because vicerpf reads them without running it.

## A plugin in any other language

Put a `.json` file in the folder that says what to run:

```json
{
  "name": "upper",
  "match": "*version.txt",
  "ext": "up",
  "convert": ["python", "up.py"],
  "back": ["python", "up.py"]
}
```

The program gets the file on standard input and writes the new one to standard output. It runs in the plugin folder. `back` gets the edited file on standard input.

| Variable | What it holds |
|---|---|
| `VICERPF_ENTRY` | The file's name in the archive |
| `VICERPF_ORIGINAL` | For `back`, the path of a file with the original |

## In the window

The file gets a tab with your plugin's name. A PNG, JPG, GIF or SVG shows as a picture. Anything else shows as text.

## In search

If your plugin writes text, `search` and `refs` can find words in it. Build [their indexes](search.md) again after you add one.

## When something goes wrong

| You see | What to do |
|---|---|
| `skipping plugin ...: SyntaxError` | Python can't read the file. Fix the line it names. |
| `skipping plugin ...: the extension has no dot in it` | Write `EXT = "rev"`, not `".rev"`. |
| `plugin rev: python failed (exit code: 1): ...` | Your script stopped on that file. The rest of the line is its own error. |

## Limits

- One file goes in and one comes out.
- `MATCH` needs [the name list](names.md). Without it a file only has a number, and `MATCH` doesn't find it.
- A plugin goes before vicerpf's own converters. If two take the same file, the one whose file name comes first is used.
- Python starts again for every file, about a quarter of a second each. On a whole archive that adds up.
- A Python plugin needs Python on the PC.

In Rust you can build a format in with the `vicerpf_core::plugin::Converter` trait. See [Use it from Rust or Python](rust-and-python.md).
