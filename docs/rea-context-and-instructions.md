# REA — Context, Instructions & Troubleshooting

**Consolidated reference for using REA (github.com/morluto/rea) with an AI agent.**
Compiled 2026-11-29. This document combines: what REA is and how to connect it, how to
prompt your agent to use it, and the known issues/bottlenecks with mitigations.

---

# Part 1 — Context: What REA is

**REA (Reverse Engineer Anything)** is one MCP server for reverse engineering across
binaries, applications, and runtime behavior. It connects your agent to tools for
inspecting native binaries, JavaScript/Electron apps, .NET assemblies, websites,
Android apps, firmware, and recorded runtime/network activity. Analysis runs **locally**;
every result is an **Evidence** record (locations, confidence, limitations) so the agent
can distinguish what it observed from what it inferred.

**One-time setup (required before prompting):**

```bash
npx rea-agents setup
```

- Run from a **trusted directory outside the project you plan to analyze**.
- Choose your agent, review and approve the plan, then **fully restart the agent**.
- Setup registers REA's MCP server and installs the matching investigation skill.
- Requirements: Node.js 22.x (≥22.19), 24.x (≥24.11), or 26+, plus npm.
- Native analysis uses Hopper, Ghidra, IDA, or Kuna (your own installs, or Hopper via
  setup with approval). Static JavaScript/.NET inspection needs no native engine.
- Official sources only: **github.com/morluto/rea**, **rea.tools**, **rea-agents** npm
  package. Look-alike repos with copied READMEs are not official.

**Key concepts for prompting:**

- The agent talks to REA through **MCP tools** plus six **guided workflows** (prompts):
  `investigate_feature`, `compare_application_versions`, `trace_crash`,
  `verify_reconstruction`, `audit_residual_unknowns`, `prepare_bounded_process_capture`.
- Tool results include **Evidence inline**; Evidence IDs are references, not payloads.
- The CLI uses the same workflows and Evidence format (handy for CI / one-shot tasks):
  ```bash
  npx -y rea-agents@latest analyze-javascript-application /abs/path/to/app --json
  ```

---

# Part 2 — Instructions: How to prompt your agent to use REA

## The prompt formula

A high-quality REA prompt has four ingredients:

1. **Target** — the app/binary and its exact path (REA runs locally; it needs to know
   what to open).
2. **Question** — the specific feature or behavior you want explained.
3. **Evidence requirement** — ask it to show the trace/code it used, not just a summary.
4. **Deliverable** — explanation, reconstruction, or a ported implementation, plus what
   remains unknown.

## Copy-paste prompt templates

**Feature reverse-engineering (canonical use case):**
> Understand how [feature] works in [app], show me the evidence from the binary/code
> trace, and explain exactly how it's implemented. Distinguish what you directly
> observed from what you inferred, and list anything you couldn't determine.

**Copying a feature into your own project:**
> Investigate [feature] in [app] at [/absolute/path/to/app] using REA. Trace the
> relevant code end-to-end, show me the evidence, then build a similar feature for my
> project and explain how the original works.

**JavaScript/Electron apps** (extracted app directory or ASAR; no native engine needed):
> Analyze the JavaScript application at [/absolute/path/to/app] with REA. I want to
> understand how [feature] is implemented — identify the modules, the import/IPC flow
> involved, and show the evidence for each step.

**Native binary analysis:**
> Open [/path/to/binary] with REA and trace how [behavior/function] works. Show me the
> pseudocode and assembly you used as evidence, note the analysis provider you used, and
> clearly flag any uncertainty or unresolved unknowns.

**Crash / bug tracing:**
> Use REA to correlate this crash [describe the symptom] in [app/binary at path] with
> the static code paths that lead to it. Use REA's `trace_crash` workflow and report the
> evidence behind each conclusion.

**Version comparison:**
> Using REA's `compare_application_versions` workflow, compare [app v1 path] and
> [app v2 path], and explain what changed in [feature].

## Pro-tips that make prompts land better

- **Let the guided workflows do the work.** Your agent can call MCP `prompts/list` then
  `prompts/get` — e.g. name `investigate_feature` with
  `{"feature": "offline search", "document": "Notes"}`. Mentioning the workflow name in
  your prompt ("use REA's `investigate_feature` workflow") reliably steers it.
