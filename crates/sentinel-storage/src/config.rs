use std::path::{Path, PathBuf};

/// Paths and resource limits for the local stores.
#[derive(Debug, Clone)]
pub struct StorageConfig {
    pub data_root: PathBuf,
    pub duckdb_path: PathBuf,
    pub parquet_root: PathBuf,
    pub sqlite_path: PathBuf,
    pub duckdb_memory_limit_mb: u32,
    pub duckdb_threads: Option<u16>,
}

impl StorageConfig {
    /// Uses the standard on-disk layout and a 256 MB DuckDB limit.
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        let data_root = data_root.into();
        Self {
            duckdb_path: data_root.join("analytical.duckdb"),
            parquet_root: data_root.join("parquet"),
            sqlite_path: data_root.join("state.sqlite3"),
            data_root,
            duckdb_memory_limit_mb: 256,
            duckdb_threads: None,
        }
    }
}

/// Paths for analytical consumers. Open the database in read-only mode and
/// access Parquet files only through read handles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlyStoragePaths {
    pub duckdb_path: PathBuf,
    pub parquet_root: PathBuf,
}

pub(crate) fn ensure_parent(path: &Path) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}
