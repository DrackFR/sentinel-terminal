use thiserror::Error;

use crate::profile::StorageProfile;

/// Errors from the local persistence engines.
///
/// No variant ever carries a secret value (Rule S5). Paths are not secrets and may appear.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    DuckDb(#[from] duckdb::Error),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Arrow(#[from] arrow_schema::ArrowError),
    #[error(transparent)]
    Parquet(#[from] parquet::errors::ParquetError),
    #[error(transparent)]
    Core(#[from] sentinel_core::CoreError),
    #[error(transparent)]
    Time(#[from] jiff::Error),
    #[error("storage blocking task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
    #[error("storage connection lock is poisoned")]
    PoisonedConnection,
    #[error("invalid storage input: {0}")]
    InvalidInput(&'static str),
    #[error("invalid stored data: {0}")]
    InvalidData(&'static str),
    #[error("DuckDB reported a different memory ceiling: {0}")]
    MemoryLimit(String),
    #[error("vault key derivation failed")]
    KeyDerivation,
    #[error("operating system randomness unavailable")]
    Randomness,
    #[error("vault encryption failed")]
    VaultEncryption,
    #[error("vault authentication failed")]
    VaultAuthentication,
    /// A dev or test store refused a path inside (or not provably outside) the production
    /// data folder, or the production folder could not be located (SPEC-0027 §4.1, §4.2).
    #[error("{0}")]
    ProfileRefused(String),
    /// The database was created under another profile (SPEC-0027 §4.3).
    #[error("storage profile mismatch: the database belongs to the {stored} profile, this process runs {running}")]
    ProfileMismatch {
        stored: String,
        running: StorageProfile,
    },
    /// Not a Sentinel database; nothing was written (SPEC-0027 §4.3).
    #[error("not a Sentinel database ({0}); not opened")]
    ForeignDatabase(&'static str),
    /// The on-disk state cannot be opened without risking data loss (SPEC-0027 §4.3).
    #[error("damaged storage state: {0}")]
    DamagedState(String),
    /// Another process holds the store lock (SPEC-0027 §4.3, Amendment A2).
    #[error("the state store is busy in another process")]
    StoreBusy,
    /// A restore or reconcile failed; the text says where every file is (SPEC-0027 §4.10).
    #[error("state restore failed: {0}")]
    RestoreFailed(String),
    /// An interrupted restore must be reconciled first; names the aside folder relative to
    /// the data root (SPEC-0027 §4.3 step 4, issue #90 errata).
    #[error("an interrupted state restore must be reconciled first: {0}")]
    RestoreUnfinished(String),
    /// The passphrase or key material does not unlock this vault.
    #[error("the vault key is wrong")]
    VaultWrongKey,
    /// The key record uses a weaker KDF than this vault has used before (SPEC-0027 §4.4).
    #[error("vault KDF downgrade refused (record {record}, floor {floor}); restore a backup or update Sentinel")]
    VaultKdfDowngrade { record: u16, floor: u16 },
    /// The key record uses a KDF this binary does not know; update Sentinel.
    #[error("vault format {kdf_id} is not supported by this version; update Sentinel")]
    VaultFormatUnsupported { kdf_id: u16 },
    /// The unlock method (passphrase or key material) does not match the key record.
    #[error("the vault unlock method does not match its key record")]
    VaultModeMismatch,
    /// The nonce source repeated a nonce already used under this key; nothing was sealed.
    #[error("vault nonce reuse refused")]
    VaultNonceReuse,
    /// The per-key seal budget is used up; a rekey is required.
    #[error("vault key seal budget exhausted; rekey required")]
    VaultKeyExhausted,
    /// Another handle rekeyed the vault; unlock again.
    #[error("vault handle is stale after a rekey; unlock again")]
    VaultStale,
}
