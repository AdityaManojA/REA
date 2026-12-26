# rf roadmap to first release

Goal for the first release: cover almost all of Figma Design's single-user editing
features, plus developer handoff (inspect and code export), running fully offline.

Out of scope: community, cloud collaboration, comments, cloud libraries, accounts,
FigJam, Slides. Waves 11–13 go past the first release: local libraries, a browser build
and collaboration over a local network.

Status key: **Done**, **In progress**, **Planned**. Effort: S (≤ 2 days), M (≤ 2 weeks),
L (> 2 weeks) for one developer; estimates, not commitments.

## Done

| Area | Features |
|---|---|
| Canvas | Pan, zoom, fit, render on demand, artboards |
| Shapes | Rectangle (corner radius), ellipse, line, text |
| Editing | Select, marquee, move, resize, rotate, nudge, duplicate, delete, undo/redo |
| Appearance | Fills and strokes (solid, linear, radial, angular gradients; up to 16 each), layer opacity, blend modes |
| Text | Nine bundled font families, font picker, weight, italic, size, alignment, wrapping |
| Interface | Toolbar, top bar, properties panel, layers list (select, hide, lock, rename) |
| Files | Save and open `.rf`, PNG/JPG/SVG/PDF export and export settings, image and SVG import, open a file passed on the command line |
| Packaging | Icon, log file, software-graphics fallback, installer script, CI on Windows and Linux |

## Wave 1 — daily-use basics

| Feature | Effort | Status |
|---|---|---|
| Copy, cut, paste, paste in place | S | Done |
| Alt-drag duplicate | S | Done |
| Deep select, enter and exit groups, Tab between siblings | S | Done |
| Align and distribute | S | Done |
| Flip, aspect-ratio lock while resizing | S | Done |
| Bring forward, send backward, group, ungroup | S | Done |
| Zoom shortcuts | S | Done |
| Headless MCP server (`rf-mcp`) for AI assistants | M | Done |
| Gradients (linear, radial, angular), layer opacity, blend modes | M | Done (on-canvas gradient handles planned) |
| Multiple fills and strokes per node | S | Done |
| Text: line height, letter and paragraph spacing, case, underline, auto-resize modes | S | Done |
| Frame tool (artboards and nested frames) | S | Done |
| Polygon and star tools; per-corner radius | S | Done |
| Arcs, pies and donuts on ellipses | S | Done (wave 8) |
| Pages | S | Done (add, duplicate, delete, rename, reorder, background; per-page guides and view; files from before pages load as one page) |

## Wave 2 — precision and interchange

| Feature | Effort | Status |
|---|---|---|
| Snapping, smart guides, distance labels | M | Done (snap to siblings, parent frame, guides, frame grid; equal spacing; Alt measurements; pixel grid) |
| Rulers, user guides, layout grids | M | Done (uniform grids only; column and row grids planned) |
| Stroke options: inside/centre/outside, dashes, caps, joins, miter limit | M | Done |
| Arrowheads on lines and open paths (line, triangle, circle, square) | S | Done |
| Per-side stroke widths on square-cornered rectangles | S | Done (not dashed) |
| Image import and image fills (fill, fit, crop, tile) | M | Done (place, drop, paste; crop has no on-canvas handles yet) |
| SVG import as editable vectors; SVG export | M | Done (text, clip paths, masks, filters, patterns skipped on import) |
| Export settings per node: scales, JPG, PDF | M | Done (PDF is vector with real text; shadows and blur are left out and reported as warnings) |
| Find and replace, quick-actions palette, local version snapshots | S | Done (plain text, no regex) |
| Live MCP server inside the app (edits appear on the canvas) | M | Done (`rf-mcp --connect` bridge for stdio clients) |

## Wave 3 — structure and vectors

