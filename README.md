# rf

A vector design editor built in Rust, aiming for near-complete Figma Design functionality.

![rf editor — a full dashboard wireframe built in rf](docs/screenshots/hytz-wireframe.png)

## Features

- **Canvas**: infinite pan/zoom, pixel grid, rulers, guides
- **Shapes**: rectangle, ellipse, polygon, star, line, pen tool with cubic bezier editing
- **Frames**: nested frames with clip, corner radius, constraints, auto layout
- **Text**: on-canvas rich text editing with mixed styles, nine bundled open-licensed font families, plus system fonts
- **Effects**: drop shadow, inner shadow, layer blur, background blur
- **Boolean operations**: union, subtract, intersect, exclude (via i_overlay)
- **Masks**: alpha and vector masks
- **Components**: main components, instances, overrides
- **Styles**: paint and text styles, applied across nodes
- **Variables**: string, number, color and boolean variables with modes and bindings
- **Auto layout**: horizontal, vertical and wrap, with gap, padding, alignment and sizing
- **Export**: PNG, SVG, clipboard, native `.rf` format
- **MCP server**: create and edit designs programmatically from Claude or any MCP client
- **GPU accelerated**: wgpu + vello rendering, runs on Vulkan/DX12/Metal

## Screenshots

### Nested frames, effects and clipping

![Nested frames, drop and inner shadows, layer blur, clipping](docs/screenshots/editor-frames-effects.png)

### Shape tools and layer hierarchy

![Shapes, stars, polygons, text — with layers panel and toolbar](docs/screenshots/editor-shapes.png)

### MCP-generated UI

![Sign-in form created entirely by Claude via the rf MCP server](docs/screenshots/mcp-sign-in-form.png)

## Contents

| Path | What it is |
|---|---|
| `FIGMA/ROADMAP.md` | Feature roadmap to the first release, with status |
| `FIGMA/` | The Rust editor workspace (`rf`): see its README for build and run steps |
| `docs/rea-figma-findings-and-rust-architecture.md` | Findings from analysing the Figma desktop shell (126.10.10), the Rust architecture, roadmap and open questions |
| `docs/rf-research-fonts-libraries-packaging.md` | Research on free fonts, Rust libraries for missing features, and packaging for Windows |
| `docs/rea-figma-rust-prompt.md` | The prompt that produced the report |
| `docs/rea-context-and-instructions.md` | How to set up and prompt REA, with known issues |

## Tech stack

| Crate | Role |
|---|---|
| `rf-app` | Binary — window, UI, input handling (winit + egui) |
| `rf-editor` | Editing logic — selection, tools, undo, settle pipeline |
| `rf-render` | GPU rendering (wgpu + vello), text layout (parley) |
| `rf-scene` | Scene graph, hit testing, masks |
| `rf-model` | Data model — nodes, styles, components, variables, layout |
| `rf-io` | Save/open (.rf), PNG/SVG export, clipboard |
| `rf-mcp-core` | MCP protocol handler, tool definitions |
| `rf-mcp` | MCP server binary (headless and live modes) |

## Building

```
cd FIGMA
cargo build --release
```

Requires Rust stable (MSVC toolchain on Windows). See `FIGMA/README.md` for full details.

## Status

822 tests passing, CI green on Ubuntu and Windows. Waves 1–4 of the roadmap are complete. Wave 5 (exact booleans, PDF export, inspect and code export) is next, then prototyping, depth on components and variables, file interchange and polish (waves 6–9). See `FIGMA/ROADMAP.md`.

## License

See individual crate files for details.
