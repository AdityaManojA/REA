//! The app's command registry over MCP (Live mode only): list_commands and run_command.
//!
//! The registry (menus, shortcuts, the quick-actions palette) lives in the app, so the app
//! answers these two tools itself before handing a call to `call_tool`; this module only
//! describes them, so they are listed with every other tool. Reaching the dispatcher here
//! means no registry is attached (a test, or a host without one).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, Mode, ToolOutput, ToolSpec, READ};
use crate::{Ctx, NoParams, ToolError};

pub const LIST_COMMANDS: &str = "The app's scriptable commands (the same ones as its menus, shortcuts and quick-actions \
palette): rows {id, label, keys, enabled}. enabled: the command applies now (e.g. align needs a selection). Commands that \
open a dialog or a panel, or use the clipboard, need the user and are not listed.";
pub const RUN_COMMAND: &str = "Run one app command by id (from list_commands), as if the user chose it: e.g. \
\"edit.group\", \"align.left\", \"shape.union\", \"arrange.front\", \"edit.undo\". It acts on the current selection (set it \
with set_selection first). One undo step. Returns {id, changed}.";

/// `run_command`'s input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunCommandParams {
    /// A command id from list_commands, e.g. "edit.group".
    pub id: String,
}

/// One row of `list_commands`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CommandRow {
    pub id: String,
    pub label: String,
    /// The default shortcut ("" = none).
    pub keys: String,
    pub enabled: bool,
}

/// `run_command`'s result.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RunCommandOut {
    pub id: String,
    /// Whether the document, the selection or the view changed.
    pub changed: bool,
}

pub(crate) fn tools(mode: Mode) -> Vec<ToolSpec> {
    if mode != Mode::Live {
        return Vec::new();
    }
    vec![
        ToolSpec { name: "list_commands", description: LIST_COMMANDS, input_schema: schema::<NoParams>(), annotations: READ },
        ToolSpec { name: "run_command", description: RUN_COMMAND, input_schema: schema::<RunCommandParams>(), annotations: edit(true, false) },
    ]
}

pub(crate) fn call(_ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    match name {
        "list_commands" | "run_command" => {
            Ok(ToolOutput::error(&ToolError::new("this host has no command registry", "use the other tools; commands run only in the rf app")))
        }
        _ => Err(args),
    }
}
