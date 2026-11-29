# rf

An original vector design editor written in Rust. Status: **phase 4: UI complete** (panels,
text tool) on top of select, move, resize, create shapes, delete, undo, save/open, PNG
export. Opens the demo document in a window (vello on wgpu; panels drawn with egui).

UI: left toolbar (Select, Rectangle, Ellipse, Line, Text); top bar (file name, `*` = unsaved,
New/Open/Save/Export, Undo/Redo, cursor X/Y and W×H while dragging, zoom − % + 100% Fit);
right panel with **Properties** (X Y W H, rotation, corner radius of rectangles, fill on/off
and colour, stroke on/off, colour and width — each one undo step per drag or typed value,
"Mixed" across a multi-selection, where a stroke colour edit keeps each node's width and vice
versa; for one text node: a text field, font size, Left/Centre/Right; a shortcut list when
nothing is selected) and **Layers** (front-most first; click selects any node, even hidden,
locked or covered; Shift+click adds/removes; eye and lock icons toggle; double-click renames,
Enter/click away = rename, Esc = cancel; hidden rows dimmed). Keys typed into a field stay
in the field; only Ctrl+S/O/N and Ctrl+Shift+S/E pass through.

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
| `V` / `R` / `O` / `L` / `T`, Esc | Select / Rectangle / Ellipse / Line / Text tool; Esc = Select (and clears the selection when nothing is in progress) |
| Text tool click; drag | New "Text" (24 px) that grows with its content; drag = fixed wrap width. Typing goes to the panel's text field |
| Double-click a text | Select it and put the cursor in the panel's text field; Esc or clicking elsewhere commits (one undo step; emptied text is deleted) |
| Click (Shift = add/toggle) | Select node; empty canvas or empty artboard area clears |
| Click an artboard's edge; marquee fully around it | Select the artboard; then drag inside it to move it |
| Drag node / handle | Move / resize (one undo step; text re-wraps, height follows); Esc cancels |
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
segments); shapes are not re-parented when moved in or out of an artboard. Text is edited in
the panel, not on the canvas (no caret there), in one style per node with the default
sans-serif font; a box is "auto width" while its width equals its unwrapped text width.
Rotation is set per node about its own centre. Cursor coordinates show only while dragging.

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
- On-screen editing, the UI panels and the text tool have not been seen: developed headless
  on Linux. Input, layout, clicks, typing, focus and one off-screen egui-wgpu frame are
  tested without a window. Font discovery on Windows (system sans-serif) is untested.
- Pixel tests ran on a software OpenGL adapter (Mesa llvmpipe), not a real GPU.
