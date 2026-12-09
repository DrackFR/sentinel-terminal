//! Shared fixtures of the SPEC-0027 suites. Each suite uses a subset.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sentinel_storage::{StorageConfig, StorageProfile, PROD_DIR_NAME};
use sha2::{Digest, Sha256};

/// A fake real-data root `<tmp>/Local/dev.sentinel.terminal` (exists, empty) and its
/// sibling `<tmp>/Local/dev.sentinel.devprofile`.
pub struct Fake {
    pub tmp: tempfile::TempDir,
    /// The fake production root R.
    pub real: PathBuf,
    /// The sibling D.
    pub sibling: PathBuf,
}

impl Fake {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("Local");
        let real = local.join(PROD_DIR_NAME);
        let sibling = local.join("dev.sentinel.devprofile");
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        Self { tmp, real, sibling }
    }

    pub fn local(&self) -> PathBuf {
        self.tmp.path().join("Local")
    }

    /// `profile` at `data_root`, with the fake root protected.
    pub fn config(&self, profile: StorageProfile, data_root: impl Into<PathBuf>) -> StorageConfig {
        StorageConfig::for_profile(profile, data_root).with_extra_protected_root(&self.real)
    }

    pub fn test_config(&self, data_root: impl Into<PathBuf>) -> StorageConfig {
        StorageConfig::for_test(data_root).with_extra_protected_root(&self.real)
    }

    pub fn real_entries(&self) -> usize {
        entries(&self.real)
    }
}

pub fn entries(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, Iterator::count)
}

/// Every file under `dir` with its size and SHA-256 (folders listed with no hash).
pub fn listing(dir: &Path) -> BTreeMap<PathBuf, (u64, String)> {
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (u64, String)>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read {
        let entry = entry.unwrap();
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).unwrap();
        let rel = path.strip_prefix(root).unwrap().to_path_buf();
        if meta.is_dir() {
            out.insert(rel, (0, "dir".to_owned()));
            walk(root, &path, out);
        } else {
            let bytes = fs::read(&path).unwrap_or_default();
            out.insert(rel, (meta.len(), hex(&Sha256::digest(&bytes))));
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// SHA-256 over every row of every `byok_vault*` table (and the vault rows of
/// `storage_meta`), read through a read-only connection.
pub fn vault_hash(sqlite_path: &Path) -> String {
    let db = rusqlite::Connection::open_with_flags(
        sqlite_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'byok_vault%' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    tables.push("storage_meta".to_owned());
    let mut hash = Sha256::new();
    for table in tables {
        let exists: bool = db
            .query_row(
                "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = ?",
                [&table],
                |row| row.get(0),
            )
            .unwrap();
        if !exists {
            continue;
        }
        hash.update(table.as_bytes());
        let mut stmt = db
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
            .unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for index in 0..columns {
                let value: rusqlite::types::Value = row.get(index).unwrap();
                hash.update(format!("{value:?}|").as_bytes());
            }
            hash.update(b"\n");
        }
    }
    hex(&hash.finalize())
}

/// Opens a read-only connection.
pub fn read_only(path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

/// Test-side HMAC-SHA256 (RFC 2104), written independently of the crate.
pub fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(data);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

/// Test-side HKDF-Expand for one 32-byte block (RFC 5869, L = 32).
pub fn hkdf_expand32(prk: &[u8], info: &[u8]) -> [u8; 32] {
    let mut data = info.to_vec();
    data.push(1);
    hmac(prk, &data)
}

/// The version of the last migration file (`L`), read from `migrations/` so the tests
/// follow a rebase that renumbers this Spec's migration.
pub fn latest_migration() -> u32 {
    fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.get(..4).and_then(|digits| digits.parse().ok())
        })
        .max()
        .unwrap()
}

/// A SPEC-0003-era database: `0001_init.sql`, `user_version = 1`, `application_id = 0`.
pub fn spec_0003_db(path: &Path) -> rusqlite::Connection {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(include_str!("../../migrations/0001_init.sql"))
        .unwrap();
    db.pragma_update(None, "user_version", 1).unwrap();
    db
}

/// `(application_id, user_version, row count per table, storage_meta rows)` via a
/// read-only connection.
pub type Snapshot = (i32, u32, BTreeMap<String, i64>, Vec<(String, String)>);

pub fn snapshot(path: &Path) -> Snapshot {
    let db = read_only(path);
    let app: i32 = db
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .unwrap();
    let version: u32 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut counts = BTreeMap::new();
    for table in &tables {
        let n: i64 = db
            .query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| {
                r.get(0)
            })
            .unwrap();
        counts.insert(table.clone(), n);
    }
    let meta = if tables.iter().any(|t| t == "storage_meta") {
        db.prepare("SELECT key, value FROM storage_meta ORDER BY key")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    } else {
        Vec::new()
    };
    (app, version, counts, meta)
}

/// Waits until no connection of this process holds the DuckDB file (closes are async).
pub fn wait_duckdb_closed(path: &Path) {
    for _ in 0..200 {
        if duckdb::Connection::open(path).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("DuckDB file still open: {}", path.display());
}
