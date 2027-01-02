# In a terminal or a web browser

Two more ways to look through the archives: one in a terminal, one on a web page you run yourself. Both only read and extract. To change something, use [the window](window.md) or [a mod folder](how-a-mod-is-laid-out.md).

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## In a terminal

```bat
vicerpf tui "D:\Games\GTA6" -o "D:\extracted"
```

| Command | What it does |
|---|---|
| `vicerpf tui` | Browses a game folder or one archive in the terminal. `-o` is the folder files are extracted to. Without it that's `out` in the folder you're in. |

Folders are on the left. The file you're on shows on the right, as text or as bytes.

| Key | What it does |
|---|---|
| ↑ ↓ or `k` `j` | Move one row |
| PageUp, PageDown | Move 20 rows |
| Home, End | First or last row |
| Enter, → or `l` | Open |
| ←, Backspace or `h` | Go back |
| `/` | Filter this folder. When you're done typing, Enter keeps the filter and Esc clears it. |
| Space | Mark a file, or take the mark off |
| `x` | Extract the marked files. With no marks it's the file you're on. |
| `q` or Esc | Quit |

It's handy over SSH, or on a PC without a desktop.

## On a web page

vicerpf also runs inside a web page. There's no copy of it online, so you build it from [the source](https://github.com/0x000NULL/vicerpf) and open it on your own PC. You need Rust and Python.

In the source folder:

```bat
rustup target add wasm32-unknown-unknown
cargo build -p vicerpf-web --target wasm32-unknown-unknown --release
copy target\wasm32-unknown-unknown\release\vicerpf_web.wasm web\
python -m http.server -d web 8000
```

1. Open `http://127.0.0.1:8000/` in Firefox, Chrome or Edge.
2. Pick your game folder.
3. Pick your `names.txt` too if you want file names. It's in `%LOCALAPPDATA%\vicerpf` after [the first start](install.md#the-first-start).

You can preview files as text or bytes and extract them. Your files are read on your PC and nothing is uploaded.
