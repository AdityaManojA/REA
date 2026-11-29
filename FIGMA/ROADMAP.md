# rf roadmap to first release

Goal for the first release: cover almost all of Figma Design's single-user editing
features, plus developer handoff (inspect and code export), running fully offline.

Out of scope: community, real-time collaboration, comments, cloud libraries, accounts,
AI features, FigJam, Slides.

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
| Files | Save and open `.rf`, PNG/JPG/SVG export and export settings, image and SVG import, open a file passed on the command line |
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
| Arcs, pies and donuts on ellipses | S | Planned |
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
| Export settings per node: scales, JPG, PDF | M | Done except PDF |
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

## Wave 5 — developer handoff ("code")

| Feature | Effort | Status |
|---|---|---|
| Inspect panel: sizes, spacing, colours, typography of the selection | M | Planned |
| Copy as CSS; copy as SVG | S | Copy as SVG and PNG done; CSS planned |
| Code export for a frame (HTML and CSS) | M | Planned |
| Prototype links between frames with a click-through preview | L | Planned |

## Lowest priority

Vector networks, variable-width strokes, pencil and brush tools, glass, noise and texture
effects, video fills, a `.fig` importer (undocumented format; legal question open),
scripting and plugins.

## External crates to evaluate later

[craft-libs](https://github.com/storytold/craft-libs) (MIT / Apache-2.0) — Rust workspace of shared libraries for design apps. Worth revisiting when the features they cover come up:

| Crate | What it does | When to evaluate |
|---|---|---|
| `craft-pdf` | PDF parsing, rasterization, guarded authoring | Wave 5 — PDF export (currently missing from export settings) |
| `craft-print` | CUPS and Windows printing with printer discovery | Post-wave 5 — print support |
| `craft-atomic` | Crash-safe file writes with fsync and lock retry | Post-wave 5 — hardening `.rf` saves |

[VectorCraft](https://github.com/storytold/vectorcraft) (MIT / Apache-2.0) — open-source Rust vector illustration app (Illustrator-class, not Figma-class). Different product and UI, but lower-level code may be extractable:

| Area | What they have | rf gap it fills | When to evaluate |
|---|---|---|---|
| Exact curve booleans | Boolean ops on curves without flattening | rf flattens to polylines and refits (~0.02 unit error) | Now / wave 5 — biggest precision issue |
| PDF export | Full PDF writing | rf has no PDF export | Wave 5 — export settings |
| Bidi text | Full Hebrew/Arabic bidirectional layout | rf bidi is basic | Wave 5 or post — text improvements |
| AI/EPS import | Opens `.ai` and EPS files | rf can't open Illustrator files | Post-wave 5 — file interchange |
| DXF import/export | Opens and writes DXF (CAD exchange) | rf has no CAD format support | Post-wave 5 — if users need it |
| PSD export | Writes `.psd` files | rf can't export to Photoshop | Post-wave 5 — file interchange |
| Affinity import | Opens `.afdesign`, `.afpub`, `.afphoto` | rf can't open Affinity files | Post-wave 5 — file interchange |
| SVG coverage | Broader SVG import (text, clips, masks, filters, patterns) | rf skips these on SVG import | Wave 5 — SVG fidelity |

[FigCraft](https://github.com/storytold/figcraft) (MIT / Apache-2.0) — open-source Rust interface design and prototyping tool, the same product category as rf (alpha, ~2.3k commits). The closest reference project; check it before building each remaining feature:

| Area | What they have | rf gap it fills | When to evaluate |
|---|---|---|---|
| Exact booleans | `linesweeper` crate | Replaces rf's flatten-and-refit `i_overlay` path; a standalone crate, so likely the easiest win on this list | Now — known technical risk |
| Dev Mode | Measurements and inspect | Inspect panel | Wave 5 |
| Prototypes | Prototype links and preview | Click-through preview | Wave 5 |
| PDF export | PDF import and export | No PDF export | Wave 5 |
| Figma REST API JSON import | Reads designs exported through Figma's public API | No way to bring Figma work into rf; documented format, so a cleaner legal footing than `.fig` | Post-wave 5 — interchange |
| `.fig` import | Best-effort clean-room reader | rf's `.fig` importer is lowest priority with a legal question open; their approach is a reference | Post-wave 5 |
| Vector networks | Vector networks | rf allows one path per vector node | Lowest priority item |
| Variants and component properties | Components with variants | rf has minimal variants; component properties planned | Post-wave 5 |
| Command registry | One registry of 400+ commands shared by UI, CLI, JSON control channel and MCP | rf's MCP tools and UI actions are separate code paths | Architecture idea — when the MCP surface grows |
| Text shaping | `skrifa` + `HarfRust` | Alternative if parley's shaping or bidi falls short | If text bugs appear |
| Accessibility | AccessKit on desktop | rf has none | Post-wave 5 |
| Plugins | Sandboxed WebAssembly plugins | Scripting and plugins are lowest priority | Lowest priority |

## Known technical risks

- Shadows and blur use a separate path (vello has no filters): rectangles use vello's blurred rounded rectangles, everything else is drawn off-screen and blurred by a small render-pass shader. Background blur still needs what lies behind a layer, which this path does not provide.
- Boolean operations use `i_overlay` on flattened outlines; the result's curves are refitted, so a boolean of curves is close to, not exactly, the original curves (within about 0.02 units).
- Auto layout and components are each large pieces of custom work.
