# REA

Notes and code from reverse-engineering work done with
[REA](https://github.com/morluto/rea), and a Rust vector design editor built from the
findings.

## Contents

| Path | What it is |
|---|---|
| `FIGMA/ROADMAP.md` | Feature roadmap to the first release, with status |
| `FIGMA/` | The Rust editor workspace (`rf`): see its README for build and run steps |
| `docs/rea-figma-findings-and-rust-architecture.md` | Findings from analysing the Figma desktop shell (126.10.10), the Rust architecture, roadmap and open questions |
| `docs/rf-research-fonts-libraries-packaging.md` | Research on free fonts, Rust libraries for missing features, and packaging for Windows |
| `docs/rea-figma-rust-prompt.md` | The prompt that produced the report |
| `docs/rea-context-and-instructions.md` | How to set up and prompt REA, with known issues |

## Status

- Research: desktop shell analysed. The editor engine was not observable from the installed app.
- Build: `FIGMA/` holds the editor: canvas, editing tools, text with nine bundled open-licensed font families, save/open/export, and an interface with toolbar, properties panel and layers list. Windows packaging (icon, installer script, release workflow) is written but not yet verified on Windows.
