use thiserror::Error;

/// Errors from the local persistence engines.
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
}
