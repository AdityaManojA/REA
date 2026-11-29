# rf-mcp

[Model Context Protocol](https://modelcontextprotocol.io) servers that let an AI assistant
(any MCP client) read and edit rf designs through typed tools. The tool logic lives in
`rf-mcp-core` (synchronous; one tool table and dispatcher shared by both modes).

Build: `cargo build -p rf-mcp --release` → `target/release/rf-mcp` (`rf-mcp.exe` on Windows).

## Two modes

| Mode | How | What |
|---|---|---|
| Headless file | `rf-mcp --file <path.rf> [--create]` | Edits a `.rf` file without the app. `--create` makes a new document. Nothing is saved until the `save` tool; unsaved changes go to `<name>.rf.unsaved` on exit. |
| Live app | turn on **View > Assistant access** in rf, then `rf-mcp --connect` | Edits the document open in rf. Every edit appears on the canvas at once and is one undo step labelled `Assistant: …` (Ctrl+Z undoes it). `get_selection` is what the user has selected now; `get_viewport` / `set_viewport` what they are looking at. |

`--connect` is a stdio relay to the app's local server, for clients that only launch stdio
servers. It exits with "start rf and turn on Assistant access" when the app is not
running or access is off, and exits when the app closes.

## Tools

Ids look like `"1:23"`. Coordinates are world units (pixels at 100%), origin top-left,
y down; `x, y, w, h` is a node's world-space bounding box. Tools work on the current page.

| Tool | Kind | What it does |
|---|---|---|
| `doc_summary`, `get_tree`, `get_nodes` | read | overview; paged node rows; full properties |
| `get_selection` / `set_selection` | read / edit | the selection (not an undo step) |
| `create`, `update`, `arrange`, `delete`, `duplicate` | edit | one undo step each |
| `boolean` | edit | union / subtract / intersect / exclude layers into one vector (one undo step); `update` / `get_nodes` also carry `mask` |
| `repeat` | edit | `count` (1-200) copies of `sources`, each shifted by `dx, dy` from the previous, with per-copy `overrides`; one undo step; also a `batch` op |
| `batch` | edit | up to 200 edits as ONE undo step, all-or-nothing; `"$N"` = id made by op N; `reply` and `defaults` keep big builds cheap |
| `undo_redo` | edit | undo or redo 1–50 steps |
| `list_pages`, `set_page`, `add_page` | read / edit | pages |
| `render` | read | PNG image (≤ 1568 px) of the page or a node |
| `save`, `export_png`, `export`, `import_svg` | file | files inside the document's folder only |
| `get_viewport`, `set_viewport` | live only | the user's view |

### Building large screens cheaply

A long screen costs tokens twice: the ops you send and the reply you read back. Three tools of the
trade keep both small:

- `batch` `reply`: `"full"` (default) echoes every op's result; `"ids"` returns one entry per op
  (a created/updated id, a list of ids, or per-copy lists for `repeat`); `"none"` returns only
  `{label, ops, bounds}` (bounds of everything changed). Errors always name the failing op.
- `repeat` instead of N near-identical `create` ops:

      {"tool":"repeat","params":{"sources":["$1","$2"],"count":49,"dy":32,
        "overrides":[{"copy":1,"node":1,"set":{"text":{"content":"Row 2"}}}]}}

  `sources` are ids or `"$N"`; `node` is the index in `sources` (default 0); `set` takes what
  `update` takes (without `id`; x, y are absolute). Each copy goes just above the node it copies,
  in the same parent. Counts 1..=200, and the document node cap applies. In a batch, a repeat
  of one node by one copy gives a `"$N"` id.
- `batch` `defaults`: fields merged into every `create` op that does not set them, e.g.
  `{"fill":"#FFFFFF","text":{"font_size":14,"weight":500}}` (`text` applies to text nodes only;
  objects such as `text` and `stroke` merge one level deep; an explicit `null` is kept).

A 100-node table: 100 `create` ops with the full reply read back about 9.9 KB; two `create` ops
plus one `repeat`, with `reply: "none"`, read back 75 bytes.

In the app, an untitled document has no folder yet: the file tools ask the user to save
first. While the user drags on the canvas, edits are refused with a "retry" hint.

## Safety

- **Off by default.** Assistant access is a switch in the app (View menu or quick actions),
  asks for confirmation the first time in each run, shows a green dot while on, and is
  never remembered: every start of rf begins with it off.
- **This computer only.** The live server listens on `127.0.0.1` at a random port. Requests
  must carry `Host: 127.0.0.1:<port>` or `localhost:<port>` (defeats DNS rebinding) and no
  foreign `Origin` (web pages cannot reach it).
- **Per-run key.** A new 256-bit random token each time access is turned on, required as
  `Authorization: Bearer <token>`; it is written only to the discovery file (owner-only)
  and never logged.
- **Limits.** 2 MiB per request, 4 at a time, 30 s each, 50 requests per second; batches,
  ids, text and node counts are capped; every input is validated as file loading does.
- **No code execution, no shell, no network access.** Files are read and written only
  inside the document's folder (absolute paths, `..` and links leading out are rejected).
- Nothing is saved unless the `save` tool is called.

## Client setup

1. Command-line MCP clients (an `mcp add`-style command):

       <client> mcp add rf -- <path>\rf-mcp.exe --connect

   (or `-- <path>\rf-mcp.exe --file <path>\design.rf` for the headless mode)
2. Desktop MCP clients that read an `mcpServers` JSON config (restart the client afterwards):

       { "mcpServers": { "rf": {
           "command": "C:\\path\\to\\rf-mcp.exe",
           "args": ["--connect"] } } }

3. Clients that support local Streamable HTTP servers directly: while access is on, read
   `port` and `token` from the discovery file `%LOCALAPPDATA%\rf\mcp.json` (Linux:
   `~/.cache/rf/mcp.json`; macOS: `~/Library/Caches/rf/mcp.json`) and use
   `http://127.0.0.1:<port>/mcp` with header `Authorization: Bearer <token>`. The port and
   token change every time access is turned on.

`RF_MCP_DISCOVERY=<path>` makes `--connect` read another discovery file.
