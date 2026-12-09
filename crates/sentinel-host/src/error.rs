//! Typed host errors and process exit codes (SPEC-0026 §4.2, §0.5.2).

use sentinel_storage::StorageError;

/// Exit code of a clean shutdown.
pub const EXIT_OK: i32 = 0;
/// Exit code of a runtime failure after boot.
pub const EXIT_FAILURE: i32 = 1;
/// Exit code of a configuration or profile refusal (retrying cannot fix it).
pub const EXIT_CONFIG: i32 = 2;
/// Exit code `host_already_running`: another host holds `<data_root>/host/host.lock`
/// ("retry later", §0.5.2).
pub const EXIT_ALREADY_RUNNING: i32 = 3;

/// Host error. `Display` never carries a secret, a URL query or vendor text (Rule S5).
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// A CLI or configuration error (exit `2`).
    #[error("configuration error: {0}")]
    Config(String),
    /// A mode this build does not serve (exit `2`).
    #[error("unsupported mode: {0}")]
    UnsupportedMode(&'static str),
    /// The storage profile refused the data root (exit `2`).
    #[error("{0}")]
    ProfileRefused(String),
    /// Another host holds the data root (exit `3`).
    #[error("another sentinel-host already serves this data root")]
    AlreadyRunning,
    /// Storage failure.
    #[error("storage: {0}")]
    Storage(#[from] StorageError),
    /// Local I/O failure (host state files, endpoint).
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// The vault is locked.
    #[error("the vault is locked")]
    VaultLocked,
    /// Anything else, with a static redacted description.
    #[error("{0}")]
    Internal(&'static str),
}

impl HostError {
    /// The process exit code for this error.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Config(_) | Self::UnsupportedMode(_) | Self::ProfileRefused(_) => EXIT_CONFIG,
            Self::Storage(StorageError::ProfileRefused(_)) => EXIT_CONFIG,
            Self::AlreadyRunning => EXIT_ALREADY_RUNNING,
            Self::Storage(_) | Self::Io(_) | Self::VaultLocked | Self::Internal(_) => EXIT_FAILURE,
        }
    }
}
