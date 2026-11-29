# rf: research notes (fonts, libraries, packaging, feature gap, Claude integration)

Compiled 2026-11-29 from three research agents (web research, GitHub first). Versions and
dates were read from crates.io or the project's own pages that day. Items marked
**unverified** were not confirmed from a source. Nothing here is legal advice.

## Summary

- **Scope.** Replicating Figma entirely is a multi-year, multi-person effort. A realistic
  solo target is a credible vector editor with Figma-style layout.
- **Fonts.** Bundle about ten open-licensed variable font families (roughly 8–12 MB), keep
  system fonts enabled, and add download-on-demand later.
- **Libraries.** Free Rust crates cover images, SVG, PDF, auto layout, clipboard, colour and
  spatial indexing. Components, snapping and the pen tool's editing feel are custom work.
- **Packaging.** GitHub Actions builds an Inno Setup installer and a portable ZIP on each
  version tag, at zero cost. The app stays unsigned, so Windows shows a warning.

---

## 1. Fonts

### Recommended approach

1. Bundle a curated set of OFL-licensed variable fonts and register them at startup.
2. Keep system fonts available alongside them.
3. Later, add an optional catalogue that downloads fonts on demand and caches them locally.

### Curated set

Only the Inter, Source Sans and Plex Mono sizes were confirmed; the rest are estimates.

| Family | Role | Approx. size |
|---|---|---|
| Inter variable (roman + italic) | UI sans | 0.88 MB + 0.91 MB (confirmed) |
| IBM Plex Sans variable | Alternative sans | ~1 MB |
| Source Sans 3 variable | Sans | ~0.8 MB zip (confirmed) |
| Roboto or Roboto Flex | Sans | ~1 MB |
| Source Serif 4 variable | Serif | ~1 MB |
| Playfair Display | Display serif | ~0.3 MB |
| JetBrains Mono | Mono | ~0.3 MB |
| IBM Plex Mono variable | Mono | 1.2 MB zip (confirmed) |
| Bebas Neue or Oswald | Display | < 0.2 MB |
| Noto Sans (Latin, Greek, Cyrillic) | Fallback | ~0.8 MB |

Check each family's licence file before bundling. Inter and JetBrains Mono were confirmed
as OFL 1.1; the IBM Plex, Source and Roboto licences were not fetched.

### Where to get them

