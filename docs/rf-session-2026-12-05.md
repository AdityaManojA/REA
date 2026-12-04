# rf — session summary, 2026-11-30 to 2026-12-05

rf is an open-source, Figma-like vector design editor in Rust (GitHub `AdityaManojA/REA`, editor in
`FIGMA/`, owner's PC folder `D:\Projects\REA\FIGMA`). This session took it from wave 4 to wave 7.
The repo's `FIGMA/HANDOVER.md` has the working rules and workflow; `FIGMA/ROADMAP.md` has every
wave with per-row status.

## Where things stand
- Waves 1–7 done and pushed. Last commit: `0577e86` "Wave 7: assistant panel". 936 tests; clippy
  clean on the whole workspace. CI for the last pushes was still running at the end of the session
  (Ubuntu passed for wave 6; Windows not yet confirmed for waves 5–7).
- Next: **wave 8 — depth on waves 3 and 4** (component properties, variable aliases/scopes, design
  token JSON, auto layout wrap/grid/baseline, sections, background blur drawn, arcs, React+Tailwind
  export, PDF effects as images, clickable dev links), then waves 9–13.
- The owner's PC still runs a build from partway through wave 3: rebuild with `build-and-run.cmd`
  to try waves 3–7.

## What was built this session
- **Wave 5 — fixes and developer handoff:** booleans on exact curves (`linesweeper`, `i_overlay`
  removed); PDF export with selectable text (`krilla`; shadows/blur reported as left out); Inspect
  mode (Shift+D): read-only canvas, redlines on hover, sizes/colours/typography/CSS per layer,
  HTML+CSS export of a frame, assets list, annotations, dev links, ready-for-handoff mark that
  notices later edits; MCP `inspect` and `export_code`.
- **Wave 6 — prototyping:** interactions (click, hover, press, drag, keys, mouse events, delays),
  actions (navigate, back, scroll to, overlays, change to, open link, set variable/mode,
  conditionals), transitions incl. smart animate/push/slide with easing and springs, scrolling
  frames with fixed/sticky layers, flows; Prototype tab, connections drawn and dragged on canvas;
  new `rf-proto` engine; full-window presenter (Ctrl+Alt+Enter); MCP can play prototypes headless.
- **Wave 7 — assistant panel:** chat inside rf that edits the document through rf's own tools,
  one undo step per request, asks before big deletions, never touches files. Claude only (owner's
  decision; local models removed) with the owner's own Anthropic API key in the OS credential
  store. Not yet run against the real API.

## Decisions made
- Keep building rf ourselves (not contributing to FigCraft); borrow MIT/Apache crates and ideas.
- `.fig` import: read-only, after Figma REST JSON import, written clean-room from our own saved
  files, separate from the REA app analysis, no Figma code/docs copied, "not affiliated" note.
  rf stays open source.
- Assistant: Claude only via API key. A subscription-based option (panel drives the Claude Code
  CLI instead of an API key) was raised but not decided.
- Extra features added to the roadmap: React+Tailwind export (wave 8); icon/UI kit panel,
  contrast and colour-blind checks, auto-save (wave 10); local libraries, image editing,
  prototype recording, scripts panel (wave 11); large-file performance, macOS/Linux and browser
  builds (wave 12); code-to-design, LAN collaboration (wave 13).

## Reference projects found (MIT/Apache, noted in the roadmap)
- FigCraft (same product category; its `docs/*-parity.md` files are the best Figma feature
  checklist), VectorCraft (Illustrator-class), craft-libs (~250 crates incl. readers for `.fig`,
  Figma REST, Sketch, Penpot, PDF, spell check).
- An email to a FigCraft contributor about the legal side of `.fig` was drafted; no reply yet.

## How the owner wants work done
- No AI attribution anywhere on GitHub (commits, PRs, code, docs).
- Simple beats complex; surgical changes; fix root causes; free options only.
- Orchestrate: split waves across sub-agents on fitting models (max two at a time on the small
  cloud machine), review their work, test screens before pushing.
- Use graphify (code graph) and the Ponytail skills at FULL level to save tokens.
- Stop starting new waves when the usage budget runs low; finish and push what's in progress and
  update `HANDOVER.md` first.

## Open items
- Confirm CI on Windows for waves 5–7.
- First real run of the assistant with an API key; check the key survives a restart.
- Variable binding rule (manual edit replaces a binding; app-driven changes keep it) proposed,
  not yet confirmed.
- Known gaps: open link doesn't open a browser; change to skips nested instance copies; no
  momentum scrolling; PDF leaves out shadows/blur; UI font lacks some symbols (use plain words).
