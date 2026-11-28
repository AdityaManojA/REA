# Figma desktop 126.10.10 — reverse-engineering findings and Rust architecture

Run of `rea-figma-rust-prompt.md` on 2026-11-29. Target: the Figma desktop app installed at
`%LOCALAPPDATA%\Figma\app-126.10.10` (Windows x64).

**Read this first.** The installed app is an Electron *shell*. The editor engine (canvas
renderer, scene graph, undo/redo, multiplayer, `.fig` serialization) is not in it; each tab
loads it from figma.com after login. Everything below about the shell is evidence-backed.
Everything about the engine is marked **unknown**, and the Rust design for those parts is
labelled as a design choice, not a replica of observed behaviour.

Citation key:

- `REA ev_…` — an Evidence record produced by REA 6.10.1 (`analyze-javascript-application`).
- `file@offset` — a byte offset found by direct text search of the unpacked bundle (not REA).
- `PE:` — a Windows executable header table (imports, exports) or embedded string.

---

## 1. Target and readiness report

| Item | Result |
|---|---|
| REA version | 6.10.1, CLI, run in a Linux sandbox on the user's machine (2 CPUs, 3 GB RAM) |
| REA readiness (`doctor`) | Node 22.23.5 OK. No native engine: Hopper, Ghidra, IDA, JADX, Kuna all missing |
| REA MCP server / guided workflows | Not connected in this session. `investigate_feature` etc. were not used; the CLI was |
| Target chosen | Desktop app `app.asar` (9,537,109 bytes, sha256 `5019d942…c77899`), 105 files |
| Why | Prompt's Phase 0 prefers the desktop app; the live editor needs a login |
| Live editor (figma.com/design) | Not reached. No logged-in capture was provided |
| Public web surfaces | Not analysed (sandbox network use was not permitted) |

### REA runs

| Source file | Size | Outcome | Evidence ID |
|---|---|---|---|
| `main.js` | 1.59 MB | Complete (152 s). 391,473 AST nodes, 417 findings | `ev_2eb7aefc…c46455f` |
| 5 small files (`web_app_binding_renderer.js`, `bindings_worker.js`, `element_resolver_bundle.js`, `package.json`, `build.json`) | 49 KB | Complete (22 s). 17 findings | `ev_f048f39f…2a32c29` |
| `lazy/external/figcode_sandbox_runtime.js` | 430 KB | Partial (provider timeout) | `ev_a80d12ab…dc621735` |
| `desktop_shell.js` | 563 KB | Inventory only (0 AST nodes projected under reduced caps) | `ev_fbf4dfb7…c588f03d` |
| `codegen_mcp_server.js`, `livegraph_schema.js`, `fcm_manager.js`, `proxy_agent.js` | 1.0–1.7 MB each | Not run: would not finish inside the sandbox's 180 s per-command limit | — |

### Coverage gaps and how they were compensated

- **REA gave little semantic detail.** It resolved 8 literal IPC channels and 2 native add-ons
  in `main.js`; most IPC channels are built dynamically (`"web:"+name`), which REA reports as
  unresolved by design. Most shell findings therefore come from direct text search and are
  cited as `file@offset`, not as REA Evidence.
- **Native binaries** (`Figma.exe`, `desktop_rust.node`, `bindings.node`, `figma_agent.exe`)
  were triaged from strings and PE headers only. Nothing was decompiled or executed.
- **The editor engine was not reachable at all.** No compensation is possible from this artifact.

---

## 2. Reconnaissance summary

### Application architecture (observed)

