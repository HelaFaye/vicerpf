# Use it from an AI agent

vicerpf has an MCP server. A program that speaks MCP can use it to look through the game's archives, and to write mod files if you let it.

| Command | What it does |
|---|---|
| `vicerpf mcp` | Starts the server for one game folder. Your MCP program runs this, not you. |

## Set it up

Most programs take settings like these:

```json
{
  "mcpServers": {
    "vicerpf": {
      "command": "D:\\Tools\\vicerpf\\vicerpf.exe",
      "args": ["mcp", "D:\\Games\\GTA6"]
    }
  }
}
```

Build [the name list](names.md) first, so the agent sees names.

## What it can do

| Tool | What it does |
|---|---|
| `list`, `info`, `find` | Look for archives and files |
| `read`, `convert` | Read a file, also as XML or JSON |
| `refs` | See what uses a file. It needs the [index](search.md#see-what-uses-a-file). |
| `hash` | Turn a name into its hashes |

With only the game folder it can't write anything.

## Let it write

Add an output folder to `args`:

```json
"args": ["mcp", "D:\\Games\\GTA6", "--out", "D:\\agent"]
```

Now it can also use `extract`, `check`, `pack` and `patch`, and `convert` can write files. It only writes in that folder. The folder can't be in the game folder.

It can't install a mod. Look at what it made, then [install it](install-a-mod.md) yourself.

## Without MCP

Most commands give JSON with `--json`. [Call it from a program](../TOOLS.md) has the exit codes and what the main ones give back.
