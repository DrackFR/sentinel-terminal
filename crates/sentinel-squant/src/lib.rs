//! # sentinel-squant
//!
//! Sentinel SQuant: Rust supervisor of the persistent `uv` Python worker pool, Apache Arrow IPC /
//! shared-memory bridge, read-only storage access and `as_of_date` enforcement.
//! Depends only on `sentinel-core` (Rule S1).
//!
//! `SPEC-0001` only bootstraps the crate boundary; the worker pool lands in later specs.

/// Stable identifier of this layer, surfaced by the desktop boot health stub.
pub const CRATE_ID: &str = "sentinel-squant";

/// Name of the upstream layer this crate builds on (compile-time proof of the S1 edge).
pub const UPSTREAM: &str = sentinel_core::CRATE_ID;

pub mod catalog;
pub mod exec;
pub mod query;

#[cfg(test)]
mod tests {
    #[test]
    fn depends_only_on_core() {
        assert_eq!(super::UPSTREAM, "sentinel-core");
    }
}