| Layer | What it is | Evidence |
|---|---|---|
| Runtime | Electron app `figma-desktop` 126.10.10, entry `main.js`, one npm dependency (`chokidar`) | `package.json`; REA `ev_2eb7aefc` node `electron-main:package-entrypoint:main.js` |
| Shell window | Frameless `BrowserWindow`, 1400×900 default | `main.js@827218`, `@870137`, `@870401` |
| Shell UI | A `WebContentsView` loading local `shell.html`; React + Redux; tab bar, tab groups, pinned and split tabs | `main.js@738989`, `@740138`; `desktop_shell.js@337868`, `@202268` |
| Tabs | One sandboxed `WebContentsView` per tab, loading a figma.com URL | `main.js@1464635`, `@1477984`, `@847226` |
| Other windows | Popout, detached, overlay (transparent, always on top), loading screen, tray, "make-local" preview (own session partition) | `main.js@1486037`, `@1485251`, `@1485679`, `@754997`, `@1419700`, `@801025`, `@792333` |
| Native add-on (C++) | `bindings.node`: eyedropper, screenshots, window focus, GPU stats, spellcheck, file-type registration | REA `ev_2eb7aefc` node `native-addon bindings.node`; PE: imports user32/gdi32/dxgi/pdh |
| Native add-on (Rust) | `desktop_rust.node`: font listing, caching, previews via DirectWrite | REA `ev_2eb7aefc` node `native-addon desktop_rust.node`; PE: `dwrite.dll!DWriteCreateFactory` |
| Helper process | Electron utility process running `bindings_worker.js` for font calls | `bindings_worker.js@~4554`; `main.js` `utilityProcess.fork` |
| Local agent | `figma_agent.exe` (Rust, actix-web): loopback HTTP service for fonts and "open in desktop app" | PE: crate paths, route strings; `main.js` queries `127.0.0.1:44950/figma/font-files` |
| Local MCP server | "Figma Dev Mode MCP Server" on `127.0.0.1`, Streamable HTTP at `/mcp`; a proxy that forwards queries elsewhere | `codegen_mcp_server.js@1338585`, `@1343828`, `@993711`; `main.js@616443` |

Security posture of every web view: `sandbox`, `contextIsolation`, no `nodeIntegration`.

### Graphics backend (observed, shell side only)

- The shell has a menu to pick the backend: Default, WebGL1, WebGL2, WebGPU. The choice is
  passed to the tab as a URL parameter (`force-webgl1`, `force-webgl2`, `force-webgpu`).
  Found by direct search of `main.js` (function `m5`).
- The shell sets Chromium switches `force-high-performance-gpu` and `ignore-gpu-blocklist`.
- **Inferred:** the engine renders on the GPU through WebGL or WebGPU inside the tab.

### Domain model (observed: metadata only)

`livegraph_schema.js` defines 593 type names. This is the account and file metadata schema,
not the canvas scene graph.

| Group | Types (sample) |
|---|---|
| Organisation | `Org`, `Workspace`, `Team`, `TeamUser`, `Project`, `Plan`, `User`, `UserGroup` |
| Files | `File`, `FileVersion`, `FigFileCheckpoint`, `Checkpoint`, `FileRole` |
| Design assets | `Component`, `Style`, `Variable`, `VariableSet`, `VariableSetMode`, `Library`, `LibraryPublish`, `CodeConnect` |
| Collaboration | `Comment`, `CommentPin`, `CommentReaction`, `FilePresenter`, `ActiveFileUser`, `WeaveFilePresence`, `WeaveEditLock` |

- `Style` and `Variable` carry a `nodeId` and `fileKey`; `Component` carries `componentKey`,
  `contentHash`, `containingFrame`, `stateGroupId` (`livegraph_schema.js@725855`, `@843165`, `@251921`).
- **Inferred:** assets are indexed by key and content hash outside the document, and point
  into it by node ID.
- The only node-type names anywhere in the bundle are one 12-value list used by two preset
  enums: `FRAME, IMAGE, TEXT, GROUP, ROUNDED_RECTANGLE, INSTANCE, SYMBOL, VECTOR, STAR, LINE,
  ELLIPSE, REGULAR_POLYGON` (`livegraph_schema.js@91600`, `@92028`).
- File extensions the shell accepts: `.fig`, `.jam`, `.deck` plus image, PDF, SVG, JSON and
  Lottie imports (direct search of `main.js`).

### Performance strategy (observed, shell side only)

- One web view per tab; idle tabs are offloaded to free memory (i18n string
  `tab_preview.memory_freed`, "Offloaded tab: {memory}MB freed up").
- Font enumeration runs off the main thread in a utility process, with an in-process fallback.
- Detached windows disable background throttling (`main.js@1485251`).
- **Unknown:** every in-editor strategy (tiling, dirty regions, culling, workers).

---

## 3. Subsystem findings

### 3.1 Scene graph and geometry — unknown