| Source | Licence | Notes |
|---|---|---|
| [google/fonts](https://github.com/google/fonts) | Mostly OFL, some Apache 2.0 and UFL | ~3.4 GB repository; variable fonts included |
| [rsms/inter](https://github.com/rsms/inter) | OFL 1.1 | v4.1 |
| [IBM/plex](https://github.com/IBM/plex) | **Unverified** (believed OFL) | Variable releases exist |
| [Noto](https://github.com/notofonts/notofonts.github.io) | OFL | 150+ script repositories |
| [Fontsource](https://fontsource.org/docs/api/introduction) | Fonts keep their own licences | Free API, no key; 2,500 requests per 10 s |
| Fontshare | **Terms not read** | Avoid until checked |

### Licence obligations (OFL 1.1)

- Ship the licence text and copyright notices with the app. A credit in the interface is
  good practice but not required.
- Fonts may be bundled with software but not sold on their own.
- Documents and exports made with the fonts are not covered by the OFL.
- Subsetting counts as modification. A font with a Reserved Font Name must be renamed if
  modified, and many WOFF converters do not preserve what the licence requires.

Sources: [OFL text](https://openfontlicense.org/open-font-license-official-text/),
[OFL FAQ](https://openfontlicense.org/ofl-faq/).

### Do not bundle

| Fonts | Why |
|---|---|
| Windows fonts (Segoe UI and others) | Windows terms bar redistribution ([Microsoft font FAQ](https://learn.microsoft.com/en-us/typography/fonts/font-faq)) |
| Apple San Francisco | Licence bars embedding in software ([Apple](https://developer.apple.com/fonts/)) |
| Adobe Fonts | Embedding in apps not permitted ([Adobe](https://helpx.adobe.com/fonts/using/font-licensing.html)) |

### Loading fonts in the app (parley 0.13, fontique 0.13)

- `Collection::register_fonts(data, None)` registers every font in a file's bytes.
- `Collection::load_fonts_from_paths(paths)` loads from an install folder.
- `Collection::family_names()` gives the list for a font picker.
- `FontInfo::axes()` returns variable-font axes (`tag`, `min`, `max`, `default`).
- **Unverified:** how to construct the `Blob` passed to `register_fonts`.

---

## 2. Libraries for missing features

| Capability | Crate | Licence | Latest seen | Effort | Main risk |
|---|---|---|---|---|---|
| Pen tool and paths | `kurbo` (already used) | MIT/Apache | 0.13.1 | Medium | Handle editing and hit-testing are custom |
| Boolean operations | `linesweeper`; `i_curve` | MIT/Apache; MIT | 0.5.0; 0.2.1 | Medium | `linesweeper` is early beta and its GitHub repo is archived |
| Image decoding | `image` | MIT/Apache | 0.25.10 | Small | — |
| SVG import | `usvg`, `resvg` | MIT/Apache | 0.49.0; 0.50.0 | Medium | Mapping to editable nodes is custom; SVG export is hand-written |
| PDF export | `krilla` | MIT/Apache | 0.8.2 | Medium | — |
| Shadows and blur | `vello_gpu` (newer renderer) | MIT/Apache | 0.4.0 | Medium–large | The renderer in use (`vello` 0.12) has no blur or filters |
| Auto layout | `taffy` | MIT | 0.15.1 | Medium | Mapping hug/fill and constraints onto flexbox |
| Components, variables | None | — | — | Large | Pure data-model design |
| Spatial index | `rstar` | MIT/Apache | 0.14.0 | Small | Guides and rulers are custom |
| Colour | `color` | Apache/MIT | 0.3.3 | Small | Eyedropper needs custom Windows code |
| Clipboard | `arboard` | MIT/Apache | 3.7.0 | Small | Node copy format is custom |
| Collaboration | `loro`, `yrs`, `automerge` | MIT | 1.19.1; 0.28.2; 0.12.0 | Large | Retrofitting a tree onto a CRDT |
| Scripting | `rhai` | MIT/Apache | 1.27.0 | Small–medium | — |

**Unverified:** whether `linesweeper` 0.5 targets `kurbo` 0.13, and whether each crate
builds cleanly on Windows with the MSVC toolchain.

### Suggested order

1. Images, gradients and opacity
2. Clipboard and spatial index
3. Pen tool
4. SVG import and export
5. Snapping and smart guides
6. Boolean operations
7. Auto layout
8. Shadows and blur
9. PDF export
10. Components and variables
11. Collaboration and scripting

### Reference editors

| Project | Licence | What to learn | Copying code |
|---|---|---|---|
| [Graphite](https://github.com/GraphiteEditor/Graphite) | Apache 2.0 | Closest match: Rust, same geometry and graphics crates; booleans, snapping, SVG import | Allowed with attribution (**unverified** reading) |
| [Penpot](https://github.com/penpot/penpot) | MPL 2.0 | Components, tokens, variants | Copied files stay MPL |
| Inkscape | GPL (**unverified**) | Path tools, booleans | Behaviour only |
| [Excalidraw](https://github.com/excalidraw/excalidraw) | MIT | Interaction polish, export | Allowed |
| [desigma](https://github.com/deepfounder-ai/desigma) | MIT/Apache | A solo-scale Rust Figma clone as a feature checklist | Allowed |

### Importing `.fig` files

Small open-source parsers exist (`kiwi-schema`, `figma2json`, `openfig-core`), but the
format is undocumented. [Figma's terms](https://www.figma.com/legal/tos/) bar reverse
engineering of its services; whether that covers reading a local file was not determined.
Settle that before building an importer.

---

## 3. Packaging and distribution

### Recommended path

- A GitHub Actions workflow runs on each `v*` tag, builds on `windows-latest`, and attaches
  two files to a GitHub Release: an Inno Setup installer and a portable ZIP.
- GitHub-hosted runners are free for public repositories
  ([GitHub docs](https://docs.github.com/en/billing/concepts/product-billing/github-actions)).

| Tool | Produces | Verdict |
|---|---|---|
| Inno Setup 6.7 / 7.1 | Setup `.exe`; non-admin installs; arbitrary files | **Recommended** |
| Portable ZIP | No install, no file association | **Fallback** |
| `dist` (cargo-dist) 0.34 | Full workflow; MSI installs per machine | Extra files need hand-edited WiX |
| `cargo-packager` 0.11.8 | NSIS `.exe`, MSI | No release in a year |
| `cargo-wix` 0.3.9 | MSI | Needs WiX installed in CI |
| MSIX | Store package | Must be signed |
| winget, Scoop | Manifests pointing at the release | Add after the first release |

**Unverified:** that Inno Setup handles `.rf` file association and per-user installs
without an administrator prompt.

### Code signing

- An unsigned app triggers "Windows protected your PC"; the user clicks "Run anyway"
  ([Microsoft](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)).
- A self-signed certificate behaves like no signature.
- **SignPath Foundation** signs open-source projects for free, subject to an OSI licence,
  active maintenance, a published signing policy and manual approval. Approval is not
  guaranteed.
- **Azure Artifact Signing** is about $10 a month and limited to the US and Canada for
  individuals.

### Checklist

1. Add an icon, version info and a DPI-aware manifest with `winresource`.
2. Add `#![windows_subsystem = "windows"]` and write errors to a log file.
3. Link the C runtime statically (`+crt-static`).
4. Set the release profile: thin LTO and stripped symbols.
5. Bundle the fonts and their licence files.
6. Generate a third-party licences file with `cargo-about`.
7. Write the Inno Setup script, including the `.rf` association.
8. Fall back to a software graphics adapter, then a message box, when no GPU adapter works.
9. Write the tag-triggered release workflow.
10. Tag `v0.1.0` and test on a clean machine.
11. Publish SHA-256 sums and a note about the SmartScreen warning.
12. Apply to SignPath Foundation; submit winget and Scoop manifests.

---

## 4. Offline feature gap against Figma

From Figma's public help pages and plugin API reference. Effort and value ratings are the
research agent's estimates; it judged rf's state from the README, not the code.

- Nearly all of Figma's single-user editor can run offline. Collaboration, comments, cloud
  libraries and AI features cannot.
- About 39 offline-feasible features are missing or partial in rf: roughly a third small,
  40% medium, a quarter large.

### Recommended releases

| Release | Theme | Features |
|---|---|---|
| 1 | Daily-use basics | Copy/paste, Alt-drag duplicate, deep-select keys; align, distribute, flip; text spacing, case and auto-resize; gradients, opacity, blend modes, multiple fills |
| 2 | Precision and interchange | Snapping, smart guides, distance labels; stroke options (dashes, caps, joins, alignment); image import and image fills; SVG import/export and export settings |
| 3 | Structure and vectors | Pen tool; nested frames, clipping, constraints; boolean operations; shadows and blur |

Auto layout follows release 3, then components. Both are large.

### Behaviours that make an editor feel like Figma

1. Snapping to edges and centres with guide lines; Alt shows distances to another layer
   ([help](https://help.figma.com/hc/en-us/articles/360039956974)).
2. Nested selection: click selects the top-level parent, double-click or Enter steps in,
   Ctrl-click picks the deepest layer
   ([help](https://help.figma.com/hc/en-us/articles/360040449873)).
3. Alt-drag to duplicate (**unverified** from the pages read).
4. Auto layout and constraints
   ([auto layout](https://help.figma.com/hc/en-us/articles/360040451373),
   [constraints](https://help.figma.com/hc/en-us/articles/360039957734)).
5. Consistent modifier keys: Shift snaps rotation to 15°, Ctrl or Shift toggles aspect lock
   ([help](https://help.figma.com/hc/en-us/articles/360039956914)).

### Skip

Collaboration and cloud features; video fills; glass, noise and texture effects; vector
networks; a `.fig` importer.

---

## 5. Letting Claude edit rf documents (MCP)

### Recommendation

Build one tool layer over the editor's existing undoable commands, and ship it in this order:

| Step | What | Result |
|---|---|---|
| 1 | `rf-mcp`, a headless stdio server working on a `.rf` file | Usable from Claude Code immediately; renders PNGs so Claude can check its work |
| 2 | A local server inside the running app | Edits appear live, Ctrl+Z undoes them, Claude can request a canvas screenshot |
| 3 | A stdio proxy to the app's server | Lets the Claude desktop app reach the live server |

- Stdio servers are documented for both Claude Code and the Claude desktop app.
- **Not confirmed:** that the desktop app can use a local HTTP server directly.
- claude.ai custom connectors are remote-only and cannot reach a local app.

### Proposed tools (14)

| Group | Tools |
|---|---|
| Read | `doc_summary`, `get_tree`, `get_nodes`, `get_selection` |
| Edit | `create`, `update`, `arrange`, `delete`, `duplicate`, `set_selection`, `undo_redo` |
| Output | `render` (returns an image), `export` |
| Batch | `batch`: several operations as one labelled undo step |

### Security checklist for the in-app server

- Off by default, with a switch and an indicator in the app.
- Bind to 127.0.0.1 only, on a random port, with a per-run token.
- Reject requests with a missing or wrong `Origin` or `Host`.
- Cap request size, operations per batch and text length.
- Validate all input the same way file loading does.
- No code execution; file access only inside the document's folder.

### Setup as documented (read 2026-11-29)

- Claude Code: `claude mcp add rf -- <path>\rf-mcp.exe --file <path>\x.rf`
  ([docs](https://code.claude.com/docs/en/mcp)).
- Claude desktop app: add an `mcpServers` entry to `claude_desktop_config.json`, then fully
  restart the app ([docs](https://modelcontextprotocol.io/docs/develop/connect-local-servers)).

Library: [`rmcp`](https://github.com/modelcontextprotocol/rust-sdk) 3.12.0 (Apache 2.0),
the official Rust SDK, which needs the tokio runtime.
**Unverified:** whether Claude Code displays images returned by a tool.
