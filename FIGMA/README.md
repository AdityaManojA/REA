# rf

A vector design editor written in Rust, aiming for near-complete Figma Design functionality
in its first release, running fully offline.

![rf — a full dashboard wireframe built in rf](screenshots/hytz-wireframe.png)

## Features

- **Canvas**: pan, zoom, rulers, guides, snapping and smart guides, pages
- **Shapes and vectors**: rectangle, ellipse (arcs, pies and donuts), polygon, star, line, pen tool with point editing
- **Frames**: nested frames with clip content and constraints; sections; groups; masks; square, column and row layout grids
- **Text**: on-canvas editing with mixed styles, nine bundled open-licensed font families plus system fonts
- **Appearance**: multiple fills and strokes, gradients, image fills with exposure / contrast / saturation / temperature, blend modes, stroke options and arrowheads
- **Effects**: drop shadow, inner shadow, layer blur, background blur
- **Booleans**: union, subtract, intersect, exclude on the exact curves; flatten and outline stroke
- **Auto layout**: row, column or grid (fixed / hug / fr tracks, spans), wrap both ways, gap and space between, padding and gap handles on the canvas, baseline alignment, strokes in layout, hug / fill / fixed, min / max
- **Reuse**: components and instances with overrides, component properties (boolean, text, instance swap, variant), exposed nested instances, push to main and restore main; paint / text / effect / layout grid styles; variables with modes, aliases, scopes and groups, bindable inside styles, with JSON design tokens import and export
- **Files**: native `.rf` with crash-safe saves and auto-save recovery; PNG / JPG / SVG / PDF / Penpot export and print; import of SVG (with text, clip paths and masks), images, Figma file JSON (REST API), Sketch, Penpot, PDF and PDF-compatible AI, DXF and PSD
- **Libraries and scripts**: publish components, styles and variables from one file and use them in others with update notices; saved MCP scripts; prototype recording to GIF
- **Interface**: light and dark themes, resizable panels, command palette backed by one command registry, select-layer menu, batch rename, HSL / HSB / OKLCH colour picker with eyedropper, Lucide icons panel, spell check, keyboard access and screen-reader support, contrast checks and colour-blindness preview
- **Inspect mode** (Shift+D): read-only canvas with distances on hover, sizes, colours, typography and CSS for each layer; HTML and CSS or React + Tailwind export for a frame; assets list; annotations, dev links that open in the browser and a ready-for-handoff mark
- **Prototyping**: interactions (click, hover, press, drag, keys, delays) with navigate, overlays, scroll to, change to, set variable and conditionals; transitions including smart animate, push and slide with easing and springs; scrolling frames with fixed and sticky layers; flows; a full-window presenter (Ctrl+Alt+Enter)
- **Assistant panel**: chat with Claude (your own Anthropic API key) inside rf; it edits the open document through rf's tools, one undo step per request, and asks before big deletions
- **MCP server**: create and edit designs from Claude or any MCP client, headless or live in the app
- **Collaboration**: edit one file together over a local network, no server or account
- **Code to design**: import an HTML page (or rf's own React + Tailwind export) as frames with auto layout
- **GPU rendering**: wgpu + vello, with viewport culling for files of 50,000+ layers; runs in the browser on WebGPU

## Screenshots

### Nested frames, effects and clipping

![Nested frames, drop and inner shadows, layer blur, clipping](screenshots/editor-frames-effects.png)

### Shape tools and layer hierarchy

![Shapes, stars, polygons, text, with the layers panel and toolbar](screenshots/editor-shapes.png)

### UI made by Claude through the MCP server

![Sign-in form created by Claude via the rf MCP server](screenshots/mcp-sign-in-form.png)

## Status

1,158 tests passing. Waves 1 to 13 of [the roadmap](ROADMAP.md) are done (a few rows partly; see
the roadmap). Builds for Windows, Linux, macOS and the browser.

## Interface in detail

UI: left toolbar (Select, Frame, Rectangle, Ellipse, Polygon, Star, Line, Text, Pen); top bar (file name, `*` = unsaved,
New/Open/Save/Export, Undo/Redo, Edit menu, cursor X/Y and W×H while dragging or a notice,
zoom − % + 100% Fit); right panel with **Properties** (align / distribute buttons, X Y W H, rotation, corner radius of rectangles and frames (or each corner), polygon sides / star points and ratio; **Layer**
opacity and blend mode; **Fill** and **Stroke** lists (up to 16 each, drawn bottom to top; +,
remove, move up/down, eye, paint opacity, type Solid / Linear / Radial / Angular gradient,
colour or gradient stops with offsets and angle; stroke width, inside / centre / outside, caps, joins,
dashes, arrowheads on lines and open paths, per-side widths on square-cornered rectangles), a row of fill swatches and **Effects** (up to 8: drop shadow,
inner shadow, layer blur, background blur; + menu, eye, remove, colour, X, Y, blur, spread, "show behind transparent areas") —
each one undo step per drag or typed value, "Mixed" across a multi-selection, where an edit to
one item or property keeps the others per node; for one text node: a text field, font size, letter spacing, alignment incl. justify, line
height (Auto / % / px), paragraph spacing, case, underline, strikethrough, vertical alignment and
box mode (auto width / auto height / fixed) — while the text is edited on the canvas, font, weight, italic, size, letter spacing,
underline, strikethrough and a colour row show and change the selection ("Mixed" where it differs), otherwise the whole text; Clip content (frames) and Constraints (layers in a frame); **Auto layout** (+ / −; row or column, wrap, gap, padding as one value or per side, a 3×3 alignment grid, space between; W / H fixed, hug or fill, min / max, absolute position); nothing selected: page background, hints, Shortcuts… = F1), **Pages** (click
switches, double-click renames, +, right-click: duplicate, delete, move, background) and **Layers** of the page (front-most first; click selects any node, even hidden,
locked or covered; Shift+click adds/removes; eye and lock icons toggle; double-click renames,
Enter/click away = rename, Esc = cancel; hidden rows dimmed; drag a row to reorder it or onto a frame / group row to put it inside (blue line or outline; one undo step); the two halves scroll apart, drag the line between). Keys typed into a field stay
in the field (Ctrl+C/X/V, Tab and Enter too); only Ctrl+S/O/N and Ctrl+Shift+S/E pass through.

Styles: the **Local styles** list (end of the Properties panel; nothing selected shows it too) holds the document's paint, text and effect styles,
grouped by a `/` in the name ("Brand/Primary"). `+` makes a style from the selected layer's fill, stroke paints, text settings or effects (also in
Quick actions) and links the layer; each row applies it to the selection (paint styles to Fill or Stroke), Edit renames it, changes its colours or
text size, redefines it from the selection or deletes it (layers keep their values). A small button beside Fill, Stroke, Text and Effects shows the
applied style and applies or detaches one. A style's value is copied into each layer; changing the style changes every layer using it, on every page,
in one undo step. Editing a linked property by hand (a fill colour, a font size, an effect) detaches that link; changing only some characters of a text,
a stroke's width or options keeps it. Styles travel with copy and paste and are saved in the file. MCP: `list_styles`, `create_style`,
`update_style`, `delete_style`, and `style` on `update` / `styles` in `get_nodes`.