- **Ask it to keep observations, inferences, and unknowns distinct** — REA's own
  prompts enforce this; explicitly requesting it gets more honest reports.
- **State the deliverable precisely**: "explain only" vs. "reconstruct in C/C++ and
  verify against the original" produce very different effort. If you want verification,
  ask for it (`verify_reconstruction` evaluates against retained evidence).
- **Give the exact path and target type** (Electron app, .NET assembly, firmware image,
  website). REA covers many targets and the right tools depend on what you point it at.
- **Name the target type in your prompt** ("Electron app", ".NET assembly") — a turn
  only surfaces the REA tools your words point at, which keeps context free for results.
- **Don't over-specify the method.** The installed skill already contains the workflow;
  supply target, question, and expected output. If it drifts, narrow with a follow-up
  like "stay within the retained evidence from the last analysis step."
- **For CI / terminal use**, drive the CLI directly and keep the agent for reasoning:
  ```bash
  rea analyze /abs/path/to/app --json > evidence.json
  ```

## Prompt-side guardrails (from the known issues)

- Ask the agent to **use summary views and targeted queries**, not full raw dumps —
  raw results can overflow context by orders of magnitude (see Part 3).
- Require **evidence IDs / offsets** for every conclusion; ask it to report
  limitations rather than guess.
- Prefer **small, scoped prompts** over one giant investigation; split the question if
  the model stalls.
- Tell the agent which **analysis provider** to use when you know (Ghidra vs Hopper),
  and to report if a provider is unavailable instead of silently degrading.

---

# Part 3 — Known issues, bottlenecks & mitigations

*(Full content of `rea-issues-and-mitigations.md`.)*

## 1. Setup & agent-integration failures

### Agent doesn't see REA's tools after setup
- **Cause:** The agent loaded its configuration before setup ran, or only the skill was
  installed without the MCP registration (e.g. via skills.sh `npx skills add morluto/rea
  --skill reverse-engineer-anything` — the skill teaches workflows but does **not**
  register the MCP server).
- **Fix:** Fully restart (quit and reopen) every agent named in the setup completion
  message. Run `npx rea-agents@latest doctor --client <client> --json` (e.g.
  `--client codex`, `--client claude_code`, `--client cursor`). If only a skill is
  installed, run `npx rea-agents setup` to add the MCP registration too.

