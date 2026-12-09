//! The host's single analytical writer site (SPEC-0003 A3 rule W1, SPEC-0026 §4.4.3).
//!
//! `tools/check_w1_writer.py` rule 4 expects exactly one production writer constructor in
//! `crates/sentinel-host/src`, here, with its one lint `allow`.
//!
//! **Forbid pass (issue #90).** A `-F` pass cannot run over this file as is: forbid turns
//! the one `allow` below into E0453. The host's arrangement is a crate feature,
//! `w1-forbid-pass`, which compiles the site out and makes [`open_writer`] fail closed:
//!
//! ```text
//! cargo clippy -p sentinel-host --lib --bins --locked --features w1-forbid-pass -- -D warnings -F clippy::disallowed_methods
//! ```
//!
//! That pass proves no other writer call exists in the host's production targets; the
//! normal `-D warnings` pass (with this one site) and rule 4 prove the site itself.

use sentinel_storage::{ParquetWriter, StorageConfig, StorageError};

/// Opens the host's single `ParquetWriter` (SA-9) for `config`. Called once, at boot,
/// after `StorageConfig::verify_isolation` (the constructor checks isolation again).
#[cfg(not(feature = "w1-forbid-pass"))]
pub(crate) async fn open_writer(config: &StorageConfig) -> Result<ParquetWriter, StorageError> {
    // SPEC-0003 A3 W1: the host's single production writer.
    #[allow(clippy::disallowed_methods)]
    let writer = ParquetWriter::from_config(config).await?;
    Ok(writer)
}

/// Forbid-pass build: no writer exists, so the host refuses to start.
#[cfg(feature = "w1-forbid-pass")]
pub(crate) async fn open_writer(_config: &StorageConfig) -> Result<ParquetWriter, StorageError> {
    Err(StorageError::InvalidInput(
        "built with the w1-forbid-pass feature: no analytical writer",
    ))
}
