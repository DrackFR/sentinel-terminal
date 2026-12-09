//! The `StateStore::open` sequence of SPEC-0027 §4.3 (Amendment A2: shared lock for normal
//! opens, exclusive lock for a migration or an adoption).

use std::fs::{File, OpenOptions, TryLockError};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{OpenFlags, OptionalExtension, TransactionBehavior};

use crate::config::ensure_parent;
use crate::housekeeping::{
    companion, damaged_reason, pre_migration_copy, relative, unfinished_restore, DbKind,
};
use crate::profile::StorageProfile;
use crate::{StorageConfig, StorageError};

/// `0x534E544C`, ASCII `SNTL`.
pub(crate) const APPLICATION_ID: i32 = 0x534E_544C;
/// How long an open waits for the state lock before `StoreBusy`.
pub(crate) const STATE_LOCK_WAIT: Duration = Duration::from_secs(5);
const LOCK_RETRY: Duration = Duration::from_millis(25);

/// A read-write connection and the advisory lock it was opened under. Fields drop in
/// order: the connection closes before the lock is released.
pub(crate) struct StateDb {
    db: rusqlite::Connection,
    _lock: File,
}

impl Deref for StateDb {
    type Target = rusqlite::Connection;

    fn deref(&self) -> &rusqlite::Connection {
        &self.db
    }
}

impl DerefMut for StateDb {
    fn deref_mut(&mut self) -> &mut rusqlite::Connection {
        &mut self.db
    }
}

