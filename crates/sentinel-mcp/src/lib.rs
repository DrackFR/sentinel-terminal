//! # sentinel-mcp
//!
//! Sentinel's MCP server (parity batch X; PersonalBB `mcp_server.py`): a stdio server that
//! lets Claude Desktop, Claude Code or any MCP client read Sentinel's local data.
//!
//! It speaks JSON-RPC 2.0 over stdin/stdout, one message per line (the MCP stdio
//! transport), never listens on a port and never opens the vault. Each tool call is
//! forwarded to the **running** host as one `mcp.read` over the host's local `SHP1`
//! endpoint (Named Pipe / Unix socket), authenticated as the least-privileged `Squant`
//! role with the per-session ticket the host writes while the bridge is on
//! (`sentinel_core::mcp_wire`). The host decides what may be read (a closed list of
//! read-only ops), caps the call rate and logs the calls; this process only translates.
//!
//! The JSON-RPC layer is hand-rolled (stdlib + `serde_json`), like PersonalBB's: the
//! surface is four methods, and it keeps the dependency tree free of HTTP crates.
#![forbid(unsafe_code)]

pub mod client;
pub mod rpc;

/// Stable identifier of this layer.
pub const CRATE_ID: &str = "sentinel-mcp";

/// Name of the upstream layer this crate builds on (compile-time proof of the S1 edge).
pub const UPSTREAM: &str = sentinel_core::CRATE_ID;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_links_core() {
        assert_eq!(super::CRATE_ID, "sentinel-mcp");
        assert_eq!(super::UPSTREAM, "sentinel-core");
    }
}
