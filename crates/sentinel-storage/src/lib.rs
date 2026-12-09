//! # sentinel-storage
//!
//! Analytical (DuckDB + immutable Parquet) and transactional (SQLite + AES-256-GCM
//! BYOK vault) persistence. Contains **zero domain logic** and depends only on
//! `sentinel-core` (Rule S1).

pub mod analytical;
mod blocking;
pub mod config;
mod error;
mod pit_guard;
pub mod state;
pub mod vault;

pub use analytical::{
    export_batch_to_arrow_ipc, AnalyticalStore, OhlcvCoverage, OhlcvProvenance, ParquetWriter,
};
pub use config::{ReadOnlyStoragePaths, StorageConfig};
pub use error::StorageError;
pub use state::StateStore;
pub use vault::{SecretBytes, SecretMetadata, SecretString, Vault};

/// Stable identifier of this layer, surfaced by the desktop boot health stub.
pub const CRATE_ID: &str = "sentinel-storage";

/// Name of the upstream layer this crate builds on (compile-time proof of the S1 edge).
pub const UPSTREAM: &str = sentinel_core::CRATE_ID;

#[cfg(test)]
mod tests {
    #[test]
    fn depends_only_on_core() {
        assert_eq!(super::UPSTREAM, "sentinel-core");
    }
}
