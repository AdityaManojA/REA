# REA

Notes and code from reverse-engineering work done with
[REA](https://github.com/morluto/rea), and a Rust vector design editor built from the
findings.

## Contents

| Path | What it is |
|---|---|
| `FIGMA/` | The Rust editor workspace (`rf`): see its README for build and run steps |
| `docs/rea-figma-findings-and-rust-architecture.md` | Findings from analysing the Figma desktop shell (126.10.10), the Rust architecture, roadmap and open questions |
| `docs/rea-figma-rust-prompt.md` | The prompt that produced the report |
| `docs/rea-context-and-instructions.md` | How to set up and prompt REA, with known issues |

## Status

- Research: desktop shell analysed. The editor engine was not observable from the installed app.
- Build: phase 4 of 4 is in `FIGMA/`: an interface (toolbar, top bar, properties panel, layers list) and text nodes in the engine, on top of the editing, save, open and export features. The interface and text have not yet been tried on screen; a Text tool is still to be connected.