Crates: `rf-model` (document), `rf-scene` (transforms, hit-testing, viewport), `rf-editor`
(selection, drags, commands, undo), `rf-render` (document and overlay to vello, GPU),
`rf-io` (`.rf` files, PNG/JPG encoding, SVG import and export), `rf-app` (the `rf` window, input, UI, file dialogs).

## Build and run

On Windows 11:

1. `winget install Rustlang.Rustup`
2. Install "Microsoft C++ Build Tools" (free). Needed because the GNU toolchain
   produced a crashing binary on Windows.
3. `cargo run -p rf-app --release` (add `-- --backend dx12|vulkan|gl` if the window
   stays blank) — or just double-click `build-and-run.cmd`.

On Linux (Debian and Ubuntu package names; other distributions have the same libraries):

1. Install Rust from [rustup.rs](https://rustup.rs), then
   `sudo apt install build-essential pkg-config libfontconfig1-dev`.
2. `cargo run -p rf-app --release` (add `-- --backend gl|vulkan` if the window stays blank).
   rf needs Vulkan or OpenGL drivers; its dialogs need `zenity` and the desktop's file chooser.
3. Packages: `cargo build -p rf-app --release`, then `installer/package-linux.sh` writes a
   tarball to `dist/`, plus an AppImage when [appimagetool](https://github.com/AppImage/appimagetool/releases)
   is installed and a `.deb` when cargo-deb is (`cargo install cargo-deb`). Log: `~/.cache/rf/rf.log`.

On macOS 11 or later:

1. `xcode-select --install` (Apple's free command line tools), then Rust from [rustup.rs](https://rustup.rs).
2. `cargo run -p rf-app --release`. In the shortcuts below Ctrl can be Cmd, and Alt is Option.
3. App: `cargo build -p rf-app --release`, then `installer/package-macos.sh target/release/rf`
   writes `rf.app` in a disk image to `dist/`, signed ad hoc (see the script for a Developer ID
   and notarization). Log: `~/Library/Caches/rf/rf.log`.

A `v*` tag builds the Windows, Linux (x86_64) and macOS (universal) packages on GitHub and
publishes them in one release (`.github/workflows/release.yml`).

## Run in the browser

rf also builds to WebAssembly and draws with WebGPU (a recent Chrome or Edge; Safari or
Firefox where WebGPU is on). There is no WebGL fallback: the page says so when the browser
has no WebGPU. From this folder:

1. `rustup target add wasm32-unknown-unknown`
2. `cargo install wasm-bindgen-cli --version 0.2.130 --locked` (the version of
   `wasm-bindgen` in `Cargo.lock`)
3. `web/build.sh` (Windows: `web\build.cmd`): builds the page, `rf.js` and `rf_bg.wasm`
   into `web/dist`
4. `python3 -m http.server 8080 -d web/dist` (or any static file server; browsers do not
   run WebAssembly from `file://`), then open <http://localhost:8080>

Files go through the browser: Open, Place image, Import, Import tokens and the spelling
dictionary use the browser's file picker, and Save, Save As and every export download a
file (a code export downloads as one `.zip`; Export to folder downloads each file). Not in
the browser:

- the live MCP server, collaboration over a local network, the assistant panel (the
  browser build neither stores an API key nor calls the Claude API: use the desktop app),
  version history, publishing or linking libraries, crash-recovery copies, GIF recording
  and Copy as PNG;
- the system clipboard (copy and paste work inside the page), system fonts (only the
  bundled fonts), the screen-reader bridge, and settings kept between visits;
- spell check works only with a dictionary you pick (its `.dic` and `.aff` together);
- Print opens the page as a PDF in a new tab, to print from there;
- the browser keeps some shortcuts (Ctrl+N, Ctrl+T, Ctrl+W): use the buttons and menus.

## Controls

| Input | Action |
|---|---|
| `V` / `F` / `R` / `O` / `L` / `T`, Esc | Select / Frame / Rectangle / Ellipse / Line / Text tool (Polygon, Star: toolbar); Esc = Select (and steps out of a group, or clears the selection, when nothing is in progress) |
| Text tool click; drag | New empty text (24 px) edited on the canvas: auto width; drag = that width, height follows. Left empty it leaves no trace |
| Double-click a text; Enter on a selected text | Edit it on the canvas: caret at the click (Enter: all selected). Esc or a click outside commits (one undo step with the creation; emptied text is deleted) |
| While editing text | Type (input methods, dead keys); Enter new line; Backspace / Delete (Ctrl: a word); arrows, Ctrl+arrows by word, Home / End, Ctrl+Home / End, Shift extends; click, drag, double-click word, triple-click paragraph, Shift+click; Ctrl+A, Ctrl+C / X / V (plain text); Ctrl+B / I / U on the selection (at a caret: what is typed next); Ctrl+Z, Ctrl+Y / Ctrl+Shift+Z undo inside the edit (by words). Other shortcuts do not fire; Ctrl shortcuts the text does not use commit it first |
| Click (Shift = add/toggle) | Select the outermost layer under the cursor below the artboard (a group as a whole), or inside the entered group (outlined); empty canvas or artboard area clears |
| Double-click or Enter on a group / frame | Step in: select its child under the cursor (Enter: else all its children); repeat to go deeper |
| Esc or Shift+Enter; Ctrl+click | Step out to the parent (Shift+Enter: also to the artboard); select the deepest layer directly |
| Tab; Shift+Tab | Next layer down / up the layers list among the selected layer's siblings |
| Click an artboard's edge; marquee fully around it | Select the artboard; then drag inside it to move it |
| Drag node / handle | Move / resize (one undo step; a text's side handle sets its wrap width, top / bottom / corners make it a fixed box); Esc cancels. A layer (not an artboard) dropped on a frame goes into it, onto empty canvas out of its frame, keeping its place (the frame it would go into is outlined). Resizing a frame moves and resizes its children by their constraints |
| Alt as a move starts; Shift / Alt on a handle | Drag copies, originals stay (one step); corners keep the aspect ratio / resize about the centre |
| Drag on empty canvas or artboard (Shift = add, Ctrl = any depth) | Marquee select at the entered level (artboards only when fully enclosed) |
| Drag with a shape tool (Shift = equal sides, Alt = from the centre) | Create the shape (inside the artboard under it), then back to Select |
| Drag with the Frame tool | On empty canvas a new white artboard; inside a frame a nested frame there |
| Line tool drag (Shift = 45° steps) | Line from press to release |
| `P` (Pen): click; click-drag; click the first point; Enter, Esc or double-click | Corner point; smooth point with symmetric handles; close the path (grey fill); finish an open path (2 px black stroke). Live preview of the next segment; Backspace or Ctrl+Z removes the last point. One undo step per path |
| Double-click a vector, or Enter with one selected | Edit its points: drag points (Shift+click adds to the selection) and handles (Alt-drag breaks the symmetry of a smooth point), click a segment to add a point, double-click a point for corner / smooth, Delete removes points (fewer than 2 left removes the layer); Esc, Enter or a click elsewhere leaves. One undo step per drag |
| Ctrl+Alt+U / I / X; Subtract (quick actions); Ctrl+E; Ctrl+Shift+O | Union / intersect / exclude / subtract (bottom minus the rest) the selection into one vector painted like the bottom layer (groups count as their contents; text refused); flatten; outline stroke. One undo step |
| Shift+A; drag a layer inside an auto-layout frame (Ctrl = freely) | Add auto layout to the selected frame (fitted to how its children sit), or wrap the selected layers (same parent) in a new auto-layout frame that hugs them; one undo step. A moved layer is reordered where the blue insertion line shows; with Ctrl held it is dropped as is and becomes absolute. Auto layout places a frame's visible, non-absolute children in layer order (the back-most first) with gap, padding and alignment; hug fits the content, fill shares the free space (min / max respected); every edit lays out again in the same undo step (never on opening a file); resizing a hugging or filling side makes it fixed |
| Ctrl+Alt+M; right-click a layer row | Use as mask (or stop): the layer is not drawn and clips the layers above it in the same parent (its outline, not its transparency); masks show a ring icon in the Layers list |
| Ctrl+Alt+K; Ctrl+Alt+B | Create component (one frame becomes a main component, else the selection is wrapped in a new frame "Component N"); detach the selected instances into plain frames. Assets (right panel, once there are components) lists every main component on every page: click places an instance at the view centre. With an instance (or a layer in one) selected, Properties shows its main, Go to main, Detach, Reset overrides and a Swap dropdown. Mains show four diamonds and instances one in the Layers list |
| Delete / Backspace | Delete selection |
| Ctrl+A; Ctrl+D | Select all shapes (not artboards); duplicate offset by 10,10 |
| Ctrl+C / X / V; Ctrl+Shift+V | Copy / cut / paste (centred on the cursor over the canvas, else 10,10 off); paste in place |
| Ctrl+G; Ctrl+Shift+G | Group (same parent only); ungroup. World positions kept |
| `]` / `[`; Ctrl+] / Ctrl+[ | Bring to front / send to back; one step forward / backward (within the parent) |
| Alt+A / D / W / S; Alt+H / V; Alt+Shift+H / V | Align left / right / top / bottom; centres / middles; distribute spacing (3+) |
| Shift+H; Shift+V | Flip horizontally; vertically (text moves but is never mirrored) |
| Ctrl+Z; Ctrl+Shift+Z or Ctrl+Y | Undo; redo |
| Ctrl+S; Ctrl+Shift+S | Save (asks for a file the first time); Save As |
| Ctrl+O; Ctrl+N | Open a `.rf` file; new document with one white 800×600 artboard |
| Ctrl+Shift+E (Export…) | Every layer with export settings (Properties → Export: PNG, JPG on white or SVG; scale 0.1–8, file suffix) into a folder (all pages); with none, the current page's visible shapes as a 2× PNG on a transparent background. Sides capped at 8192 px |
| Ctrl+Shift+K; Import…; drop files | Place PNG/JPEG/WebP/GIF (first frame) as image-filled rectangles (1 px = 1 unit, fit to 80% of the view) or SVG as editable layers, on the artboard under the pointer; one undo step |
| Ctrl+K or Ctrl+/ | Quick actions: type to filter every command (shortcuts shown, unavailable ones greyed); arrows, Enter runs, Esc closes |
| Ctrl+F | Find in text and (toggle) layer names, match case, whole word; Enter / Shift+Enter next / previous match (selected, scrolled into view); Replace, Replace all (one undo step) |
| Ctrl+Alt+S; Version history (quick actions) | Save a named version to `<name>.rf-versions/` beside the file (plus an `auto` one at most every 10 min while unsaved, newest 20 kept); list (UTC times) to preview, restore (one undo step) or delete |
| PageUp / PageDown; F1 | Previous / next page (each page keeps its own pan and zoom); keyboard shortcuts window |
| Ctrl+R | Rename the selected layers together: a pattern with the old name, a number or the counter, find and replace; one undo step |
| Drag just outside a corner (Shift = 15° steps); Shift+O | Rotate the selection about its rotation origin; show the rotation origin (drag it to move it) |
| Right click on the canvas | Menu of every layer under the pointer: pick one to select it |
| Ctrl+P | Print the selection, else the current page, as a PDF |
| F6 / Shift+F6; Esc | Move the keyboard to the next / previous panel; back to the canvas (screen readers see the panels and buttons) |
| Arrow keys (Shift = ×10) | Nudge 1 world unit |
| Move, resize, draw (hold Ctrl = no snapping) | Snap edges and centres to siblings, the parent frame, guides and its layout grid within 5 px (magenta lines; equal gaps in a row or column show their size), then to whole units |
| Alt + hover with a selection | Red distances to the hovered layer or the parent frame |
| Shift+D; Inspect (top bar) | Inspect mode for developers: the canvas only selects, hovers, zooms and pans (edits are refused with a note); hovering shows distances to the selection and an auto-layout frame's padding and gaps; the right panel shows size, position in the frame around the layer, auto layout, colours (hex / RGB / HSL) with their styles and variables, typography, effects and the CSS (px or rem, Copy), annotations and dev links (add, edit, remove), Ready for handoff on top-level frames (Changed after later edits), an Assets list (export settings, SVG icons, image files) and Export code… (HTML + CSS folder). Copy as CSS: Edit menu |
| Ctrl+Alt+Enter; Present (top bar) | Play the page's prototype from the selected top-level frame, else its first flow, else its first frame, in place of the editor: click, hover, keys, wheel and drag go to the prototype; the bar has the flow picker, Restart, Back, the frame's name, a device body and Fit / 100%; Esc or Close returns to the editor as it was. The prototype plays on a copy: the document never changes |
| Shift+R; drag out of a ruler; Ctrl+; ; Ctrl+' | Rulers (zero = the selection's artboard); a guide (drag it back or Delete when clicked to remove); show guides; show layout grids. View menu: these and snapping |
| `1`–`9`, `0` | Layer opacity 10%–90%, 100% (fill colours: swatches in the Fill section) |
| Middle drag, Space + drag | Pan (Space takes priority over tools) |
| Wheel; Shift + wheel; touchpad scroll | Pan vertically; horizontally; both |
| Ctrl + wheel, pinch; Ctrl+= / Ctrl+-; Ctrl+0; Ctrl+1 | Zoom about the cursor; about the centre; 100%; fit |

Open, New and closing the window ask first when there are unsaved changes (Yes = save,
No = discard, Cancel = stay). File errors are shown in a dialog and leave the document as is.

`.rf` files are JSON: `{"format": "rf", "version": 1, "document": {...}}`. Files with another
version are refused rather than guessed at; saves are atomic (temp file, then rename). The
clipboard holds `{"format":"rf-clipboard","version":1,"nodes":[...]}` as text (works between
windows), checked like a file (64 MB with the images it uses, 10,000 nodes); a clipboard image
pastes as an image layer and SVG text is imported; Edit → Copy as PNG (2×) / Copy as SVG. Other text pastes as a text node when
nothing is selected or the Text tool is on (under 25 lines). One layer aligns to its container.

Documents have pages (up to 200; files saved before pages open as one "Page 1"): only the current page is drawn,
selected, pasted into and fitted; Find searches every page. An artboard is a frame directly on a page: its empty area acts as canvas.
Limitations: resizing a rotated shape skews it (lines are rebuilt and stay plain
segments). Frames nest at any depth; new frames clip their content to their (rounded) outline (frames from older files do not),
for drawing, clicks, PNG and SVG export. Constraints (left / right / left & right / center / scale, and the same vertically) apply
through groups and nested frames; a text box resized by them becomes fixed. Text is edited on
the canvas (blinking caret and selection at any zoom, rotation and nesting) or in the panel's field; one text can mix
families, weights, italic, sizes, colours, underline, strikethrough and letter spacing (style runs; files with one style
load unchanged); alignment, line height, paragraph spacing, case and box stay per text. Right-to-left text moves, selects and
deletes without breaking it, but bidirectional caret movement is visual within a paragraph only; SVG export writes one style per text.
Text boxes are auto width, auto height or fixed (files saved before these
modes get the one their box behaved like).
Layer opacity and blend modes apply to a node with its children as a whole; gradients live
in the node's box and scale with it (no on-canvas gradient handles yet). Rotation is set per node about its own centre. Cursor coordinates show only while dragging.
Resizing a group scales its contents (text too).
Boolean operations are destructive (no live boolean groups) and work on outlines flattened within 0.01 units whose
smooth runs are refitted with curves; a boolean result sits unrotated in its parent. Masks clip by the mask layer's outline
(not its transparency; groups, frames, lines and text cannot be masks); a mask's own paint, opacity and effects are not used.
Components: an instance's layers are real nodes that mirror the main's; editing the main updates every instance on every page in
the same undo step. Changing an instance layer's fills, strokes, effects, opacity, blend mode, visibility, corner radius, text, auto
layout or variable bindings (or the instance's size) is an override, kept when the main changes; inner layers' positions follow the
main (and the instance's size by their constraints). Adding, removing or reordering layers inside an instance, and a component
containing an instance of itself, are refused with a notice. Deleting a main detaches its instances. Variants: main components named
"Prop=Value, Prop2=Value2" side by side in one frame (a set) give their instances one dropdown per property (a swap that keeps
overrides when the variants have the same layers); no component properties yet.
Guides (per page, in the file) and layout grids (uniform cells, per frame) are never exported;
grid colour has no control yet, and a rotated frame's grid is drawn over its bounding box.
Images are kept as their original bytes (base64 in the file, which may be up to 128 MB): at most 32 MB and
16,384 px a side each, 256 MB decoded per document; drawn at most 4096 px a side. SVG import keeps paths, groups,
transforms, solid/linear/radial paints, strokes, opacity, blend modes and embedded images, and lists what it skips
(text, clip paths, masks, filters, patterns; no files or URLs are read). SVG export writes angular gradients as one colour, strokes centred, no fonts.

## Variables

Quick actions → **Variables…** (or, with one layer selected, Properties → Variables → Edit…) opens a floating window of collections, each with modes
(Light, Dark, …) and variables (colour, number, string, boolean) holding one value per mode: a table of variables × modes with
type icons and value editors; add, rename and delete collections, modes and variables (names are unique per collection; a
deleted variable or collection leaves the values it last gave to bound properties). With one layer selected, small **Bind**
buttons under its Size, Text and Appearance controls (and Gap / Padding of an auto-layout frame) bind a property to a variable
of the right type: solid fill and stroke colours, width, height, gap, padding sides, corner radius, opacity (0–1), stroke
width, font size, text content, visibility. The button shows the variable's name; its menu picks another variable or unbinds.
A bound property always shows the variable's value for the layer's mode; a manual edit of it is replaced again (unbind first).
Binding a fill or stroke colour detaches its colour style. A frame's **mode dropdown** (one per collection, in Properties →
Variables) chooses the mode for the frame and everything inside it that does not choose its own; "Inherit" takes the parent's,
at the top the collection's first mode. Every command is one undo step. Files keep the variables, bindings and modes; files
from before variables open unchanged. MCP: `list_variables`, `set_variable`, `bind_variable`, `set_mode`.

## AI assistants (MCP)

View > Assistant access (off by default, asks once per run) lets an MCP client on this computer edit the open document live;
each edit is one undo step labelled "Assistant: …". Connect clients with `rf-mcp --connect`; `rf-mcp --file x.rf` edits a file
without the app. Setup and the safety model: `crates/rf-mcp/README.md`.

## Assistant panel

**Assistant** in the top bar (or "Assistant panel" in Quick actions) opens a chat beside the properties panel. Ask for a change in
plain words; the model calls rf's own tools in the app (no server, no files) and says what it changed. Each tool call shows as a
line you can expand (arguments and result; failures in red). Every request is one undo step, "Assistant: <request>" (if you edit
while it works, its later edits become a second step). Enter sends, Shift+Enter adds a line; **Stop** ends the request at once
(changes so far stay, as one step); **New chat** forgets the conversation. Quick actions for the selection: rename layers, auto
layout, make responsive, placeholder copy, suggest a palette, check contrast.

It sees the current page's layers (ids, kinds, names, bounds; capped, with get_tree for more), the selection and the names of
styles, variables and components with each request; with **Send images** also a picture of the selection. It asks first
(Allow / Deny) before removing or replacing more than 5 layers or changing layers on another page; it can never save, export or
read files, or undo your own steps. It stops after the step limit (default 12 model requests), when the model repeats the same
failing call 3 times, or sends malformed calls twice in a row (each error goes back to the model once with a hint).

Settings (the Settings button at the top of the panel; kept in `assistant.json` beside the log, never the key):
- **Model:** Claude through Anthropic's API with your own key: a dropdown of `claude-opus-5-5`, `claude-sonnet-5-5` (default)
  and `claude-haiku-5-5`, or type any other model id. The request and the document summary are sent to Anthropic.
- **API key:** create one at console.anthropic.com and paste it here. It is kept in the system's credential store (Windows
  Credential Manager, macOS Keychain; on Linux the kernel keyring, which forgets it at logout or restart), never in files. Until
  a key is saved the panel says one is needed.
- **All tools:** offers every tool but file saving, export and undo (default: a smaller set).
- **Send images:** only for models that can see images. **Steps per request:** 1 to 50.

## Releasing

Local build (Windows 11, MSVC toolchain): double-click `build-release.cmd`. It builds with
`cargo +stable-x86_64-pc-windows-msvc build -p rf-app --release --locked` and writes to `dist\`:
`rf-<version>-windows-x64.zip` (portable), `rf-<version>-SHA256SUMS.txt`, and, if Inno Setup
(free, `winget install JRSoftware.InnoSetup`) is installed, `rf-<version>-setup-windows-x64.exe`
(per-user install, registers `.rf`). Log: `dist\build-release-log.txt`.

GitHub release: raise `version` in `crates/rf-app/Cargo.toml`, commit, then
`git tag v0.1.0 && git push origin v0.1.0`. The workflow in `.github-repo-root/workflows/`
(copy to `<repo root>/.github/workflows/`) tests, builds, packages and publishes the files;
the tag must equal the Cargo version.

Windows 11 SmartScreen: the build is unsigned, so the first start shows "Windows protected
your PC". Click "More info", then "Run anyway".

The app logs to `%LOCALAPPDATA%\rf\rf.log` (release builds have no console window).
`THIRD-PARTY-LICENSES.html` is generated with `cargo about generate about.hbs -o THIRD-PARTY-LICENSES.html`.

## Not verified

- File dialogs, the unsaved-changes prompt, PNG/JPG/SVG export, drag-and-drop and clipboard images have not been run on Windows
  (only the logic and the offscreen render are tested, on Linux).
- The system clipboard, Alt key handling (Windows may treat Alt as the menu key) and the
  `[` `]` `=` `-` keys on non-US layouts are untested; so are Ctrl+/ and Ctrl+Alt+S (AltGr).
- On-screen editing, the UI panels and the text tool have not been seen: developed headless
  on Linux. Input, layout, clicks, typing, focus and one off-screen egui-wgpu frame are
  tested without a window. Font discovery on Windows (system sans-serif) is untested. Input
  methods (composition, candidate window placement) and dead keys on a real keyboard are untested.
- Variables: the window, bind buttons and mode dropdown are tested with simulated input, except dragging inside a colour
  value's picker (one undo step per drag by construction, never driven in a test).
- Assistant panel: tested with a mock model and a local server that imitates Anthropic's API; never run against the real
  Claude API or the Windows / macOS credential stores.
- Pixel tests ran on a software OpenGL adapter (Mesa llvmpipe), not a real GPU.
- The browser build ran only in headless Chromium on a software Vulkan WebGPU adapter (start-up, drawing a rectangle,
  Export PNG, Save, New and Open through the file picker, and the message without WebGPU); not in Firefox, Safari or
  on a real GPU. The eyedropper, imports, the spelling dictionary and Print were not driven in a browser.
