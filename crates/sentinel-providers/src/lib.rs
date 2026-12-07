//! # sentinel-providers
//!
//! External data connectors (TET trait), centralized GCRA / token-bucket rate
//! limiting and WebSocket lifecycle management. Depends only on `sentinel-core`
//! and is never imported by `apps/desktop` (Rule S1).
//!
//! `SPEC-0001` only bootstraps the crate boundary; connectors land in later specs.

/// Stable identifier of this layer.
pub const CRATE_ID: &str = "sentinel-providers";

/// Name of the upstream layer this crate builds on (compile-time proof of the S1 edge).
pub const UPSTREAM: &str = sentinel_core::CRATE_ID;

#[cfg(test)]
mod tests {
    #[test]
    fn depends_only_on_core() {
        assert_eq!(super::UPSTREAM, "sentinel-core");
    }
}