| Feature | Effort | Status |
|---|---|---|
| Nested frames, clip content, reparenting by drag, sections | M | Done except sections (layers list drag to reorder or nest) |
| Constraints | S | Done (left, right, both, centre, scale per axis; through groups and nested frames) |
| Pen tool and point editing | M | Done (corner and smooth points, close, finish; edit mode: move points and handles, Alt breaks symmetry, insert on a segment, delete, corner/smooth toggle; one path per vector node, no vector networks) |
| Boolean operations (union, subtract, intersect, exclude) | M | Done, destructive (the result replaces the inputs as one vector; curves flattened within 0.01 and refitted); flatten and outline stroke too; live boolean groups planned |
| Masks | M | Done (shape outline, not alpha; clips the layers above it in its parent; window, PNG, MCP render, hit-testing, SVG as `<clipPath>`) |
| Drop shadow, inner shadow, layer blur, background blur | M–L | Done (up to 8 per node, in the window, PNG export, MCP render and SVG where filters match; background blur is stored and editable but not drawn yet) |
| On-canvas text editing with a caret; mixed styles in one text layer | L | Done (caret, selection, keyboard, clipboard, in-edit undo, input methods; style runs in files and MCP; bidi caret movement basic) |

## Wave 4 — layout system and reuse

| Feature | Effort | Status |
|---|---|---|
| Auto layout (direction, gap, padding, hug/fill/fixed, wrap, min/max) | L | Done (nested, absolute children, text hug, Shift+A wrap, drag to reorder, live resize preview, MCP `layout` / `item`; groups, vectors and rotated layers keep their size; wrap horizontal only) |
| Colour, text and effect styles | M | Done (paint, text and effect styles in the file; the Local styles list groups by `/` and creates, renames, edits and deletes; a picker beside Fill, Stroke, Text and Effects; editing a style updates every user on every page in one undo step, a manual edit of a linked property detaches it; MCP `list_styles`, `create_style`, `update_style`, `delete_style` and `style` on update) |
| Components, instances, overrides, variants | L | Done (main components, instances on any page synced in one undo step, overrides, nested instances, detach, swap, reset, Assets list, MCP tools; minimal variants: "Prop=Value" mains in a set frame with a dropdown per property); component properties planned |
| Variables with modes | L | Done (colour, number, string and boolean variables in collections with modes; bind solid fill and stroke colours, width, height, gap, padding, corner radius, opacity, stroke width, font size, text and visibility; a mode per frame, inherited by what is inside; Variables window; MCP tools; no aliases between variables, no opacity or number units, no variable-driven prototypes) |

## Wave 5 — fixes and developer handoff

Done 2026-12-05.

| Feature | Effort | Status | Reference |
|---|---|---|---|
| Exact curve booleans: replace the flatten-and-refit `i_overlay` path | S–M | Done; `i_overlay` removed | `linesweeper` 0.5 (MIT/Apache, same kurbo 0.13 as rf) |
| PDF export (vectors, gradients, images, clips, masks, selectable text, effects as rasters) | M | Done except effects (shadows and blur are reported as left out) | `krilla` 0.8 (MIT/Apache); FigCraft `crates/pdf` |
| Inspect mode: a read-only canvas, sizes, positions from the parent frame, spacing, colours (hex, RGB, HSL), typography, with their styles and variables | M | Done (Shift+D) | FigCraft `docs/dev-mode-parity.md` |
| Redlines on hover between the selection and another layer, its parent or a guide; auto layout padding and gaps | S | Done except guides | |
| Copy as CSS (px or rem, layered backgrounds for several fills, rotation, blend modes, gradients) | S | Done | |
| Code export for a frame (HTML and CSS); auto layout as flexbox | M | Done; vectors and booleans go out as SVG images, masks are left out | |
| Assets list for handoff: layers with export settings, icons as SVG, images as PNG | S | Done (images keep their original format) | |
| Annotations and dev links (a note, a URL) on layers | S | Done; links can't be opened by clicking yet | |
| Ready-for-handoff status on top-level frames, "changed since" marker | S | Done | |

## Wave 6 — prototyping

Done 2026-12-05. Playable headless too, through the MCP tools `prototype_play`, `prototype_input` and `prototype_state`.

