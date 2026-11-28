# rf

An original vector design editor written in Rust. Status: **phase 3: UI panels** on top of
select, move, resize, create shapes, delete, undo, save/open, PNG export. Opens the demo
document in a window (vello on wgpu; panels drawn with egui in the same frame).

UI: left toolbar (Select, Rectangle, Ellipse, Line); top bar (file name, `*` = unsaved,
New/Open/Save/Export, Undo/Redo, zoom − % + 100% Fit); right panel with Properties (X Y W H
of the selection, editable, one undo step per drag or typed value; fill and stroke colour,
stroke on/off and width; rotation and corner radius shown read-only; "Mixed" across a
multi-selection) and Layers (front-most first; click selects, Shift+click adds/removes).
Keys typed into a field stay in the field; only Ctrl+S/O/N and Ctrl+Shift+S/E pass through.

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
| `V` / `R` / `O` / `L`, Esc | Select / Rectangle / Ellipse / Line tool; Esc = Select (and clears the selection when nothing is in progress) |
| Click (Shift = add/toggle) | Select node; empty canvas or empty artboard area clears |
| Click an artboard's edge; marquee fully around it | Select the artboard; then drag inside it to move it |
| Drag node / handle | Move / resize (one undo step); Esc cancels |
| Drag on empty canvas or artboard (Shift = add) | Marquee select (artboards only when fully enclosed) |
| Drag with a shape tool | Create the shape (inside the artboard under it), then back to Select |
| Line tool drag (Shift = 45° steps) | Line from press to release |
| Delete / Backspace | Delete selection |
| Ctrl+A; Ctrl+D | Select all shapes (not artboards); duplicate offset by 10,10 |
| Ctrl+Z; Ctrl+Shift+Z or Ctrl+Y | Undo; redo |
| Ctrl+S; Ctrl+Shift+S | Save (asks for a file the first time); Save As |
| Ctrl+O; Ctrl+N | Open a `.rf` file; new document with one white 800×600 artboard |
| Ctrl+Shift+E | Export PNG: all visible shapes at 2× on a transparent background, sides capped at 8192 px |
| Arrow keys (Shift = ×10) | Nudge 1 world unit |
| `1`–`6` | Fill: #1A1A1A, #FFFFFF, #E63836, #33A854, #1F78E6, #FAC22E |
| Middle drag, Space + drag | Pan (Space takes priority over tools) |
| Wheel; Shift + wheel; touchpad scroll | Pan vertically; horizontally; both |
| Ctrl + wheel, pinch | Zoom about the cursor |

Open, New and closing the window ask first when there are unsaved changes (Yes = save,
No = discard, Cancel = stay). File errors are shown in a dialog and leave the document as is.

`.rf` files are JSON: `{"format": "rf", "version": 1, "document": {...}}`. Files with another
version are refused rather than guessed at; saves are atomic (temp file, then rename).

An artboard is a frame directly under the document root: its empty area acts as canvas.
Limitations: resizing a rotated shape skews it (lines are rebuilt and stay plain
segments); shapes are not re-parented when moved in or out of an artboard. From the panel a
fill can be added but not removed, and visibility/lock are shown but not editable (no
editor calls yet); a layer row selects only a node that a canvas click could reach.

## Not verified

- File dialogs, the unsaved-changes prompt and PNG export have not been run on Windows
  (only the logic and the offscreen render are tested, on Linux).
- On-screen editing and the UI panels have not been seen: developed headless on Linux.
  Input, layout, clicks and one off-screen egui-wgpu frame are tested without a window.
- Pixel tests ran on a software OpenGL adapter (Mesa llvmpipe), not a real GPU.
