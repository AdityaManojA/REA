# rf: full history, decisions and what is left

rf is an open-source, Figma-like vector design editor written in Rust. Code: GitHub
`AdityaManojA/REA`, editor in `FIGMA/` (owner's PC: `D:\Projects\REA\FIGMA`). This document is
the complete record from the start of the project to 2026-12-05. Day-to-day working rules are in
[`FIGMA/HANDOVER.md`](../FIGMA/HANDOVER.md); per-feature status is in
[`FIGMA/ROADMAP.md`](../FIGMA/ROADMAP.md).

## 1. Status at a glance (2026-12-05)
- Waves 1–7 of the roadmap are done and pushed. Last code commit `0577e86` (wave 7). 936 tests
  pass; clippy is clean on the whole workspace.
- CI: Ubuntu passed for the wave 6 push; the Windows job had not yet finished for waves 5–7 when
  the session ended. Check `gh run list` first.
- Next: wave 8 (depth on waves 3 and 4), then waves 9–13.
- The owner's PC still runs a build from partway through wave 3. Rebuild with `build-and-run.cmd`
  to use waves 3–7.

## 2. How it started
1. **Original task:** run `docs/rea-figma-rust-prompt.md` — analyse the Figma desktop app with
   the REA tool (github.com/morluto/rea) and design a Rust replica.
2. **Figma would not open:** its install folder lacked a Windows permission entry for app
   packages; two `icacls` commands run by the owner fixed it.
3. **REA analysis:** REA (rea-agents 6.10.1) was run against Figma's Electron shell. Findings are
   in `docs/rea-figma-findings-and-rust-architecture.md`. No Figma code was copied.
4. **Decision: build an original editor** named rf, informed by the findings, pushed to
   `AdityaManojA/REA`. The owner chose the recommended architecture and the recommended option on
   every open question, and approved a logged-in Figma capture session for engine questions.
5. **Scope changed twice:** first "a minimalistic version of Figma"; after the first build
   ("MS Paint level") the owner asked for almost every Figma Design function in the first
   release, minus community features. That became `FIGMA/ROADMAP.md`.

## 3. Standing rules set by the owner
- Free and open source only; when there is a paid and a free option, take the free one.
  Dependency licences must be on the accepted list in `FIGMA/about.toml`.
- No Claude/AI attribution anywhere on GitHub: commits use the owner's identity with no author,
  co-author or session lines; nothing in PRs, code or docs. (The very first commit was authored
  as Claude; history was rewritten.)
- Simple beats complex; surgical changes; fix root causes.
- Work orchestrator-style: split work across sub-agents on models matched to the task.
- Use graphify (code graph) and the Ponytail skills at FULL level to save tokens.
- When usage approaches the limit (99%), stop starting new waves; leave everything pushed and
  documented, then continue later.
- rf will always be open source.
- The REA repo will hold other projects too: rf's README and screenshots live inside `FIGMA/`;
  the root README is an index.

## 4. Getting it to build and run on Windows
| Problem | What was tried | Fix |
|---|---|---|
| No linker on the PC | GNU toolchain: built after workarounds, crashed on start (0xC0000005) | Owner's call: switch to MSVC Build Tools (winget). Works since |
| Crash on Intel graphics | Found with a vectored exception handler: Intel's Vulkan driver crashed creating the device | Intel adapters go to DX12 on Windows unless `--backend vulkan` |
| Crash on CI's software renderer | WARP crashed in vello's GPU compute | DX12 software adapters use vello's CPU path |
| Image fills vanished | vello 0.12 shrinks its image atlas after a frame with no images | Workaround plus a test that fails without it |

The GPU rules live in `crates/rf-render/src/gpu.rs`. rf runs on the owner's GTX 1060 (Vulkan).

## 5. Working remotely
- The owner was away for much of the build. A runner (`rf_runner.py`, started by
  `start-runner.cmd`) on the PC carries out build/run/stop/test/screenshot/status requests
  written to `.runner\request.json`; screenshots capture only rf's window.
- Code reaches the PC by cloning the public repo inside the connected-folder shell.
- Runner permissions changed twice, both on the owner's say: a temporary `restart` action while
  travelling; then locked down to version 4 (fixed list only, cannot be replaced remotely).
- From wave 5 on, screens are tested in the cloud workspace instead: rf runs on a virtual display
  (Xvfb) with software Vulkan (lavapipe), driven by xdotool (see HANDOVER.md).

## 6. What was built
| Stage | What it added | Seen on screen |
|---|---|---|
| First build | Rectangles, ellipses, lines, colours, shortcuts, save, PNG export | Owner's PC |
| Wave 1 | Frame tool, artboards, snapping, align, groups, copy/paste, fixes | Partly |
| Wave 2 | Images, strokes, gradients, command palette, find, version snapshots, SVG import/export, 9 bundled open-licence font families, Windows installer script | Partly |
| Pages | Pages with own layers, guides, background; shortcuts window | Owner's PC |
| Wave 3a | Nested frames, clip content, constraints, layer drag-reorder; drop/inner shadow, layer blur | Owner's PC |
| Wave 3b | Pen tool, point editing, booleans, flatten, outline stroke, masks; on-canvas text editing (caret, selection, IME, mixed styles) | Not on owner's PC yet |
| Wave 4 | Auto layout; paint/text/effect styles; variables with modes; components, instances, overrides, simple variants | Not on owner's PC yet |
| Wave 5 | Exact-curve booleans (`linesweeper`); PDF export with selectable text (`krilla`); Inspect mode (Shift+D): read-only canvas, redlines, per-layer size/colour/typography/CSS, HTML+CSS export, assets list, annotations, dev links, ready-for-handoff mark; MCP `inspect`, `export_code` | Virtual display |
| Wave 6 | Prototyping: interactions, actions (navigate, back, scroll to, overlays, change to, open link, set variable/mode, conditionals), transitions incl. smart animate/push/slide with easing and springs, scrolling with fixed/sticky layers, flows; Prototype tab, canvas connections; `rf-proto` engine; full-window presenter (Ctrl+Alt+Enter); MCP prototype play | Virtual display |
| Wave 7 | Assistant panel: chat with Claude (own Anthropic API key, OS credential store) that edits through rf's tools, one undo step per request, asks before big deletions, never touches files | Virtual display (no real API run) |

Workspace crates: `rf-model`, `rf-scene`, `rf-editor`, `rf-render`, `rf-io`, `rf-app`,
`rf-mcp-core`, `rf-mcp`, `rf-proto`, `rf-assist`. Tests grew from about 450 to 936.

Key design choices: styles, variables, instances and layout write results into ordinary layer
fields, so drawing and export need no special cases; one "settle" step runs after every edit in a
fixed order (instances, styles, variables, layout, then prototype flow cleanup), keeping every
user action one undo step. Files from before each wave load and re-save byte for byte.

## 7. Claude and rf
- **MCP server:** `rf-mcp --file x.rf` edits a file headless; `rf-mcp --connect` bridges to the
  running app (local only, random port, token, off by default). The owner added an `rf` entry to
  Claude desktop's config; the first live edit was proven on the PC on 2026-11-29.
- **Token cost test:** recreating the Hytz dashboard wireframe (258 layers) cost about 32–35k
  tokens. That led to quiet batch replies, a `repeat` operation and batch `defaults`; a 100-layer
  reply fell from 9,886 bytes to 925 (ids) or 75 (summary).
- **Assistant panel (wave 7):** first planned free with local models (Ollama); the owner then
  decided **Claude only**, so Ollama was removed. It needs an Anthropic API key (billed per use,
  separate from a Claude subscription). An alternative — driving the Claude Code CLI with the
  owner's subscription instead of a key — was raised but not decided.

## 8. Decisions log
| When | Decision |
|---|---|
| Start | Build an original Rust editor from the REA findings; recommended architecture and options |
| Start | Free/open-source only; no Claude attribution; orchestrate with sub-agents |
| Wave 1 | Switch Windows toolchain to MSVC |
| After first build | First release = almost all of Figma Design + dev handoff, minus community |
| Remote period | Python runner for remote build/run; later locked to a fixed action list |
| 2026-11-29 | Connect Claude to rf live through MCP |
| 2026-11-30 | Pause, then resume; README with screenshots lives in `FIGMA/`; wireframe screenshot is the main one |
| 2026-11-30 | craft-libs, VectorCraft and FigCraft (storytold, MIT/Apache) noted as references; keep building rf ourselves rather than contribute to FigCraft |
| 2026-11-30 | `.fig` import: read-only, after REST JSON import, clean-room from our own saved files, separate from the REA analysis, nothing copied from Figma, "not affiliated" note; rf stays open source |
| 2026-11-30 | Email drafted to a FigCraft contributor about the legal side; no reply found yet |
| 2026-12-05 | Waves restructured (5–13) from the FigCraft parity docs; all suggested extras added over upcoming waves |
| 2026-12-05 | Assistant panel moved up to wave 7; then Claude only, Ollama removed |
| 2026-12-05 | graphify and Ponytail (full) used for all work; stop before the usage limit |
| Open | Variable binding rule: manual edit replaces a binding, app-driven changes keep it — proposed, not confirmed |
| Open | Assistant via API key vs. via the Claude Code CLI subscription |

## 9. Mistakes and what changed because of them
| What went wrong | What changed |
|---|---|
| First commit authored as Claude | History rewritten; every agent brief repeats the no-attribution rule |
| A runner screenshot caught the whole screen incl. chat titles | Not sent, deleted; screenshots capture only rf's window |
| A sync overwrote `FIGMA/.gitignore` | Restored; syncs now exclude hand-merged and local files |
| `start-runner.cmd` used `/dev/null` | Fixed to `nul` |
| Render tests failed on GPU-less Linux CI | They skip loudly there |
| Byte-exact file test failed on Windows CI | `.rf` files marked `-text` in `.gitattributes` |
| Windows CI connection reset on refused MCP requests | Server reads the refused body before replying |
| Fonts listed twice (native + English names) | One name per family, English preferred |
| Inspect hover measured the wrong layer | Hover and redlines use the deepest layer under the pointer |
| UI symbols drew as boxes (→ ▶ ⌖ ⚙ ✓ ✗) | Plain words in UI text |
| MCP prototype players kept in a global list keyed by memory address | Each session/app owns its player |
| Disk filled with build cache | Builds use `CARGO_INCREMENTAL=0` |
| A session restart stopped two agents mid-wave | Partial work survived; agents resumed from transcripts |

## 10. Still to do
**Verify**
- Windows CI for waves 5–7.
- On the owner's PC after a rebuild: waves 3b–7 by hand (pen, booleans, masks, text editing, auto
  layout, styles, variables, components, Inspect, prototypes, presenter, assistant).
