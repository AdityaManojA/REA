# rf-mcp

A stdio [Model Context Protocol](https://modelcontextprotocol.io) server that lets an AI
assistant (any MCP client) read and edit one rf `.rf` design file through typed tools.
The tool logic lives in `rf-mcp-core` (synchronous, no MCP or async dependencies).

Build: `cargo build -p rf-mcp --release` → `target/release/rf-mcp` (`rf-mcp.exe` on Windows).
Run: `rf-mcp --file <path.rf> [--create]` (`--create` makes a new document with one white
800×600 artboard when the file does not exist).

## Tools

Ids look like `"1:23"`. Coordinates are world units (pixels at 100%), origin top-left,
y down; `x, y, w, h` is a node's world-space bounding box.

| Tool | Kind | What it does |
|---|---|---|
| `doc_summary` | read | file, unsaved flag, artboards, counts, undo/redo state |
| `get_tree` | read | paged depth-first node rows (`root`, `depth` ≤ 6, `cursor`, `limit` ≤ 500) |
| `get_nodes` | read | full properties of up to 50 nodes |
| `get_selection` / `set_selection` | read / edit | selection ids and bounds; select (not an undo step) |
| `create` | edit | rect, ellipse, line or text with fill, stroke, radius, text props |
| `update` | edit | bounds, rotation, radius, fill, stroke, name, visibility, lock, text |
| `arrange` | edit | move by `dx, dy`, restack (`z`), or move into a frame/group |
| `delete` / `duplicate` | edit | delete (unknown ids reported) / copy with offset |
| `undo_redo` | edit | undo or redo 1–50 steps |
| `batch` | edit | up to 200 edits as ONE undo step, all-or-nothing; `"$N"` = id made by op N |
| `render` | read | PNG image (longest side ≤ 1568 px) of the document or a node |
| `save` / `export_png` | file | save the `.rf` file / write a PNG inside the document's folder |

Not yet: creating frames/artboards, editing line end points directly.

## Safety

- Every input is validated: strict ids and `#RRGGBB[AA]` colours, finite numbers only,
  sizes 0..1e6, coordinates ±1e7, bounded text, names, id lists, batch size and node count.
- Every edit is one undo step; a failing edit or batch is rolled back completely, and the
  document must pass the same validation as file loading.
- No code execution, no shell, no network. Files are written only to the document itself,
  its `<name>.rf.unsaved` recovery file, and PNGs inside the document's folder (absolute
  paths, `..` and symlinks leading outside are rejected).
- Nothing is saved automatically: only `save` writes the file. On a clean shutdown with
  unsaved changes the server writes `<name>.rf.unsaved` and logs it to stderr.
- stdout carries only protocol messages; logs go to stderr.

## Client setup

Command-line MCP clients (an `mcp add`-style command):

    <client> mcp add rf -- <path>\rf-mcp.exe --file <path>\design.rf

Desktop MCP clients that read an `mcpServers` JSON config (restart the client afterwards):

    { "mcpServers": { "rf": {
        "command": "C:\\path\\to\\rf-mcp.exe",
        "args": ["--file", "C:\\path\\to\\design.rf"] } } }

Note: the rf app does not yet reload a file changed by the server; reopen the file in
the app after `save`. A live server inside the app is planned.
