# rf

An original vector design editor written in Rust. Status: **phase 5: daily-use basics**
(copy/paste, groups and selection depth, align, distribute, flip, stacking order) on top of
the panels, text tool, select, move, resize, shapes, undo, save/open and PNG export. Opens
the demo document in a window (vello on wgpu; panels drawn with egui).

UI: left toolbar (Select, Frame, Rectangle, Ellipse, Polygon, Star, Line, Text); top bar (file name, `*` = unsaved,
New/Open/Save/Export, Undo/Redo, Edit menu, cursor X/Y and W×H while dragging or a notice,
zoom − % + 100% Fit); right panel with **Properties** (align / distribute buttons, X Y W H, rotation, corner radius of rectangles (or each corner), polygon sides / star points and ratio; **Layer**
opacity and blend mode; **Fill** and **Stroke** lists (up to 16 each, drawn bottom to top; +,
remove, move up/down, eye, paint opacity, type Solid / Linear / Radial / Angular gradient,
colour or gradient stops with offsets and angle, stroke width) and a row of fill swatches —
each one undo step per drag or typed value, "Mixed" across a multi-selection, where an edit to
one item or property keeps the others per node; for one text node: a text field, font size, letter spacing, alignment incl. justify, line
height (Auto / % / px), paragraph spacing, case, underline, strikethrough, vertical alignment and
box mode (auto width / auto height / fixed); a shortcut list when
nothing is selected) and **Layers** (front-most first; click selects any node, even hidden,
locked or covered; Shift+click adds/removes; eye and lock icons toggle; double-click renames,
Enter/click away = rename, Esc = cancel; hidden rows dimmed). Keys typed into a field stay
in the field (Ctrl+C/X/V, Tab and Enter too); only Ctrl+S/O/N and Ctrl+Shift+S/E pass through.

Crates: `rf-model` (document), `rf-scene` (transforms, hit-testing, viewport), `rf-editor`
(selection, drags, commands, undo), `rf-render` (document and overlay to vello, GPU),
`rf-io` (`.rf` files, PNG encoding), `rf-app` (the `rf` window, input, UI, file dialogs).

## Build and run on Windows 11

1. `winget install Rustlang.Rustup`
2. Install "Microsoft C++ Build Tools" (free). Needed because the GNU toolchain
   produced a crashing binary on Windows.
3. `cargo run -p rf-app --release` (add `-- --backend dx12|vulkan|gl` if the window
   stays blank) — or just double-click `build-and-run.cmd`.

## Controls

| Input | Action |
|---|---|
| `V` / `F` / `R` / `O` / `L` / `T`, Esc | Select / Frame / Rectangle / Ellipse / Line / Text tool (Polygon, Star: toolbar); Esc = Select (and steps out of a group, or clears the selection, when nothing is in progress) |
| Text tool click; drag | New "Text" (24 px) whose box fits its content (auto width); drag = auto height at that width. Typing goes to the panel's text field |
| Double-click a text; Enter on a selected text | Put the cursor in the panel's text field; Esc or clicking elsewhere commits (one undo step; emptied text is deleted) |
| Click (Shift = add/toggle) | Select the outermost layer under the cursor below the artboard (a group as a whole), or inside the entered group (outlined); empty canvas or artboard area clears |
| Double-click or Enter on a group / frame | Step in: select its child under the cursor (Enter: else all its children); repeat to go deeper |
| Esc or Shift+Enter; Ctrl+click | Step out to the parent (Shift+Enter: also to the artboard); select the deepest layer directly |
| Tab; Shift+Tab | Next layer down / up the layers list among the selected layer's siblings |
| Click an artboard's edge; marquee fully around it | Select the artboard; then drag inside it to move it |
| Drag node / handle | Move / resize (one undo step; a text's side handle sets its wrap width, top / bottom / corners make it a fixed box); Esc cancels |
| Alt as a move starts; Shift / Alt on a handle | Drag copies, originals stay (one step); corners keep the aspect ratio / resize about the centre |
| Drag on empty canvas or artboard (Shift = add, Ctrl = any depth) | Marquee select at the entered level (artboards only when fully enclosed) |
| Drag with a shape tool (Shift = equal sides, Alt = from the centre) | Create the shape (inside the artboard under it), then back to Select |
| Drag with the Frame tool | On empty canvas a new white artboard; inside a frame a nested frame there |
| Line tool drag (Shift = 45° steps) | Line from press to release |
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
| Ctrl+Shift+E | Export PNG: all visible shapes at 2× on a transparent background, sides capped at 8192 px |
| Arrow keys (Shift = ×10) | Nudge 1 world unit |
| `1`–`9`, `0` | Layer opacity 10%–90%, 100% (fill colours: swatches in the Fill section) |
| Middle drag, Space + drag | Pan (Space takes priority over tools) |
| Wheel; Shift + wheel; touchpad scroll | Pan vertically; horizontally; both |
| Ctrl + wheel, pinch; Ctrl+= / Ctrl+-; Ctrl+0; Ctrl+1 | Zoom about the cursor; about the centre; 100%; fit |

Open, New and closing the window ask first when there are unsaved changes (Yes = save,
No = discard, Cancel = stay). File errors are shown in a dialog and leave the document as is.

`.rf` files are JSON: `{"format": "rf", "version": 1, "document": {...}}`. Files with another
version are refused rather than guessed at; saves are atomic (temp file, then rename). The
clipboard holds `{"format":"rf-clipboard","version":1,"nodes":[...]}` as text (works between
windows), checked like a file (16 MB, 10,000 nodes); other text pastes as a text node when
nothing is selected or the Text tool is on (under 25 lines). One layer aligns to its container.

An artboard is a frame directly under the document root: its empty area acts as canvas.
Limitations: resizing a rotated shape skews it (lines are rebuilt and stay plain
segments); shapes are not re-parented when moved in or out of an artboard. Text is edited in
the panel, not on the canvas (no caret there), in one style per node with the default
sans-serif font. Text boxes are auto width, auto height or fixed (files saved before these
modes get the one their box behaved like).
Layer opacity and blend modes apply to a node with its children as a whole; gradients live
in the node's box and scale with it (no on-canvas gradient handles yet). Rotation is set per node about its own centre. Cursor coordinates show only while dragging.
Resizing a group scales its contents (text too); layers cannot be dragged in the layers list.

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

- File dialogs, the unsaved-changes prompt and PNG export have not been run on Windows
  (only the logic and the offscreen render are tested, on Linux).
- The system clipboard, Alt key handling (Windows may treat Alt as the menu key) and the
  `[` `]` `=` `-` keys on non-US layouts are untested.
- On-screen editing, the UI panels and the text tool have not been seen: developed headless
  on Linux. Input, layout, clicks, typing, focus and one off-screen egui-wgpu frame are
  tested without a window. Font discovery on Windows (system sans-serif) is untested.
- Pixel tests ran on a software OpenGL adapter (Mesa llvmpipe), not a real GPU.