- Assistant with a real API key; the key survives a restart (Windows Credential Manager, "rf").
- Wave 4 features working together (an auto-layout component instance re-laying out with
  variable modes).
- Windows specifics: IME and dead keys, Ctrl+Alt shortcuts on non-US keyboards, firewall prompt
  for the local server; the font-list fix on the real font list.

**Known gaps**
- Prototypes: open link shows the URL instead of opening a browser; change to skips nested
  instance copies; no momentum scrolling; presenter shares the editor window.
- PDF export leaves out shadows and blur; background blur is stored but not drawn.
- A variable binding always wins over a manual edit (pending the open decision).
- Siblings in auto layout reflow on release, not while dragging.

**Waves ahead** (details in ROADMAP.md)
- Wave 8 — depth: component properties and exposed nested instances, push changes to main,
  variable aliases/scopes and token JSON, auto layout wrap/grid/baseline/auto gap, layout grid
  styles, sections, background blur, arcs, PDF effects as images, clickable dev links,
  React+Tailwind export.
- Wave 9 — interchange: Figma REST JSON, `.fig` (as decided), Sketch, Penpot, fuller SVG,
  EPS/AI/DXF/EMF/PSD/Affinity.
- Wave 10 — polish: spell check, crash-safe saves, colour models and eyedropper, select-layer
  menu, rotation origin, batch rename, themes, accessibility, print, one command registry, icon
  and UI kit panel, contrast and colour-blind checks, auto-save.
- Wave 11 — local libraries, image editing, prototype recording, scripts panel.
- Wave 12 — large-file performance, macOS and Linux builds, browser build.
- Wave 13 — code to design, collaboration over a local network.
- Smaller carry-overs: trim the ~40-minute Windows CI job; screenshot input for the assistant.