- **Observed:** the 12 node-type names above. Nothing else.
- **Unknown:** node properties, transform model, coordinate spaces, shape representation.

### 3.2 Rendering engine — unknown beyond backend choice

- **Observed:** selectable WebGL1 / WebGL2 / WebGPU backend; GPU switches; `bindings.node`
  reports GPU process memory and Windows GPU stats for diagnostics.
- **Observed:** three team names in a schema enum: `pixel_engine`, `multiplayer_engine`,
  `fullscreen_platform` (`livegraph_schema.js@59025–59790`). Names only.
- **Unknown:** draw pipeline, primitives, text layout, effects, image handling.

### 3.3 Selection and transforms — unknown

- **Observed:** nothing in the shell. The eyedropper is native (`bindings.node`:
  `startEyedropperSession`, `sampleEyedropperAtPoint`) because it samples outside the window.
- **Unknown:** hit-testing, marquee, snapping, transform handles.

### 3.4 State management and history — shell only

- **Observed:** shell UI state is a Redux store with `shell.activeTabId`, `windowState.tabs[]`,
  `tabGroup {tabGroupId, tabIds[]}` (`desktop_shell.js@202268`).
- **Observed:** the shell's Edit menu has Undo and Redo items (`desktop.menu.undo`, `CmdOrCtrl+Z`)
  that are forwarded to the tab as menu actions; the shell holds no history itself (direct
  search of `main.js`).
- **Unknown:** the editor's state store and its undo/redo model.

### 3.5 Collaboration and sync — names only

- **Observed:** presence appears in the metadata schema as `WeaveFilePresence {id, users}` and
  `WeaveEditLock`, resolved from Redis keys `weave_presence`, `weave_edit_lock`
  (`livegraph_schema.js`). The shell only draws avatar colours (`desktop_shell.js@451012`).
- **Unknown:** the document sync protocol, conflict handling, whether it is CRDT-like.

### 3.6 Serialization and file format — unknown

- **Observed:** local files reach a tab through a one-time-token custom protocol
  `desktop-file` (`main.js@882029`); the shell registers `.fig`-family file types in the
  Windows registry via `bindings.node` (`registerFileTypes`).
- **Unknown:** the `.fig` format itself. No serialization code is in the shell.

### 3.7 Extensibility boundaries — well observed

**Page ↔ shell bridge**

- The tab preload does not use `contextBridge`. It injects `window.__figmaDesktop`
  (`postMessage`, `promiseMessage`, `registerCallback`, `setMessageHandler`) into the page
  and hands it a `MessagePort` (`web_app_binding_renderer.js@31075`, `@32201`).
- The preload exposes 161 message names; `main.js` registers 164 handlers
  (94 fire-and-forget, 67 promise, 3 callback observers).

| Call style | IPC channel | Main-side registration |
|---|---|---|
| Fire-and-forget or sync | `web:<name>` | `main.js@1334626` |
| Promise | `web:<name>` (invoke) | `main.js@1334861` |
| Callback registration | `web-callback:<name>` | `main.js@1335293` |
| Callback cancel | `web-cancel-callback` | `main.js@1335600`; REA `ev_2eb7aefc` handler `main:on:web-cancel-callback` |
| Promise reply | `web-promise-response:handlePromiseResolve` / `Reject` | `main.js@1335851`; REA `ev_2eb7aefc` |

Approximate themes of the 161 messages: tabs, windows and settings (~59), make-local preview
(39), MCP and agent (~15), local file extensions (~11), auth (~10), diagnostics (~8),
files (~7), spelling (6), fonts (5).

**Custom protocols and deep links**

- Privileged schemes: `desktop-native-preview`, `desktop-file`, `file` (`main.js@1577067`).
- Deep-link schemes per release channel: `figma`, `figma-beta`, `figma-dev`, `figma-gov`,
  `figma-apple` (`main.js@477059`), delivered through argv and `second-instance`.

**Local agent (`figma_agent.exe`, Rust)**

- Routes: `/figma/font-files`, `/figma/font-file`, `/figma/font-preview`,
  `/figma/desktop/open-url`, `/figma/desktop/can-open-url`, `/figma/version`, `/figma/health`,
  `/figma/clear-data` (PE: strings).
