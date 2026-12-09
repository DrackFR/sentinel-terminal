//! State housekeeping (SPEC-0027 §4.3, §4.10): the damaged-state check, pre-migration
//! copies, daily backups and retention, the move-aside restore with its reconcile, and a
//! conservative garbage collector.

mod backup;
mod gc;
mod plan;
mod restore;

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

pub use backup::retained;
pub(crate) use backup::{backup_now, pre_migration_copy};
pub use gc::{collect_garbage, GcReport};
pub(crate) use plan::unfinished_restore;
pub use restore::{reconcile_restore, restore_state_backup, RestoreOutcome, RestoreReport};

use crate::StorageError;

/// Which engine a database file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbKind {
    Sqlite,
    DuckDb,
}

/// The source set of a restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupSet {
    /// `backups/<YYYY-MM-DD>/`.
    Daily(jiff::civil::Date),
    /// `backups/pre-migration-<UTC stamp>[-N]/`; the name must match
    /// `^pre-migration-\d{8}T\d{6}Z(-\d+)?$`.
    PreMigration(String),
}

/// What one `StateStore::backup_now` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupReport {
    /// The installed set folder, `backups/<YYYY-MM-DD>`.
    pub set: PathBuf,
    /// Size of the copied `state.sqlite3`.
    pub bytes: u64,
    /// Daily sets removed by retention.
    pub pruned_sets: Vec<jiff::civil::Date>,
    /// `.old-<day>` folders renamed back by the leftover recovery.
    pub recovered_old_sets: Vec<jiff::civil::Date>,
}

/// SQLite's 16-byte file header.
pub(crate) const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

/// Whether opening `path` could lose data, from the file system alone: it stats the main
/// file and its companions and reads at most 100 bytes. It never opens SQLite or DuckDB,
/// because even a read-only connection to an empty main file discards its `-wal`.
///
/// # Errors
///
/// An I/O error other than "not found" while inspecting the files.
pub fn damaged_reason(path: &Path, kind: DbKind) -> Result<Option<String>, StorageError> {
    let name = path.display();
    let wal = companion(path, kind.wal_suffix());
    let main = match fs::metadata(path) {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if let Some(meta) = &main {
        if !meta.is_file() {
            return Ok(Some(format!("{name} is not a regular file: not opened")));
        }
    }
    let size = main.as_ref().map_or(0, std::fs::Metadata::len);
    if size == 0 {
        let state = if main.is_some() {
            "empty (0 bytes)"
        } else {
            "missing"
        };
        if file_size(&wal)? > 0 {
            return Ok(Some(format!(
                "{name} is {state} but {} holds data: not opened, so it cannot be discarded",
                wal.display()
            )));
        }
        if kind == DbKind::Sqlite {
            let journal = companion(path, "-journal");
            if file_size(&journal)? > 0 {
                return Ok(Some(format!(
                    "{name} is {state} next to a non-empty {}: an interrupted creation, not opened",
                    journal.display()
                )));
            }
        }
        return Ok(None);
    }
    let mut head = [0u8; 100];
    let read = read_prefix(path, &mut head)?;
    let head = &head[..read];
    match kind {
        DbKind::Sqlite if head.get(..16) != Some(SQLITE_MAGIC.as_slice()) => {
            Ok(Some(format!("{name} is not a SQLite database: not opened")))
        }
        DbKind::DuckDb if head.get(8..12) != Some(b"DUCK".as_slice()) => {
            Ok(Some(format!("{name} is not a DuckDB database: not opened")))
        }
        _ => Ok(None),
    }
}

impl DbKind {
    const fn wal_suffix(self) -> &'static str {
        match self {
            Self::Sqlite => "-wal",
            Self::DuckDb => ".wal",
        }
    }
}

/// `<path><suffix>`, for example `state.sqlite3-wal`.
pub(crate) fn companion(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn file_size(path: &Path) -> Result<u64, StorageError> {
    match fs::metadata(path) {
        Ok(meta) => Ok(meta.len()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error.into()),
    }
}

fn read_prefix(path: &Path, buffer: &mut [u8]) -> Result<usize, StorageError> {
    let mut file = File::open(path)?;
    let mut filled = 0;
    while filled < buffer.len() {
        let count = file.read(&mut buffer[filled..])?;
        if count == 0 {
            break;
        }
        filled += count;
    }
    Ok(filled)
}

/// `<sqlite_path.parent>/backups`.
pub(crate) fn backup_root(sqlite_path: &Path) -> PathBuf {
    parent_dir(sqlite_path).join("backups")
}

pub(crate) fn parent_dir(path: &Path) -> PathBuf {
    path.parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// `path` relative to `root` when it is below it, else the full path (paths are not secrets).
pub(crate) fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// Lower-case hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// `sync_all` of a folder after a rename, create or remove inside it (Unix only: `std`
/// offers no folder sync on Windows, SPEC-0027 §4.12 R7).
pub(crate) fn sync_dir(dir: &Path) -> Result<(), StorageError> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// A file URI for SQLite (`SQLITE_OPEN_URI`), with every reserved byte percent-encoded.
pub(crate) fn sqlite_uri(path: &Path, query: &str) -> Result<String, StorageError> {
    use std::fmt::Write as _;
    let text = path
        .to_str()
        .ok_or(StorageError::InvalidInput(
            "storage paths must be valid UTF-8",
        ))?
        .replace('\\', "/");
    let mut uri = String::from("file:");
    if text.starts_with("//") {
        // A UNC path keeps its authority: `file://host/share/x`.
    } else if !text.starts_with('/') {
        // `C:/x` becomes `file:///C:/x`.
        uri.push_str("///");
    }
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                uri.push(char::from(byte));
            }
            _ => {
                let _ = write!(uri, "%{byte:02X}");
            }
        }
    }
    uri.push('?');
    uri.push_str(query);
    Ok(uri)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn companion_names() {
        assert_eq!(
            companion(Path::new("a/state.sqlite3"), "-wal"),
            PathBuf::from("a/state.sqlite3-wal")
        );
    }

    #[test]
    fn uri_escapes_reserved_bytes() {
        let uri = sqlite_uri(Path::new("/tmp/a b?#%/x"), "mode=ro").unwrap();
        assert_eq!(uri, "file:/tmp/a%20b%3F%23%25/x?mode=ro");
        #[cfg(windows)]
        assert_eq!(
            sqlite_uri(Path::new(r"C:\x\y"), "mode=ro").unwrap(),
            "file:///C:/x/y?mode=ro"
        );
    }
}
