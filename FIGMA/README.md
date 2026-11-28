# rf

An original vector design editor written in Rust. Status: **phase 2: select, move,
resize, create shapes, delete, undo**. Opens the demo document in a window (vello on wgpu).
No file I/O, no toolbar or panels yet; the current tool, zoom and undo/redo availability
are shown in the window title.

Crates: `rf-model` (document), `rf-scene` (transforms, hit-testing, viewport), `rf-editor`
(selection, drags, commands, undo), `rf-render` (document and overlay to vello, GPU),
`rf-app` (the `rf` window and input).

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
| Arrow keys (Shift = ×10) | Nudge 1 world unit |
| `1`–`6` | Fill: #1A1A1A, #FFFFFF, #E63836, #33A854, #1F78E6, #FAC22E |
| Middle drag, Space + drag | Pan (Space takes priority over tools) |
| Wheel; Shift + wheel; touchpad scroll | Pan vertically; horizontally; both |
| Ctrl + wheel, pinch | Zoom about the cursor |

An artboard is a frame directly under the document root: its empty area acts as canvas.
Limitations: resizing a rotated shape skews it (lines are rebuilt and stay plain
segments); shapes are not re-parented when moved in or out of an artboard.

## Not verified

- On-screen editing has not been run: it was developed on a headless Linux machine.
  Input logic is unit-tested without a window; phase 1 (view, pan, zoom) ran on Windows.
- Pixel tests ran on a software OpenGL adapter (Mesa llvmpipe), not a real GPU.
