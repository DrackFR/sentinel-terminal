//! # sentinel-mcp
//!
//! Native MCP server (stdio transport). `SPEC-0011` only scaffolds the crate boundary;
//! `SPEC-0014` fills it. Rule S1 edges are audited by `tools/check_deps.py`.
#![forbid(unsafe_code)]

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
