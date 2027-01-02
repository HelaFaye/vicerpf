# Use it from Rust or Python

You can read the game's archives from your own program, without running `vicerpf.exe`. Both packages read the keys from your own copy of the game. Nothing from the game is in them.

## Python

You need Python 3.8 or newer.

```bat
pip install vicerpf
```

There are ready packages for Windows x64, Linux x64 and arm64, and macOS.

```python
import vicerpf

a = vicerpf.Archive(r"D:\Games\GTA6\common.rpf")
print(len(a))                          # 418
print(a.entries()[0]["name"])          # data/tune/catchingtunables.meta
print(a.read("data/version.txt"))      # the file, as bytes
```

| Call | What it gives |
|---|---|
| `vicerpf.Archive(path, exe=None, names=None)` | An open archive. It looks for the game's `.exe` in the folders above the archive, and uses vicerpf's name list if you built one. |
| `len(a)` | The number of files in it |
| `a.entries()` | A list with one `dict` per file: `name`, `hash`, `type`, `size`, `stored`, `encrypted`, `archive` |
| `a.read(name)` | One file, unpacked, as bytes |
| `a.open(name)` | An archive inside this one, as another `Archive` |
| `vicerpf.name_hash(name)` | The two hashes of a name, the 64-bit one first |
| `vicerpf.find_exe(path)` | The game's `.exe` in a folder above `path` |

An archive inside an archive works the same way:

```python
data = vicerpf.Archive(r"D:\Games\GTA6\data.rpf")
credits = data.open("data/credits/credits.rpf")
print(len(credits))                    # 156
```

Build [the name list](names.md) first. Without it many files show a number where the name should be.

## Rust

The crate is [`vicerpf-core`](https://crates.io/crates/vicerpf-core). It's the code `vicerpf.exe` itself runs on.

```bat
cargo add vicerpf-core
```

```rust
use vicerpf_core::{exe::Exe, rpf::Archive};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let exe = Exe::load(r"D:\Games\GTA6\game_scarlett_master.exe".as_ref())?;
    let a = Archive::open(&exe, r"D:\Games\GTA6\common.rpf".as_ref())?;
    for e in &a.entries {
        let bytes = a.read(&exe, e)?;
        println!("{:016x} {}", e.name, bytes.len());
    }
    Ok(())
}
```

The [crate's own pages](https://docs.rs/vicerpf-core) list everything else in it.

## Limits

- The Python package only reads. To convert or change files from Python, run `vicerpf.exe` and [read its JSON](../TOOLS.md).
- There's no ready Python package for Windows on ARM.
- Both are MIT licensed.