- Stack: actix-web 4.5.1, tokio 1.45.1, reqwest 0.12, rustls 0.23, sentry 0.46; 101 crates.
- The shell controls it by process, not IPC: `tasklist` to check, `taskkill` + respawn to
  restart (REA `ev_2eb7aefc` handlers `shell:getAgentStatus`, `shell:restartAgent`).
- **Unknown:** the role of a second literal address `127.0.0.1:34254`; the update protocol.

**Rust font add-on (`desktop_rust.node`)**

- Source path `agent\font\src\lib.rs`; crates neon 1.1.1, cxx 1.0.119, serde_json, anyhow.
- JS functions: `getFonts`, `getFontPreview`, `getFontsModifiedAt`, `getModifiedFonts`.
- Types: `FontInfo {family, style, postscript, weight, stretch, italic, variationAxes,
  user_installed, …}`, `FontVariationAxisInfo {tag, name, value, min, max, default, hidden}`,
  `Cache {fonts, fonts_cached_at, version, modified_at, modified_fonts}`.

**MCP server**

- A localhost proxy: `getTools` / `callTool` forward to another process through
  `sendMCPQuery` (`internal_get_tools`, …). Tool names are not in this artifact.

---

## 4. Rust architecture

Every decision carries a tag:

- **[Evidence]** — follows from an observed fact in §1–3.
- **[Inferred]** — follows from an inference labelled in §1–3.
- **[Design choice]** — our engineering decision. Figma does not necessarily work this way.

### 4.1 Layering and process boundaries

```
 rf-app (binary: winit window, egui panels, frame loop, threads)
   ├── rf-editor (tools, selection, commands, undo)  ── rf-io (save/load, import/export)
   │      └── rf-scene (world transforms, bounds, hit-test)
   ├── rf-render (wgpu canvas)  ── rf-text (font index, shaping)
   └────────────── rf-model (pure data: nodes, tree, assets) ──────────────
```

| Boundary | Decision | Basis |
|---|---|---|
| Single process | One process, no sandboxed child views | [Design choice]. Figma isolates each tab in a sandboxed web view (§2) because each tab runs remote web content. Our code is trusted native code, so process isolation would cost more than it gives. Revisit only if third-party plugins are added. |
| Per-document isolation | Each open document owns its own `Document` + `EditorState`; documents share no mutable state | [Evidence] one view per tab (§2). The isolation moves from processes into types. |
| Offloading | An idle document can drop its GPU caches; later it can be serialised and evicted | [Evidence] §2 "Offloaded tab: {memory}MB freed up". Deferred: the MVP has one document. |
| Fonts off the main thread | The font index is built on a background thread and cached on disk | [Evidence] §2 performance strategy; §3.7 utility process. |
| No local agent | Omitted | [Evidence] §3.7 shows the agent's routes. Our reading is that it serves a browser page that cannot read system fonts or launch the desktop app. A native app can do both directly [Design choice]. |
| UI ↔ core interface | A typed `Command` enum goes in, an `Event` enum comes out; queries are plain `&EditorState` reads | [Evidence] §3.7: a typed bridge with 161 messages in three call styles. In one process the promise style becomes a direct borrow. |

### 4.2 Crate layout

| Crate | Responsibility | Depends on |
|---|---|---|
| `rf-model` | IDs, node kinds, properties, document tree, asset index. No IO, no GPU | `kurbo`, `serde` |
| `rf-scene` | World transforms, bounds, hit-testing, later a spatial index | `rf-model` |
| `rf-text` | Font index (disk cache), shaping, glyph layout | `rf-model`, `cosmic-text` |
| `rf-render` | Scene → GPU: frame encoding, viewport, caches | `rf-scene`, `rf-text`, `wgpu`, `vello` |
| `rf-editor` | Tools, selection, commands, undo/redo | `rf-model`, `rf-scene`, `rf-text` |
| `rf-io` | Native save/load, SVG/PNG import and export | `rf-model`, `serde`, `usvg`, `image` |
| `rf-app` | Binary: window, event loop, egui panels, threading | all of the above, `winit`, `egui` |

Seven crates; dependencies flow strictly downward toward `rf-model`.