| Feature | Effort | Status |
|---|---|---|
| Connections drawn on the canvas, interaction editor, several actions per interaction | M | Done; connection colours are presets only |
| Triggers: click, drag, hover, press, mouse enter/leave/down/up, after delay, key | M | Done; Esc is kept for closing the presenter |
| Actions: navigate, back, scroll to, open link, open/swap/close overlay, change to (variants) | M | Done; open link shows the URL to copy (no browser yet); change to skips nested instance copies |
| Transitions (instant, dissolve, smart animate, move, push, slide) and easing (presets, cubic bezier, springs) | M | Done; smart animate shows the destination's visibility, text, gradients and images |
| Overlays (position, background, close on outside click), scrolling frames (fixed and sticky layers) | M | Done; no momentum scrolling |
| Flows and starting points; presenter window with device frames and scale | M | Done; the presenter replaces the editor in the same window; device bodies don't resize the frame |
| Interactive components (instances play their variant's interactions) | S | Done |
| Set variable, set variable mode, conditionals with expressions | M | Done |

## Wave 7 — assistant panel

Done 2026-12-05. An assistant inside rf that edits the open document through the same tools
the MCP server offers, so anything it does is one undo step and shows live. It uses Claude
through Anthropic's API with your own key (kept in the system's credential store). Local
models were dropped by decision: Claude only.

| Feature | Effort | Status |
|---|---|---|
| Chat panel beside the canvas: ask for changes in plain words; it plans, calls rf's tools in-process and reports what changed; stop button; every turn one undo step | M | Done |
| Model settings: Claude model (Opus, Sonnet, Haiku or any id) and your API key, stored in the OS credential store | S | Done; not yet run against the real API |
| Context it sees: the selection, the page tree, styles, variables and components (summaries, not the whole file), and on request a rendered image of the selection | S | Done |
| Quick actions on the selection: rename layers sensibly, turn into auto layout, make responsive, generate placeholder copy, suggest a colour palette, check contrast | M | Done |
| Generate from a description or a screenshot: frames with auto layout, using the document's own styles, variables and components | L | From a description: done through chat; from a screenshot: planned (pasting images into the chat) |
| Explain and inspect: answers questions about the design ("what's inconsistent here?", "which colours aren't from styles?") | S | Done |
| Safety: shows each tool call; asks before deleting many layers or editing other pages; never touches files outside the document | S | Done |

## Wave 8 — depth on waves 3 and 4

Done 2026-12-05 (1,006 tests).