/// `<sqlite_path>.lock`, for example `state.sqlite3.lock`.
pub(crate) fn lock_path(sqlite_path: &Path) -> PathBuf {
    companion(sqlite_path, ".lock")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockMode {
    Shared,
    Exclusive,
}

/// One non-blocking attempt; `None` when another holder blocks it.
pub(crate) fn try_lock(path: &Path, mode: LockMode) -> Result<Option<File>, StorageError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    let attempt = match mode {
        LockMode::Shared => file.try_lock_shared(),
        LockMode::Exclusive => file.try_lock(),
    };
    match attempt {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

fn lock_waiting(path: &Path, mode: LockMode) -> Result<File, StorageError> {
    let start = Instant::now();
    loop {
        if let Some(file) = try_lock(path, mode)? {
            return Ok(file);
        }
        if start.elapsed() >= STATE_LOCK_WAIT {
            return Err(StorageError::StoreBusy);
        }
        std::thread::sleep(LOCK_RETRY);
    }
}

/// The blocking body of `StateStore::open`.
pub(crate) fn open_state(
    config: &StorageConfig,
    migrations: &[(u32, &str)],
) -> Result<StateDb, StorageError> {
    // 1. Nothing touches the disk before the isolation check.
    config.verify_isolation()?;
    // 2.
    ensure_parent(&config.sqlite_path)?;
    let lock = lock_path(&config.sqlite_path);
    // 3–5 under a shared lock.
    let shared = lock_waiting(&lock, LockMode::Shared)?;
    if let Some(db) = open_shared(config, migrations)? {
        return Ok(StateDb { db, _lock: shared });
    }
    drop(shared);
    // A migration or an adoption is needed: exclusive lock. While another process holds
    // the store, re-probe under a shared lock so a migration it has applied meanwhile lets
    // this open succeed instead of waiting out the timeout.
    let start = Instant::now();
    loop {
        if let Some(exclusive) = try_lock(&lock, LockMode::Exclusive)? {
            migrate_exclusive(config, migrations)?;
            drop(exclusive);
            // Restart once from step 3 with a shared lock and a fresh probe.
            let shared = lock_waiting(&lock, LockMode::Shared)?;
            return match open_shared(config, migrations)? {
                Some(db) => Ok(StateDb { db, _lock: shared }),
                None => Err(StorageError::StoreBusy),
            };
        }
        if let Some(shared) = try_lock(&lock, LockMode::Shared)? {
            if let Some(db) = open_shared(config, migrations)? {
                return Ok(StateDb { db, _lock: shared });
            }
        }
        if start.elapsed() >= STATE_LOCK_WAIT {
            return Err(StorageError::StoreBusy);
        }
        std::thread::sleep(LOCK_RETRY);
    }
}

/// Steps 4–5 and the read-write open, under a held shared lock. `None` when the store
/// needs a migration or an adoption.
fn open_shared(
    config: &StorageConfig,
    migrations: &[(u32, &str)],
) -> Result<Option<rusqlite::Connection>, StorageError> {
    let latest = latest(migrations);
    check_files(config)?;
    let probe = probe(&config.sqlite_path, config.profile(), latest)?;
    if probe.needs_migration {
        return Ok(None);
    }
    let db = open_read_write(&config.sqlite_path)?;
    let version: u32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    Ok((version == latest).then_some(db))
}

/// Steps 4–7 under the exclusive lock.
fn migrate_exclusive(
    config: &StorageConfig,
    migrations: &[(u32, &str)],
) -> Result<(), StorageError> {
    let latest = latest(migrations);
    check_files(config)?;
    let probe = probe(&config.sqlite_path, config.profile(), latest)?;
    if !probe.needs_migration {
        return Ok(());
    }
    let mut db = open_read_write(&config.sqlite_path)?;
    // 6. A copy of the old schema before any migration touches it.
    if let Some(from) = probe.copy_from {
        pre_migration_copy(&db, &config.sqlite_path, from, latest)?;
    }
    // 7.
    migrate(&mut db, migrations, config.profile())?;
    Ok(())
}

fn latest(migrations: &[(u32, &str)]) -> u32 {
    migrations.last().map_or(0, |&(version, _)| version)
}

/// Step 4: an unfinished restore, then the damaged-state check.
fn check_files(config: &StorageConfig) -> Result<(), StorageError> {
    if let Some(aside) = unfinished_restore(&config.sqlite_path)?.first() {
        return Err(StorageError::RestoreUnfinished(relative(
            aside,
            &config.data_root,
        )));
    }
    if let Some(reason) = damaged_reason(&config.sqlite_path, DbKind::Sqlite)? {
        return Err(StorageError::DamagedState(reason));
    }
    Ok(())
}

struct Probe {
    needs_migration: bool,
    /// `Some(user_version)` when a pre-migration copy is due (`1 ≤ v < latest`).
    copy_from: Option<u32>,
}

/// Step 5: decide through a read-only connection. Every refusal happens here, before any
/// read-write open, so nothing is written.
fn probe(path: &Path, running: StorageProfile, latest: u32) -> Result<Probe, StorageError> {
    let empty = std::fs::metadata(path).map_or(true, |meta| meta.len() == 0);
    if empty {
        return Ok(Probe {
            needs_migration: true,
            copy_from: None,
        });
    }
    let db = rusqlite::Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(STATE_LOCK_WAIT)?;
    let application_id: i32 = db.query_row("PRAGMA application_id", [], |row| row.get(0))?;
    let user_version: u32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let tables: Vec<String> = db
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let has = |name: &str| tables.iter().any(|table| table == name);
    if application_id != 0 && application_id != APPLICATION_ID {
        return Err(StorageError::ForeignDatabase("application_id"));
    }
    if application_id == 0 {
        let spec_0003 = user_version >= 1 && has("watchlists") && has("byok_vault");
        if !tables.is_empty() && !spec_0003 {
            return Err(StorageError::ForeignDatabase("unknown schema"));
        }
    }
    let stored: Option<String> = if has("storage_meta") {
        db.query_row(
            "SELECT value FROM storage_meta WHERE key = 'profile'",
            [],
            |row| row.get(0),
        )
        .optional()?
    } else {
        None
    };
    if let Some(stored) = &stored {
        if stored != running.as_str() {
            return Err(StorageError::ProfileMismatch {
                stored: stored.clone(),
                running,
            });
        }
    }
    if user_version > latest {
        return Err(StorageError::InvalidData(
            "SQLite schema is newer than this application",
        ));
    }
    let adopt = application_id == 0 || (stored.is_none() && has("storage_meta"));
    Ok(Probe {
        needs_migration: user_version < latest || adopt,
        copy_from: (1..latest).contains(&user_version).then_some(user_version),
    })
}

fn open_read_write(path: &Path) -> Result<rusqlite::Connection, StorageError> {
    let db = rusqlite::Connection::open(path)?;
    db.busy_timeout(STATE_LOCK_WAIT)?;
    let mode: String = db.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StorageError::InvalidData("SQLite could not enable WAL"));
    }
    // WAL NORMAL syncs at checkpoints and preserves atomic transactions.
    // Recent commits may be lost after a system crash or power loss.
    db.pragma_update(None, "synchronous", "NORMAL")?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

/// Runs the pending migrations, sets the application id and adopts the profile marker,
/// in one `BEGIN IMMEDIATE` transaction under the exclusive lock.
fn migrate(
    db: &mut rusqlite::Connection,
    migrations: &[(u32, &str)],
    profile: StorageProfile,
) -> Result<(), StorageError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current > latest(migrations) {
        return Err(StorageError::InvalidData(
            "SQLite schema is newer than this application",
        ));
    }
    for &(version, sql) in migrations {
        if version > current {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", version)?;
        }
    }
    tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    let has_meta: bool = tx.query_row(
        "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'storage_meta'",
        [],
        |row| row.get(0),
    )?;
    if has_meta {
        tx.execute(
            "INSERT OR IGNORE INTO storage_meta (key, value) VALUES ('profile', ?1), ('created_by', ?2)",
            [
                profile.as_str(),
                concat!("sentinel-storage ", env!("CARGO_PKG_VERSION")),
            ],
        )?;
    }
    Ok(tx.commit()?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::super::{StateStore, MIGRATIONS};
    use super::*;

    /// A second open that needs a migration waits out `STATE_LOCK_WAIT` while the first
    /// handle (on an older migration list) holds the shared lock, then fails with
    /// `StoreBusy`; nothing is migrated or copied.
    #[tokio::test(flavor = "multi_thread")]
    async fn open_needing_a_migration_is_busy_while_the_store_is_shared() {
        let dir = tempfile::tempdir().unwrap();
        let config = StorageConfig::for_test(dir.path());
        let first = StateStore::open_with(&config, &MIGRATIONS[..1])
            .await
            .unwrap();
        let start = Instant::now();
        let result = StateStore::open(&config).await;
        let elapsed = start.elapsed();
        assert!(matches!(result, Err(StorageError::StoreBusy)));
        assert!(
            (Duration::from_secs(5)..=Duration::from_secs(6)).contains(&elapsed),
            "{elapsed:?}"
        );
        let db = rusqlite::Connection::open_with_flags(
            &config.sqlite_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let version: u32 = db
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 1, "nothing migrated");
        assert!(!dir.path().join("backups").exists(), "nothing copied");
        drop(first);
    }
}