**Deliberately left out:** a network/sync crate (see §4.8), a plugin host, an MCP server,
deep links, OS file-type registration, and a native eyedropper.

### 4.3 Core domain model

**Tree vs ECS.** [Design choice] An arena-backed tree, not an ECS. Design documents are
hierarchical and most operations are parent/child edits. An ECS earns its cost with many
homogeneous systems running per frame, which an editor does not have.

```rust
// rf-model
#[derive(Copy, Clone, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct NodeId { pub session: u32, pub seq: u32 }   // [Design choice] see 4.5

/// [Evidence] §2: the only node-type list in the bundle (livegraph_schema.js@91600).
/// The variant names are observed; their semantics are our design choice.
/// We read SYMBOL as a component definition and INSTANCE as a use of one.
pub enum NodeKind {
    Frame, Image, Text, Group, RoundedRectangle, Instance,
    Symbol, Vector, Star, Line, Ellipse, RegularPolygon,
}

pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub name: String,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,          // z-order, back to front
    pub transform: kurbo::Affine,       // local, relative to parent [Design choice]
    pub size: kurbo::Size,
    pub props: NodeProps,               // kind-specific geometry
    pub fills: Vec<Paint>,
    pub strokes: Vec<Stroke>,
    pub style_refs: StyleRefs,          // optional links into AssetIndex
    pub visible: bool,
    pub locked: bool,
}

pub enum NodeProps {
    None,
    RoundedRect { radii: [f64; 4] },
    Ellipse,
    Star { points: u32, inner_ratio: f64 },
    RegularPolygon { sides: u32 },
    Line,
    Vector { path: kurbo::BezPath },
    Text(TextProps),
    Image { asset: ContentHash },
    Instance { symbol: NodeId, overrides: Vec<Override> },
}

pub struct Document {
    pub root: NodeId,                    // page list lives under root
    pub nodes: HashMap<NodeId, Node>,
    pub assets: AssetIndex,
    pub blobs: BlobStore,                // images keyed by ContentHash
}

/// [Evidence] §2: Component carries componentKey + contentHash + containingFrame;
/// Style/Variable carry nodeId + fileKey. [Inferred] §2: assets are indexed outside
/// the document by key/hash and point into it by node ID. We mirror that split.
pub struct AssetIndex {
    pub components: HashMap<ComponentKey, ComponentEntry>,
    pub styles: HashMap<StyleKey, AssetEntry>,
    pub variables: HashMap<VariableKey, AssetEntry>,
}
pub struct ComponentEntry { pub node: NodeId, pub content_hash: ContentHash, pub containing_frame: Option<NodeId> }
pub struct AssetEntry { pub node: NodeId, pub file_key: Option<FileKey> } // None = local
pub struct ContentHash(pub [u8; 32]);
```

Not modelled in the MVP: boolean operations, auto-layout, constraints, effects, variable
modes. None is in the observed node list; each is added only when a phase needs it.

### 4.4 Rendering

- [Evidence] §2, §3.2: the backend can be chosen among WebGL1, WebGL2 and WebGPU, and
  GPU-preference switches are set. **That is the only rendering evidence.** `wgpu` fits it:
  one API over Vulkan, DX12, Metal and GL. Expose the backend as a setting, mirroring the
  observed override; a forced backend is a cheap escape hatch for driver bugs.
- [Design choice] `vello` for path and gradient rendering on wgpu, so tessellation and
  anti-aliasing are not hand-written. Fallback: `lyon` tessellation with our own shaders.
- **Frame loop** [Design choice]: render on demand. Any state change sets `needs_redraw`;
  one redraw request drives one frame; nothing spins while idle.
- **MVP:** rebuild the whole scene every frame. **Later, only when profiling shows the need:**
  per-node cached fragments with a dirty set, viewport culling through an R-tree, then tiling.
  Figma's in-editor strategy is unknown (§2, §3.2).
- **Text:** `cosmic-text` shapes and lays out; glyphs go to vello. The font index copies the
  observed shape [Evidence §3.7]:

