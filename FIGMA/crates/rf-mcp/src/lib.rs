//! MCP servers for rf, over the tool layer in `rf-mcp-core`:
//! - [`shell`]: the rmcp server handler both servers share;
//! - [`live`]: the server inside the running app (Streamable HTTP on loopback, token auth);
//! - [`bridge`]: `rf-mcp --connect`, a stdio relay to the live server;
//! - [`discovery`]: the file through which the bridge finds the app;
//! - [`http1`]: the tiny loopback HTTP client the bridge (and tests) use.
//!
//! The headless stdio server is the `rf-mcp --file` binary (`main.rs`).

pub mod bridge;
pub mod discovery;
pub mod http1;
pub mod live;
pub mod shell;
