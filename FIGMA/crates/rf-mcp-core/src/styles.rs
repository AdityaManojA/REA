//! Style tools (wave 4, part 2). Planned: list_styles, create_style, update_style, delete_style here; a `style` field on update.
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