```rust
// rf-text
pub struct FontInfo { pub family: String, pub style: String, pub postscript: String,
    pub weight: u16, pub stretch: u16, pub italic: bool,
    pub variation_axes: Vec<FontVariationAxisInfo>, pub user_installed: bool,
    pub path: PathBuf }                    // `path` is our addition, not observed
pub struct FontVariationAxisInfo { pub tag: [u8; 4], pub name: String,
    pub value: f32, pub min: f32, pub max: f32, pub default: f32, pub hidden: bool }
pub struct FontCache { pub fonts: Vec<FontInfo>, pub fonts_cached_at: SystemTime,
    pub version: u32, pub modified_at: SystemTime, pub modified_fonts: Vec<PathBuf> }
```

  Field types are our choice; only the field names were observed. The cache refreshes
  incrementally by modification time, matching `getFontsModifiedAt` / `getModifiedFonts`.

### 4.5 Interaction and state — all [Design choice]

Nothing is observed here beyond the shell forwarding Undo/Redo menu actions to the tab (§3.3, §3.4).

- **Input pipeline:** a window event becomes an `InputEvent` carrying screen and canvas
  coordinates. The active `Tool` is a state machine (Select, Rect, Ellipse, Pen, Text, Hand).
  The tool emits `Command`s; `Editor::apply` runs them, records history, marks the frame dirty.
- **Selection:** an ordered `Vec<NodeId>` plus a hover `Option<NodeId>`. Hit-testing walks the
  tree front to back, maps the point into local space, and tests the shape with `kurbo`.
  Linear scan in the MVP.
- **Transforms:** handles sit on the selection's world bounding box. A drag produces a
  world-space delta `Affine`; per node, `local' = parent_world⁻¹ · delta · world`. Snapping
  is deferred.
- **Undo/redo:** command pattern with inverse operations.

```rust
pub enum Op {
    SetProp { node: NodeId, prop: PropKey, old: PropValue, new: PropValue },
    Insert  { node: Node, parent: NodeId, index: usize },
    Remove  { node: Node, parent: NodeId, index: usize },
    Move    { node: NodeId, from: (NodeId, usize), to: (NodeId, usize) },
}
pub struct Transaction { pub label: &'static str, pub ops: Vec<Op> }   // one drag = one Transaction
pub struct History { undo: Vec<Transaction>, redo: Vec<Transaction> }
```

- **Effect on collaboration:** inverse-op undo is purely local. Because ops are
  property-granular and carry `old`/`new`, they could later become a sync protocol (for
  example last-writer-wins per node and property). `NodeId { session, seq }` lets several
  peers mint IDs without collisions, at no cost now. If a logged-in capture shows a different
  model, only `Op` and `History` change.
- Publicly reported, not verified here: Figma has described its multiplayer as
  server-authoritative with per-property last-writer-wins rather than a CRDT.

### 4.6 Runtime and concurrency

| Thread | Work | Async? |
|---|---|---|
| Main | Window loop, egui, editor apply, render submit | No |
| Font indexer | Scan system fonts, load or refresh the cache, send `FontIndexReady` | No (`std::thread` + channel) |
| IO worker | Save/load, image decode, export | No (`std::thread` + channel) |

No async runtime before the collaboration phase. [Evidence] §3.7: the observed Rust component
that uses tokio and actix is the network service (the agent); the in-app Rust add-on shows
no async runtime among its embedded crates.

### 4.7 UI layer

- [Evidence] §2: Figma's shell UI is React + Redux in a web view. Its panels are web
  technology because the whole product is a web app.
- [Design choice] **egui** for panels, toolbars and layers. It renders through the same wgpu
  device and needs no bridge: panels read `&EditorState` and push `Command`s.
- Rejected: an embedded web view, which would bring back the 161-message bridge (§3.7)
  without a matching benefit.
- Shell state stays tiny: `{ active_doc, docs: Vec<DocId> }`, mirroring `shell.activeTabId` /
  `windowState.tabs[]` (§3.4).

### 4.8 Risks and trade-offs

