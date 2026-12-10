//! # sentinel-storage
//!
//! Analytical (DuckDB + immutable Parquet) and transactional (SQLite + AES-256-GCM
//! BYOK vault) persistence. Contains **zero domain logic** and depends only on
//! `sentinel-core` (Rule S1).

pub mod analytical;
mod blocking;
pub mod config;
mod error;
mod housekeeping;
pub mod path_guard;
mod pit_guard;
mod profile;
pub mod state;
pub mod vault;

pub use analytical::{
    econ_calendar_content_sha256, export_batch_to_arrow_ipc, AnalyticalReader, AnalyticalStore,
    CatalogEntry, CatalogKind, ContentVersion, EconCalendarHead, MacroHead, OhlcvCoverage,
    OhlcvProvenance, ParquetWriter, ReadProvenance, ReaderConfig, StoredIssuerLink,
};
pub use config::{dev_slot_for_checkout, ReadOnlyStoragePaths, StorageConfig};
pub use error::StorageError;
pub use housekeeping::{
    collect_garbage, damaged_reason, reconcile_restore, restore_state_backup, retained,
    BackupReport, BackupSet, DbKind, GcReport, RestoreOutcome, RestoreReport,
};
pub use path_guard::{locate, Location};
pub use profile::{KeyringEntry, StorageProfile, DEV_DIR_NAME, PROD_DIR_NAME};
pub use state::StateStore;
pub use vault::{SecretBytes, SecretMetadata, SecretString, Vault, VaultAudit, VaultOpenReport};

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
