# Read the game's scripts

vicerpf turns a compiled script into text that looks like C, so you can see how a mission or a menu works. It only goes one way. You can't change the text and put it back.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

| Command | What it does |
|---|---|
| `vicerpf script` | Writes one script as text. `--function` writes one function of it. |

## Read one script

Find it first, then write it to a file. Use the full path that `find` gives you:

```bat
vicerpf find "D:\Games\GTA6" "*.zscript"
vicerpf script "D:\Games\GTA6\<path>.zscript" > script.c
```

For one function, give the number in its name:

```bat
vicerpf script "D:\Games\GTA6\<path>.zscript" --function f_1a2b
```

`vicerpf convert` writes two files for a script: the C text and an `.asm` file with every instruction.

## What you see

| In the text | What it is |
|---|---|
| `f_1a2b` | A function. The game doesn't store its name, so it gets its place in the code. |
| `arg0`, `local_3` | A value passed in, and a value of that function |
| `static_1c`, `global_7f0` | A value of the script, and one that all scripts share |
| `joaat("picador")` | A hash whose name is known |
| A comment after a label | The English text of that label |

Natives show by name when `VICERPF_NATIVES` is set. [Search](search.md#see-which-scripts-call-a-native) shows how. Without it you see an address, like `native_44cd080`.

## Give things your own names

Write down what you've worked out and vicerpf uses it. Make a text file with one name on each line. Put a tab between the script, the name vicerpf gave it and your own name:

```text
# a line that starts with # is a comment
my_script	f_1a2b	open_the_door
```

Then, in the same terminal:

```bat
set VICERPF_SCRIPT_NAMES=D:\Tools\script-names.txt
```

In PowerShell it's `$env:VICERPF_SCRIPT_NAMES = "D:\Tools\script-names.txt"`.

## Limits

- Of the game's 571,377 functions, 563,631 come out as code. The other 7,746 come out as a list of instructions, with the reason.
- About 32,000 functions have a `goto` in them.
- The scripts are the game's own work. Read them, but don't publish them.
- To write a script of your own, use [ViceHook](https://github.com/0x000NULL/vicehook/wiki).