### Tool-schema validation errors break *every* agent ("Failed to validate tool
mcp_rea_build_call_path", "tool parameters array type must have items", RE2 gateway
regex breakage)
- **Cause:** Advertised JSON Schema bugs in specific releases (6.2.0–6.9.0 era; issues
  #3576, #4736, #10830). VS Code's stricter validator rejected array/tuple schemas; some
  gateways broke on a Unicode regex pattern — in #10830 users reported *all* agents
  stopped working with 6.9.0.
- **Fix:** **Update first** — `rea update` (global install) or `npx rea-agents@latest
  setup` (npx), restart the agent, retry. If a specific release is broken, temporarily
  pin/roll back to the last good version. These were fixed in subsequent releases
  (tuple→prefixItems fix 204b9f3, client-schema CI checks).

### Setup writes to a config file the client never reads
- **Cause:** Client-specific config drift. Examples: VS Code Copilot harness reads
  `~/.copilot/mcp-config.json`, not the profile `mcp.json` REA wrote (issue #15031);
  Antigravity workspace `.agents/mcp_config.json` isn't a REA target (issue #15033); a
  custom `CLAUDE_CONFIG_DIR` must be consistent across setup, doctor, and the running
  client.
- **Fix:** Check the exact config path the client actually loads, compare with
  `setup --dry-run` output. Don't delete the whole MCP config file to remove one stale
  entry — other tools may share it. Re-run setup for the correct target.

### Source-checkout registrations break (MODULE_NOT_FOUND on dist/main.js)
- **Cause:** Running setup from a git checkout persists registrations pointing at
  `scripts/rea.mjs`, which needs the gitignored `dist/` build artifacts.
- **Fix:** Run `npm run build` first, or use the published `rea-agents` npm package
  rather than a checkout.

### Wrong Node.js / Bun version
- **Cause:** REA requires Node.js 22.x (≥22.19), 24.x (≥24.11), or 26+. Bun global
  updates require Bun ≥1.2.17.
- **Fix:** Upgrade Node/Bun before setup; the error message will name the offending row.

## 2. Analysis-engine (provider) bottlenecks

### Ghidra/Hopper startup timeouts on large binaries
- **Cause:** Cold-start auto-analysis of a large PE/ELF can run **300+ seconds**
  (measured up to ~330 s), while default MCP client timeouts are ~60 s — the first
  `open_binary`/`binary_overview` query fails.
- **Fix:**
  - Raise provider startup budgets: `REA_GHIDRA_STARTUP_TIMEOUT_MS` and
    `REA_HOPPER_STARTUP_TIMEOUT_MS` (e.g. 60000+).
  - Raise the client request timeout to ~360,000 ms.
  - Memory: headless decompiler runs can consume 2–6 GB RAM — plan RAM accordingly.

### Hopper won't start headless / provider not detected
- **Cause:** On macOS, a first-run dialog asks for demo mode or license activation —
  unattended jobs fail until it's completed in the same user session. Ghidra/IDA need a
  working standalone install; REA only auto-installs Hopper.
- **Fix:** Open Hopper manually once and complete activation; verify with
  `npx rea-agents@latest providers --json` and `rea doctor --provider ghidra --json`.
  Windows Ghidra support is **experimental** — prefer Hopper on Windows, or test early.

### Linux: "ps command not found / not compatible"
- **Cause:** Ghidra, JADX, firmware tool launches and static JS/Electron analysis
  require a **procps-compatible `ps`** on REA's PATH for process-ownership checks.
- **Fix:** Install `procps` or `procps-ng` and ensure `ps` is on PATH.

### Native provider failure blocks everything
- **Fix:** A native-provider failure does **not** block static JavaScript inspection —
  fall back to JS/Electron or CLI analysis while you fix the provider.

### Commercial tool licensing
- Hopper/IDA/JEB require your own valid licenses. REA grants no license. Use
  trials/demos within vendor terms — don't expect setup to make them work without
  activation.

## 3. Token, context & cost bottlenecks (the biggest issue class)

### Output is too large for the agent's context
- **Cause:** REA returns evidence-rich results by design, and volume explodes with
  target size:
  - ~**60,000 output tokens per KB of JavaScript** (measured: 8-file Electron app =
    209,619 tokens; 500 files = 52.9M tokens; 883 files aborted).
  - A 2 MB binary with thousands of functions produces a session you must prune; one
    real run produced a **140 MB JSON**; docs mention a **334 MB** case for Obsidian.
  - Native responses repeat the full Evidence envelope (~5 KB) per call — a 66-call
    session got 800 KB of mostly repeated envelope; `get_call_graph` with 518 nodes
    returned 253 KB (83% repeated limitation text).
  - Over-budget MCP responses (>10 MiB stdio budget) are **refused outright** — e.g.
    `list_strings` on a 28k-function binary, `inspect_native_load_image` with 56k
    relocations.
- **Fix / mitigations:**
  - Have the agent read **summary views** (`inspect_analysis_view`, summary detail),
    never the full raw result.
  - Use the **agent result budget**: `REA_AGENT_RESULT_BUDGET_BYTES` (default 49,152
    compact JSON bytes ≈ 12k tokens). Over-budget results return the producer's summary
    plus a recovery call — nothing is refused or silently truncated. Pass `detail
    complete` / `--detail complete` when you genuinely need full inline Evidence.
  - Keep transport cap in sync: `REA_MCP_MAX_RESPONSE_BYTES` must be matched by a
    larger client receive buffer, otherwise the connection drops.
  - Page with `--token-limit` / `--token-offset` (CLI) and use targeted queries
    (`search_strings`) instead of full inventories (`list_strings`).
  - Export/snapshot results to files and grep/filter with scripts instead of pushing
    everything into context.

### The tool catalog itself burns context
- **Cause:** `tools/list` returned ~**2.1 MB for 133 tools** (outputSchema = 65% of
  payload); current versions advertise 207 tools. With clients that load all tools
  eagerly and no selective loading, a single trivial message consumed **~400,000 tokens
  (~$160)**. With tool search enabled, overhead drops to ~3,500 tokens — negligible.
- **Fix:**
  - Use an agent with **selective/tool-search loading** (Claude Code's tool search).
  - Compact the catalog: `REA_MCP_OUTPUT_SCHEMA_PROFILE=compact` (omits/caps verbose
    output schemas at 4,096 bytes; models don't consume outputSchema anyway).
  - Narrow tool families with `REA_MCP_TOOL_FAMILIES` so only relevant tools are
    advertised.
  - Or drive REA from the **CLI** (`rea analyze ... --json > out.json`) and keep the
    agent's context for reasoning only.

### Small/local models run out of context mid-run
- **Cause:** REA's results are large; a 9B model at 32k context "ran out of context"
  and stopped mid-answer.
- **Fix:** Raise the context window (≥64K), use a larger model for REA work, and
  **split the question into smaller, scoped prompts**. A turn only gets the REA tools
  your words point at — naming the target type ("Electron app", ".NET assembly") steers
  the right tools and saves context.

## 4. Analysis-quality pitfalls

### Wrong symbol names / searches miss the real code
- **Cause:** Decompiler naming differs from expectations (e.g. Ghidra names imports
  `SHELL32.DLL::ShellExecuteExW`, so searching "ShellExecuteExW" fails). First
  string/symbol hits often land in logging wrappers — the real launcher sat one caller
  higher in one documented case.
- **Fix:** Search by the fully-qualified import name; start broad, then follow
  **callers/callees and xrefs** upward rather than trusting the first hit.

### Agent hallucinates beyond the evidence
- **Cause:** An agent summarizing without the Evidence bundle can fabricate control
  flow.
- **Fix:** In prompts, require the agent to cite evidence IDs / offsets, keep
  observations vs. inferences vs. unknowns distinct (REA's own prompts enforce this),
  and spot-check one claim yourself. REA's evidence contract (locations, confidence,
  limitations) exists for this — use it.

### Expectations gap: no source recovery
- REA explains *how* features work (pseudocode/assembly + evidence); it does **not**
  recover original source or produce a working copy. You still design and implement.
  Plan prompts accordingly (explain/verify/reconstruct, not "give me the source").

## 5. Version drift, security & scope

### Using a look-alike repository
- The official sources are **github.com/morluto/rea**, **rea.tools**, and the
  **rea-agents** npm package. Copied READMEs / similarly named repos are not official —
  setup from them is a supply-chain risk. Always install from the official package.

### Rapid release churn
- REA changes quickly; bugs appear and get fixed within days (several above were closed
  within days of being filed). Pin the version you rely on, and make **"update first"**
  your default reaction to any bug.

### Security & legal scope
- Analysis runs locally, but the **agent's model provider** has its own data policy —
  tool results (which may include proprietary code) travel to it. Don't assume
  end-to-end locality.
- Runtime capture runs the target with your user permissions; the security boundary is
  **local-user** — fine for a dev workstation, wrong for multi-tenant CI unless isolated.
- Only analyze software you own or are authorized to examine (REA's own disclaimer).

### Reporting a useful bug
- Record: REA version, host OS, provider, target format, exact command, and error output.
  Update first, retry the same small task, then open an issue if it persists.

## Quick-reference mitigation checklist

| Symptom | First action |
|---|---|
| Agent can't see REA tools | Fully restart agent; `rea doctor --client <client> --json` |
| Schema/validation errors on every call | `rea update` or `npx rea-agents@latest setup`, restart, retry |
| Ghidra/Hopper timeout on big binary | `REA_GHIDRA_STARTUP_TIMEOUT_MS` / `REA_HOPPER_STARTUP_TIMEOUT_MS` + client timeout 360 s |
| Linux tool launch fails | Install `procps`, verify `ps` on PATH |
| Output blows up context | Summary views; `REA_AGENT_RESULT_BUDGET_BYTES`; `--token-limit/--token-offset`; export & grep |
| Huge `tools/list` context cost | `REA_MCP_OUTPUT_SCHEMA_PROFILE=compact`; `REA_MCP_TOOL_FAMILIES`; tool-search-capable agent; or CLI-only |
| Small model stalls | Context ≥64K, bigger model, split into smaller prompts |
| Searches miss real code | Use qualified import names; follow xrefs/callers |
| Agent invents conclusions | Require evidence IDs/offsets; verify a claim yourself |
| Any unexplained bug | Update first, then retry same small task |

---

## Related files

- `rea-issues-and-mitigations.md` — standalone issues & mitigations reference (its full
  content is embedded above in Part 3).
