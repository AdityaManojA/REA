# rf

An original vector design editor written in Rust. Status: **phase 2: select, move,
resize, create shapes, delete, undo**. Opens the demo document in a window (vello on wgpu).
No file I/O, no toolbar or panels yet; the current tool and undo/redo availability are
shown in the window title.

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
| `V` / `R` / `O` / `L`, Esc | Select / Rectangle / Ellipse / Line tool; Esc = Select |
| Click (Shift = add/toggle) | Select node; empty canvas clears |
| Drag node / handle | Move / resize (one undo step); Esc cancels |
| Drag on empty canvas (Shift = add) | Marquee select |
| Drag with a shape tool | Create the shape, then back to Select |
| Delete / Backspace | Delete selection |
| Ctrl+Z; Ctrl+Shift+Z or Ctrl+Y | Undo; redo |
| Arrow keys (Shift = ×10) | Nudge 1 world unit |
| `1`–`6` | Fill: #1A1A1A, #FFFFFF, #E63836, #33A854, #1F78E6, #FAC22E |
| Middle drag, Space + drag, wheel | Pan (Space takes priority over tools) |
| Ctrl + wheel, pinch | Zoom about the cursor |

Limitations: lines are always created top-left to bottom-right of the dragged box;
inside the demo artboard a press hits the artboard frame, so marquee starts outside it.

## Not verified

- On-screen editing has not been run: it was developed on a headless Linux machine.
  Input logic is unit-tested without a window; phase 1 (view, pan, zoom) ran on Windows.
- Pixel tests ran on a software OpenGL adapter (Mesa llvmpipe), not a real GPU.
