//! Auto-layout tools (wave 4, part 1). Planned: `layout` and `item` fields on create, update and get_nodes (in `types.rs` / `lib.rs`), and any layout-only tools here.
//!
//! Each tool is added inside this module only: its spec in `tools` (name, description,
//! `dispatch::schema::<Params>()`, hints) and its arm in `call` (parse with
//! `dispatch::parse`, run an `impl Ctx` method, wrap with `ToolOutput::json`). The
//! dispatcher lists and routes the group (`dispatch::GROUPS`).

use serde_json::Value;

use crate::dispatch::{Mode, ToolOutput, ToolSpec};
use crate::Ctx;

/// This module's tools in `mode` (none yet).
pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    Vec::new()
}

/// Runs tool `name` when it is one of `tools`; otherwise hands `args` back.
pub(crate) fn call(_ctx: &mut Ctx<'_>, _name: &str, args: Value) -> Result<ToolOutput, Value> {
    Err(args)
}
