# Handover for the next working session

State on 2026-12-05: waves 1–8 of [ROADMAP.md](ROADMAP.md) are done (1,006 tests, clippy
clean); wave 8 is on branch `claude/project-thread-ydvbdi` awaiting merge. The full history and every decision so far are in
[`docs/rf-history.md`](../docs/rf-history.md). Next is **wave 9 — interchange** (see the roadmap table), then waves 10 onward.

## How the work is run
- The owner's rules: no Claude/AI attribution anywhere in commits, PRs, code or docs; simple beats
  complex; surgical changes; fix root causes; free/open-source dependencies only, with licences on
  the accepted list in `about.toml`; act as an orchestrator — split a wave into parts and give each
  part to a sub-agent on a model that fits the work (Sonnet for well-defined parts, Opus for design).
- Use the code graph and the Ponytail skills:
  `pip install graphifyy` (if missing) then `graphify install --platform claude`,
  `graphify . --code-only && graphify cluster-only .` inside `FIGMA/`; query with
  `graphify explain "<symbol>"` / `graphify path "<A>" "<B>"` before reading whole files.
  Ponytail: install the skills from https://github.com/DietrichGebert/ponytail (`skills/*`) into
  `~/.claude/skills/` and follow the `ponytail` skill at full level. Keep `graphify-out/` out of commits.
- Build with `CARGO_INCREMENTAL=0` (the cloud workspace disk is small). CI runs
  `cargo clippy --workspace --all-targets --locked -- -D warnings` and
  `cargo test --workspace --locked -- --test-threads=1` on Ubuntu and Windows.
- Regenerate `THIRD-PARTY-LICENSES.html` after dependency changes:
  `cargo about generate about.hbs -o THIRD-PARTY-LICENSES.html`.
- Before pushing a wave: run both CI commands for the whole workspace, test the new screens on a
  virtual display, update ROADMAP.md (status per row) and README.md (features, status line), commit
  without attribution, push, then check CI.

## Testing screens without a GPU
Install `xvfb xdotool imagemagick mesa-vulkan-drivers`, then run the app on a virtual screen with
software Vulkan and drive it with xdotool:

```sh
export DISPLAY=:99 VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json WGPU_BACKEND=vulkan
Xvfb :99 -screen 0 1600x1000x24 &
target/debug/rf some.rf &
sleep 25
WID=$(xdotool search --name '^rf' | head -1)
xdotool windowsize $WID 1600 1000 windowmove $WID 0 0 windowfocus --sync $WID   # keys need focus
xdotool mousemove 860 16 click 1; sleep 3; import -window root shot.png
```

`rf-mcp --file doc.rf` drives a document headless over MCP (JSON-RPC on stdin/stdout): handy to
build test documents and to play prototypes (`prototype_play`, `prototype_input`, `prototype_state`).

## Known gaps carried forward
- The UI font lacks some symbols (→ ▶ ⌖ ⚙ ✓ ✗ draw as boxes): use plain words in UI text.
- Prototypes: change to skips nested instance copies; no momentum scrolling; the presenter replaces the editor in the same window.
- Wave 8 parts were checked by headless UI and render tests (software Vulkan), not yet by hand on a
  virtual display or the owner's PC. Limits per feature are in the wave 8 rows of ROADMAP.md.
- New MCP tools from wave 8 are not yet on the assistant's tool allow-list (`rf-assist/src/context.rs`).
- SVG export leaves out background blur.
- Assistant panel: only tested against a stand-in for Anthropic's API; on Linux the key lasts until
  logout. A subscription-based option (driving the Claude Code CLI instead of an API key) was
  discussed but not decided.
- The owner's PC still runs a build from partway through wave 3; it needs a rebuild
  (`build-and-run.cmd`) to try waves 3–8.