| Feature | Effort | Status |
|---|---|---|
| Component properties: boolean, text, instance swap (preferred values), variant; exposed nested instances; descriptions | M | Done (variant values only on outer instances; while a property value is set it wins over a direct override of the bound layer) |
| Push instance changes to the main; go to main; restore a deleted main | S | Done (deleting a main keeps its instances linked; restore rebuilds the layers but not the old property definitions; push writes overrides, not property values) |
| Variable aliases, scopes, groups; variables inside styles | M | Done (style colours bind in the UI for paint styles; effect styles through MCP and the editor only) |
| Variables import and export as JSON (design tokens) | S | Done (W3C format, one file per collection, modes as top-level keys; colours are 8-bit hex) |
| Auto layout: vertical wrap, auto gap (space between), text baseline alignment, on-canvas padding and gap handles, strokes included in layout | M | Done (baseline is approximate, 0.8 em; strokes in layout counts children's strokes only; grids get padding handles only) |
| Grid auto layout (fixed / hug / `fr` tracks, spans) | M | Done (spanning children don't size hug tracks; `fr` tracks have no minimum) |
| Layout grid styles; column and row layout grids | S | Done (up to 8 grids per frame; snapping to column and row edges) |
| Sections | S | Done (top level only; select by outline or the layers list) |
| Background blur drawn (stored today, not drawn) | M | Done in the window, PNG export, MCP render and presenter; SVG still leaves it out; drawn before the layer's own opacity |
| Arcs, pies and donuts on ellipses (from wave 1) | S | Done |
| PDF export: shadows and blur as images; dev links open in the browser on click (from wave 5) | S | Done (effects rendered at 216 dpi; a warning only when no graphics adapter is available); prototype open link opens the browser too |
| Code export as React components with Tailwind classes (next to HTML + CSS) | M | Done (one component per exported frame; arbitrary values, no matching to Tailwind's scale) |

## Wave 9 — interchange

Done 2026-12-25 except where a row says otherwise.

| Feature | Effort | Status | Reference |
|---|---|---|---|
| Figma REST API file JSON import (documented public format) | M | Done (pages, layers, paints, effects, text runs, auto layout, grids; instances become frames; no shared styles, variables or prototypes; tested on hand-written fixtures only) | `craft-figma-rest` |
| `.fig` import, read-only, best effort (after the REST JSON import) | L | Planned; blocked until the owner provides `.fig` files saved themselves (clean-room approach below) | `craft-fig`, `craft-kiwi` (clean-room) |
| Sketch import | M | Done (symbols as components; library symbols become frames; intersect/difference drawn as union) | `craft-sketch` |
| Penpot import and export | M | Done, best effort (uncompressed layout only; component links lost; export checked only by re-importing into rf) | `craft-penpot` |
| Fuller SVG import (text, clip paths, masks, filters, patterns) | M | Done (editable text; masks as outlines; drop shadow and blur filters; single-image patterns) | `craft-svg`, VectorCraft `crates/svg` |
| EPS, AI (PDF-compatible), DXF, EMF/WMF, PSD, Affinity import | L | PDF and PDF-compatible AI (text as outlines, no clipping), ASCII DXF and 8-bit PSD done; EPS, EMF/WMF and Affinity still planned | `craft-eps`, `craft-ps`, `craft-dxf`, `craft-metafile`, `craft-psd`, `craft-affinity` |

`.fig` approach (decided 2026-11-30; rf stays open source): read only, never write `.fig`;
written from files we saved ourselves, without inspecting Figma's app, and kept separate
from the REA desktop-shell analysis; no Figma code, schema files or docs copied; "Figma" not
used in rf's name or branding, with a "not affiliated with Figma, Inc." note beside the
feature. Expect the format to change without notice.

## Wave 10 — polish before release

Done 2026-12-25 except where a row says otherwise.

| Feature | Effort | Status | Reference |
|---|---|---|---|
| Spell check in text layers | M | Done (`spellbook`; no bundled dictionary because of its licence: uses a chosen .dic, rf's dictionaries folder or the system's) | `craft-proof` (Hunspell dictionaries) |
| Crash-safe saves | S | Done | `craft-atomic` |
| Colour picker models: HSL, HSB, OKLCH; eyedropper | S | Done | |
| Select-layer menu (every layer under the pointer); rotation origin handle | S | Done (right-click menu; drag outside a corner to rotate; Shift+O shows the origin) | |
| Rename several layers at once (match, numbering) | S | Done (Ctrl+R) | |
| Light and dark themes; resizable panels | S | Done (right-side panels resize; the toolbar stays fixed) | |
| Keyboard access and screen readers | M | Done (AccessKit, F6 between panels); not yet tried with a real screen reader | AccessKit |
| Print | S | Done (through a temporary PDF; `lp` on Linux and macOS prints without a dialog) | `craft-print` |
| One command registry shared by menus, shortcuts, the quick-actions palette and MCP, so every UI action is scriptable | M | Done (`list_commands`, `run_command` in the live app; top-bar buttons keep their own tooltips) | FigCraft `crates/engine` |
| Icons and UI kits panel: open-licensed icon sets (Lucide, ISC; Phosphor, MIT), searchable, placed as editable vectors | M | Done for 225 Lucide icons; no Phosphor set or UI kits yet | Licences checked against `about.toml` before bundling |
| Accessibility checks: text contrast (WCAG AA / AAA) in Inspect mode; colour-blindness preview of the canvas | S | Done | |
| Auto-save and crash recovery: periodic background saves, restore offered after a crash | S | Done (every 2 minutes to rf's recovery folder) | `craft-atomic` |

## Wave 11 — reuse across files and media

Done 2026-12-25 except where a row says otherwise.

| Feature | Effort | Status |
|---|---|---|
| Local libraries: publish components, styles and variables from one `.rf` file, use them in others, update notices when the library changes | L | Done (every asset of a published file is shared; update resets overrides on replaced layers) |
| Image editing on image fills: crop, exposure, contrast, saturation, temperature, filters | M | Done for exposure, contrast, saturation, temperature and tint; on-canvas crop handles and filter presets planned |
| Prototype recording: play a flow and save it as MP4 or GIF | M | Done as GIF (no free MP4 encoder); the app records what plays by itself |
| Scripts panel: save, name and rerun MCP batches ("rename layers", "12-column grid") | S | Done (scripts saved in the document; one undo step per run) |

## Wave 12 — performance and platforms

Done 2026-12-26.

| Feature | Effort | Status |
|---|---|---|
| Large files: benchmark at 10,000+ layers; culling, cached layers and tiled rendering so editing stays smooth | M | Done (benchmark at 10k/25k/50k; viewport culling, fast hit-testing, virtual layers list, lighter settle; at 50k a frame at 100% builds in about 0.5 ms; zoomed out to everything still about 80 ms, per-artboard caching would be next; no tiled rendering needed) |
| macOS and Linux builds: packages, signing, CI release jobs | M | Done (Linux tarball, AppImage and .deb; macOS universal .app in a .dmg, ad-hoc signed, Developer ID and notarization when secrets exist; macOS in CI; not yet run on a real Mac) |
| rf in the browser: a WebAssembly build on WebGPU (files through the browser's file access) | L | Done (WebGPU only; open and download files; no live MCP server, assistant, collaboration, system fonts or recovery in the browser; checked in headless Chromium on a software adapter) |

## Wave 13 — bigger bets

Done 2026-12-26.

| Feature | Effort | Status |
|---|---|---|
| Code to design: import an HTML page or a React component as editable frames and auto layout | L | Done (HTML and CSS parsed by rf itself: cascade, flexbox, grid, tables, text runs, gradients, borders, shadows; React through rf's own React + Tailwind export, other components rendered to HTML first; no scripts, floats, pseudo-elements or transforms) |
| Collaboration over a local network: two or more people editing one file, no server or account | L | Done (one person hosts, others join with a code; host checks every change; per-person undo; cursors and selections shown; traffic not encrypted; the session ends when the host leaves) |

## Lowest priority

Vector networks, variable-width strokes, pencil and brush tools, glass, noise and texture
effects, video fills, text on a path, pattern fills, scripting and plugins (sandboxed
WebAssembly), Lottie export, Android vector drawable export.

## Reference projects

Three MIT/Apache-2.0 Rust projects from the same group, read 2026-11-30. Rows in the waves
above name what to reuse or read.

- [FigCraft](https://github.com/storytold/figcraft): the same product category as rf
  (alpha, about 2.3k commits, ~53% "ready for real work" by its own estimate). Its
  `docs/*-parity.md` files list Figma's features area by area with status; use them as the
  checklist when starting each wave. Its canvas renders on the CPU (tiny-skia); rf's GPU
  renderer is an advantage to keep.
- [VectorCraft](https://github.com/storytold/vectorcraft): an Illustrator-class editor.
  Reference for file importers and bidi text.
- [craft-libs](https://github.com/storytold/craft-libs): about 250 crates. Pin any git
  dependency to one `rev`; check each crate's own licence and dependencies before adding.

Ways of working worth copying from FigCraft: behaviour tests written from Figma's public
documentation, one case per documented rule; a generated menu-coverage checklist.

## Known technical risks

- Shadows and blur use a separate path (vello has no filters): rectangles use vello's blurred rounded rectangles, everything else is drawn off-screen and blurred by a small render-pass shader. Background blur draws the page behind the layer off-screen and blurs it; its cache key covers the whole page, so any edit on that page blurs it again.
- Boolean operations use `linesweeper` directly on the Bezier outlines, so results keep the inputs' curves (cut where they cross) instead of refitted polylines.
- The assistant panel is tested only against a stand-in for Anthropic's API; the first real run needs an API key on a user's machine.
- `.fig` is an unstable internal format; the importer will need upkeep when Figma changes it.
