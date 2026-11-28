# rf

An original vector design editor written in Rust. This is **phase 1 of 7: a render-only
canvas**. It opens a window, draws a built-in demo document (frame, group, rounded
rectangle, vector path, star, line, ellipse, polygon, nested rotated groups) with
vello on wgpu, and lets you pan and zoom. There is no editing, selection, file I/O or UI.

Crates: `rf-model` (document), `rf-scene` (transforms, draw order, viewport),
`rf-render` (document to vello scene, GPU presentation), `rf-app` (the `rf` window).

## Build and run on Windows 11

    winget install Rustlang.Rustup
    cargo run -p rf-app --release
    cargo run -p rf-app --release -- --backend dx12     # or vulkan, gl, auto (default)

Use `--backend` if the window stays blank or startup reports no GPU adapter.

## Controls

- Pan: middle-mouse drag, Space + left drag, or two-finger scroll / mouse wheel
- Zoom about the cursor: Ctrl + wheel, or touchpad pinch

## Not verified

- On-screen behaviour (window, input, resize, DPI change, surface loss recovery) has
  not been run anywhere: development happened on a headless Linux machine.
- Windows compilation has not been checked (the Windows target could not be installed).
- The pixel test passed on a software OpenGL adapter (Mesa llvmpipe), not a real GPU.
