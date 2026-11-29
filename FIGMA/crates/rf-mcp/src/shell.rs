//! The MCP server shell shared by the headless and the live server: tools come from
//! `rf_mcp_core::list_tools`, calls go to an `Exec` (which runs `rf_mcp_core::call_tool`
//! wherever the editor lives).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use rf_mcp_core::{instructions, list_tools, Content, Mode, ToolOutput};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler};
use serde_json::Value;

/// Runs one tool call `(name, arguments)` and resolves to its result.
pub type Exec = Arc<dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = ToolOutput> + Send>> + Send + Sync>;

#[derive(Clone)]
pub struct RfServer {
    mode: Mode,
    exec: Exec,
    tools: Arc<Vec<Tool>>,
}

impl RfServer {
    pub fn new(mode: Mode, exec: Exec) -> Self {
        let tools = list_tools(mode)
            .into_iter()
            .map(|t| serde_json::to_value(t).and_then(serde_json::from_value::<Tool>).expect("tool specs are valid MCP tools"))
            .collect();
        RfServer { mode, exec, tools: Arc::new(tools) }
    }
}

/// A core tool result as an MCP result (images as base64 PNG).
pub fn to_result(out: ToolOutput) -> CallToolResult {
    let blocks = out
        .content
        .into_iter()
        .map(|c| match c {
            Content::Text(t) => ContentBlock::text(t),
            Content::Png(png) => ContentBlock::image(base64(&png), "image/png"),
        })
        .collect();
    if out.is_error { CallToolResult::error(blocks) } else { CallToolResult::success(blocks) }
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= c.len() {
                out.push(T[(n >> shift) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

impl ServerHandler for RfServer {
    fn get_info(&self) -> ServerConfig {
        let name = match self.mode {
            Mode::Headless => "rf-mcp",
            Mode::Live => "rf-live",
        };
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(name, env!("CARGO_PKG_VERSION")))
            .with_instructions(instructions(self.mode))
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools.as_ref().clone()))
    }

    async fn call_tool(&self, request: CallToolRequestParams, _context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.map(Value::Object).unwrap_or(Value::Null);
        let out = (self.exec)(request.name.into_owned(), args).await;
        Ok(to_result(out).into())
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.iter().find(|t| t.name == name).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        let cases = [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("foobar", "Zm9vYmFy")];
        for (raw, enc) in cases {
            assert_eq!(base64(raw.as_bytes()), enc);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn every_core_tool_converts_and_descriptions_are_concise() {
        for mode in [Mode::Headless, Mode::Live] {
            let s = RfServer::new(mode, Arc::new(|_, _| Box::pin(std::future::ready(ToolOutput { content: vec![], is_error: false }))));
            assert_eq!(s.tools.len(), list_tools(mode).len());
            for t in s.tools.iter() {
                let d = t.description.as_deref().unwrap_or("");
                assert!(!d.is_empty() && d.len() < 900, "keep descriptions concise: {d}");
                assert_eq!(t.input_schema.get("type").and_then(Value::as_str), Some("object"), "{}", t.name);
            }
        }
    }
}