| Unknown (§) | Risk | How the design adapts |
|---|---|---|
| Node properties and transform model (§3.1) | Our property set diverges from Figma's | Keep our own format; `.fig` is out of scope. Fields are added to `NodeProps` without touching other crates |
| Draw pipeline and text layout (§3.2) | vello cannot keep up with large files | Add caching, culling, tiling in `rf-render` only; fall back to `lyon` |
| Hit-testing and snapping (§3.3) | Precision or feel differs | Contained in `rf-scene` and the tools |
| Undo model (§3.4) | Inverse ops do not compose with sync | Only `Op` and `History` change |
| Sync protocol (§3.5) | Collaboration needs a different op model | Collaboration comes last and is gated (§5) |
| `.fig` format (§3.6) | No import of Figma files | Accepted. SVG and PNG import cover interop for the MVP |
| In-editor performance (§2) | No target to match | Measure our own frame time on 10k-node synthetic files |

---

## 5. Roadmap

Effort is a rough estimate for one engineer.

| # | Goal | Scope | Crates | Verification | Effort |
|---|---|---|---|---|---|
| 1 | Render-only canvas | Window, wgpu/vello, hard-coded tree of the 12 kinds, pan and zoom, backend setting | model, scene, render, app | Snapshot test renders a fixture tree to PNG and pixel-compares within tolerance; smooth pan on 1k nodes | 2–3 wk |
| 2 | Selection and transforms | Hit-test, click/shift/marquee select, move, resize, rotate | scene, editor | Unit tests on transform round-trips and hit-tests under rotation and nesting; scripted input replay | 2–3 wk |
| 3 | Shapes, styles, text | Create tools, fills and strokes, font index thread, text editing | model, text, render, editor | Font cache rebuilds only changed files; text layout golden images | 3–4 wk |
| 4 | History | `Op` / `Transaction` / `History`, drag coalescing | editor | Property test: random command sequences, then undo all, equals the original document | 1–2 wk |
| 5 | Panels and UI | egui layers, properties, toolbar; multi-document tabs with GPU-cache eviction | app | Manual checklist; memory drops after a tab is evicted | 2–3 wk |
| 6 | File IO | Versioned native format, SVG/PNG import, PNG/SVG export, asset index persistence | io, model | Save→load round-trip equality; SVG corpus imports without panic | 2–3 wk |
| 7 | Collaboration (gated) | Op broadcast, per-session IDs, presence | new `rf-sync` | Two clients converge under fuzzed interleavings. **Gated on Q1–Q2** | 4–8 wk |

Components and instances (`Symbol` / `Instance` resolution and overrides) fit between phases
3 and 6, about 2 weeks.

---

## 6. Open questions

| # | Question | Why it matters | Cheapest way to answer |
|---|---|---|---|
| Q1 | What is the document sync protocol (transport, op granularity, conflict rule)? | Decides `Op` / `History` and phase 7 | REA `capture-browser-scenario` on a logged-in editor session you are authorised to examine: two tabs editing one file |
| Q2 | How does undo interact with remote edits? | Per-user undo semantics | Same capture: undo after a remote edit to the same node |
| Q3 | What are the node property set and transform representation? | Validates `Node` / `NodeProps` | REA `analyze-web-bundle` on the editor code a logged-in tab loads; search around the 12 node-type names |
| Q4 | What is the `.fig` container format? | Whether `.fig` import is feasible | Save a local copy of a file you own and inspect its header |
| Q5 | Which in-editor rendering strategies are used? | Prioritises render work after phase 1 | Browser capture with a performance trace |
| Q6 | What are the MCP tool names, and what is `127.0.0.1:34254` for? | Only matters if an MCP surface is added | Run REA on `codegen_mcp_server.js` on a machine without the 180 s command limit |

**Before going further on Q1–Q5:** Figma's terms of service restrict reverse engineering, and
REA's disclaimer limits use to software you are authorised to examine. Whether capturing a
logged-in editor session is covered is your call to make.

---

## How this run was done

An orchestrating session ran REA and split the remaining work across four agents:

| Agent | Model | Task |
|---|---|---|
| Bridge extraction | Haiku | Preload APIs, IPC message names, windows, protocols |
| Native components | Sonnet | `desktop_rust.node`, `bindings.node`, `figma_agent.exe` from strings and headers |
| REA bundle analysis | Sonnet | REA runs on the shell UI, MCP server and schema bundles |
| Architecture draft | Opus | Sections 4–6, from sections 1–3 only |

The orchestrator re-checked a sample of cited offsets against the bundle before assembling
this file. Three offsets and one claim were wrong
in the agents' reports and are corrected here. Offsets not in that sample are as reported.
