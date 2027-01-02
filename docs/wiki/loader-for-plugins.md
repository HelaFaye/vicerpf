# Ask the mod loader which files it added

This is for people who write `.asi` or `.dll` plugins. The mod loader can tell your plugin which [loose stream files](loose-files.md) it gave the game. ViceHook uses this to list the animations people added.

You need the mod loader v0.2.2 or newer.

## Get the function

```c
#include <windows.h>
#include <stdint.h>

struct vicerpf_stream_file {   // 280 bytes, x64
    char     name[256];
    uint32_t hash;
    uint32_t type;
    uint64_t key;
    uint32_t index;
    uint32_t flags;
};

typedef uint32_t (*stream_files_fn)(struct vicerpf_stream_file* out, uint32_t max);

static stream_files_fn find_stream_files(void) {
    HMODULE loader = GetModuleHandleW(L"vicerpf_mods.dll");
    return loader ? (stream_files_fn)GetProcAddress(loader, "vicerpf_stream_files") : NULL;
}
```

Call `find_stream_files` once the game runs, not while your DLL loads. The loader may not be there yet at that point. It gives null when the loader isn't there or is too old. Your plugin should go on without it.

## Call it

It writes up to `max` records to `out` and returns how many files there are. With `max` 0 it only counts:

```c
uint32_t count = stream_files(NULL, 0);
```

You can call it from any thread at any time.

## What's in a record

| Field | At byte | What it is |
|---|---|---|
| `name` | 0 | The file name without its folder or ending, in UTF-8. It ends in a 0 and is cut at 255 bytes. |
| `hash` | 256 | The game's 32-bit hash of the name. It's 0 for a model. |
| `type` | 260 | The game's number for the kind of file. 67 is a clip dictionary. |
| `key` | 264 | The game's 64-bit hash of the name |
| `index` | 272 | The number the game streams the file by |
| `flags` | 276 | 1: it replaced a game file. 2: it was added as new. 3: it was added, then a game file with its name came. |

[Names and hashes](names.md) explains the two hashes.

## Limits

- It returns 0 until the game has registered its files, so ask again later in the start.
- A file the loader refused, or one that's still waiting, isn't in the list.
- Check that your record is 280 bytes, for example with `static_assert`. The function doesn't tell you its layout.
- Files from rebuilt archives and other loose files aren't in the list, only the ones in a `stream` folder.
