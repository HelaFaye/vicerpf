# Contributing to vicerpf

Fixes, features, translations and docs are all welcome. You don't need the game to build vicerpf or to run its tests.
I run your change on the game's files and in the game myself.

Looking for something small? Try the
[good first issues](https://github.com/0x000NULL/vicerpf/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22).

## 1. Get the tools

- [Rust](https://rustup.rs), the stable version. On Windows it also needs the C++ build tools from Visual Studio.
- Python 3 and Node.js, for the checks of the docs and the window

Windows, Linux and macOS all work.

## 2. Get the code

Fork the repository on GitHub, then:

```
git clone https://github.com/YOUR-NAME/vicerpf
cd vicerpf
git switch -c my-change
```

## 3. Change it and run the checks

```
cargo test --release --workspace --exclude vicerpf-py
python tools/doccheck.py --need-exe
python tools/wiki.py check --exe target/release/vicerpf
```

The first one builds vicerpf and runs its tests. The other two check the docs against the program you just built. On
Windows, the last path is `target\release\vicerpf.exe`.

If you changed the native app in `app/`, run its tests too. On Linux it needs `libasound2-dev`.

```
cargo test --release --manifest-path app/Cargo.toml
```

Where things are:

| Folder | What's in it |
|---|---|
| `src/` | The commands, the window and every file format |
| `src/lang/` | The window's translations, one JSON file per language |
| `core/` | Reading archives, as a library |
| `app/`, `web/`, `py/` | The native app, the web viewer and the Python module |
| `docs/` | The docs. The wiki's pages are in `docs/wiki/` |

## 4. Open the pull request

Push your branch and open a pull request against `main`. Say what it changes, why, and what you tried. If you
couldn't try it on the game's files or in the game, say that. It's fine.

- One topic per pull request.
- A fix comes with a test that fails before it and passes after it. Make up the test's data. Never commit the game's
  files, or parts of them.
- For something big, open an issue or ask in the [Discord server](https://discord.gg/JMUHz5CDF3) first. Someone may
  already be on it.
- Pull requests made with an AI coding agent are fine. Say so in the text.
- On your first pull request, GitHub's checks wait until I start them.

## What I do

I review it, rebase it, write the changelog line and test it in the game. You stay the author of your commits. If
something has to change, I'll say what, or fix it myself if it's small.

## Bugs and questions

Open an [issue](https://github.com/0x000NULL/vicerpf/issues) with the command you ran and everything it printed. For
the mod loader, attach `mods\vicerpf_mods.log`. Questions go in the [Discord server](https://discord.gg/JMUHz5CDF3).

Your code goes in under the repository's [MIT licence](LICENSE).
