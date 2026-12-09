//! Pre-migration copies, daily backups and retention (SPEC-0027 §4.10).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use jiff::Timestamp;
use sha2::{Digest, Sha256};

use super::{backup_root, hex, sqlite_uri, sync_dir, BackupReport, SQLITE_MAGIC};
use crate::{StateStore, StorageError};

/// The copied database's file name inside every backup set.
pub(crate) const SET_FILE: &str = "state.sqlite3";
const DAILY_KEPT: usize = 14;
const WEEKLY_KEPT: usize = 8;

/// `VACUUM INTO` a `backups/pre-migration-<UTC stamp>[-N]/state.sqlite3` copy of the open
/// database, `fsync` it and write its `pre-migration.manifest`. Runs outside any
/// transaction, before `migrate()`. These copies are never pruned automatically.
pub(crate) fn pre_migration_copy(
    db: &rusqlite::Connection,
    sqlite_path: &Path,
    from: u32,
    to: u32,
) -> Result<PathBuf, StorageError> {
    let root = backup_root(sqlite_path);
    fs::create_dir_all(&root)?;
    let stamp = Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
    let mut dir = root.join(format!("pre-migration-{stamp}"));
    let mut suffix = 0u32;
    loop {
        match fs::create_dir(&dir) {
            Ok(()) => break,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                suffix += 1;
                dir = root.join(format!("pre-migration-{stamp}-{suffix}"));
            }
            Err(error) => return Err(error.into()),
        }
    }
    sync_dir(&root)?;
    let copy = dir.join(SET_FILE);
    vacuum_into(db, &copy)?;
    fsync_file(&copy)?;
    let manifest = format!(
        "from_user_version={from}\nto_user_version={to}\nsha256={}\ncreated_at={}\n",
        hex(&sha256_file(&copy)?),
        Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ"),
    );
    let mut file = File::create(dir.join("pre-migration.manifest"))?;
    file.write_all(manifest.as_bytes())?;
    file.sync_all()?;
    sync_dir(&dir)?;
    Ok(dir)
}

/// `VACUUM INTO` with the path bound as a parameter, or as a quoted literal if binding is
/// refused.
pub(crate) fn vacuum_into(db: &rusqlite::Connection, target: &Path) -> Result<(), StorageError> {
    let text = target.to_str().ok_or(StorageError::InvalidInput(
        "storage paths must be valid UTF-8",
    ))?;
    match db.execute("VACUUM INTO ?1", [text]) {
        Ok(_) => Ok(()),
        Err(_) if !target.exists() => {
            db.execute_batch(&format!("VACUUM INTO '{}'", text.replace('\'', "''")))?;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

/// `sync_all` through a writable handle (`FlushFileBuffers` needs write access on Windows).
pub(crate) fn fsync_file(path: &Path) -> Result<(), StorageError> {
    OpenOptions::new().write(true).open(path)?.sync_all()?;
    Ok(())
}

pub(crate) fn sha256_file(path: &Path) -> Result<[u8; 32], StorageError> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().into())
}

/// What a validated copy holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DbFacts {
    pub(crate) application_id: i32,
    pub(crate) user_version: u32,
    pub(crate) row_counts: BTreeMap<String, i64>,
}

impl DbFacts {
    pub(crate) fn tables(&self) -> BTreeSet<&str> {
        self.row_counts.keys().map(String::as_str).collect()
    }
}

/// Opens `path` as an immutable read-only URI and checks its header and `quick_check`.
/// `None` with the reason when the file is not a healthy SQLite database.
pub(crate) fn inspect_copy(path: &Path) -> Result<Result<DbFacts, String>, StorageError> {
    let mut head = [0u8; 16];
    let header_ok = File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && &head == SQLITE_MAGIC;
    if !header_ok {
        return Ok(Err("not a SQLite database".to_owned()));
    }
    let uri = sqlite_uri(path, "mode=ro&immutable=1")?;
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
        | rusqlite::OpenFlags::SQLITE_OPEN_URI
        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let facts = (|| -> Result<Result<DbFacts, String>, rusqlite::Error> {
        let db = rusqlite::Connection::open_with_flags(&uri, flags)?;
        let check: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if check != "ok" {
            return Ok(Err(format!("quick_check: {check}")));
        }
        Ok(Ok(read_facts(&db)?))
    })();
    // A copy too damaged to even open is reported, not raised.
    Ok(facts.unwrap_or_else(|error| Err(format!("unreadable: {error}"))))
}

/// `application_id`, `user_version` and the row count of every user table.
pub(crate) fn read_facts(db: &rusqlite::Connection) -> Result<DbFacts, rusqlite::Error> {
    let application_id = db.query_row("PRAGMA application_id", [], |row| row.get(0))?;
    let user_version = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let tables: Vec<String> = db
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut row_counts = BTreeMap::new();
    for table in tables {
        let quoted = table.replace('"', "\"\"");
        let count: i64 =
            db.query_row(&format!("SELECT count(*) FROM \"{quoted}\""), [], |row| {
                row.get(0)
            })?;
        row_counts.insert(table, count);
    }
    Ok(DbFacts {
        application_id,
        user_version,
        row_counts,
    })
}

/// The daily backup of SPEC-0027 §4.10 for `store`, as the set `backups/<day>`.
pub(crate) async fn backup_now(
    store: &StateStore,
    day: Date,
) -> Result<BackupReport, StorageError> {
    let root = backup_root(&store.sqlite_path);
    let work = root.join(format!(
        ".tmp-{day}-{}-{}",
        std::process::id(),
        Timestamp::now().subsec_nanosecond()
    ));
    let copy = work.join(SET_FILE);
    let prepare = {
        let (root, work) = (root.clone(), work.clone());
        move || -> Result<Vec<Date>, StorageError> {
            fs::create_dir_all(&root)?;
            let recovered = recover_leftovers(&root)?;
            fs::create_dir(&work)?;
            sync_dir(&root)?;
            Ok(recovered)
        }
    };
    let recovered = tokio::task::spawn_blocking(prepare).await??;
    let target = copy.clone();
    let live = store
        .connection
        .run(move |db| {
            vacuum_into(db, &target)?;
            let application_id: i32 =
                db.query_row("PRAGMA application_id", [], |row| row.get(0))?;
            let user_version: u32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            let tables: BTreeSet<String> = db
                .prepare(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                )?
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok((application_id, user_version, tables))
        })
        .await;
    let install = move || -> Result<BackupReport, StorageError> {
        let result = (|| {
            let (application_id, user_version, tables) = live?;
            fsync_file(&copy)?;
            let facts = inspect_copy(&copy)?
                .map_err(|reason| StorageError::InvalidData(validation_text(&reason)))?;
            let same_tables = facts.tables() == tables.iter().map(String::as_str).collect();
            if facts.application_id != application_id
                || facts.user_version != user_version
                || !same_tables
            {
                return Err(StorageError::InvalidData(
                    "backup copy does not match the live database",
                ));
            }
            let bytes = fs::metadata(&copy)?.len();
            let set = install_set(&root, &work, day, &|| Ok(()))?;
            let pruned_sets = prune(&root, false)?.0;
            Ok(BackupReport {
                set,
                bytes,
                pruned_sets,
                recovered_old_sets: recovered,
            })
        })();
        if result.is_err() && work.exists() {
            let _ = fs::remove_dir_all(&work);
        }
        result
    };
    tokio::task::spawn_blocking(install).await?
}

/// Step 4: installs `work` as `backups/<day>`. An existing set is renamed to
/// `.old-<day>` first and removed after the swap. If anything fails after that rename and
/// before the new set is in place, the old set is renamed back, so the day is never left
/// without a set (review HK-2). `before_swap` is a unit-test failure hook.
fn install_set(
    root: &Path,
    work: &Path,
    day: Date,
    before_swap: &dyn Fn() -> Result<(), StorageError>,
) -> Result<PathBuf, StorageError> {
    let set = root.join(day.to_string());
    let old = root.join(format!(".old-{day}"));
    let set_aside = if set.exists() {
        fs::rename(&set, &old)?;
        sync_dir(root)?;
        true
    } else {
        false
    };
    let swapped = before_swap()
        .and_then(|()| Ok(fs::rename(work, &set)?))
        .and_then(|()| sync_dir(root));
    if let Err(error) = swapped {
        if set_aside && !set.exists() && old.exists() {
            // Best effort: keep the original error either way.
            let _ = fs::rename(&old, &set);
            let _ = sync_dir(root);
        }
        return Err(error);
    }
    if old.exists() {
        fs::remove_dir_all(&old)?;
        sync_dir(root)?;
    }
    Ok(set)
}

/// `InvalidData` carries `&'static str`; keep the reason class only.
fn validation_text(reason: &str) -> &'static str {
    if reason.starts_with("quick_check") {
        "backup copy failed quick_check"
    } else {
        "backup copy is not a readable SQLite database"
    }
}

/// Step 1 of the daily backup: remove `.tmp-*` work folders, and for each `.old-<name>`
/// remove it when `<name>` exists, else rename it back. Returns the days renamed back.
pub(crate) fn recover_leftovers(root: &Path) -> Result<Vec<Date>, StorageError> {
    let mut recovered = Vec::new();
    for (name, path) in folders(root)? {
        if name.starts_with(".tmp-") {
            fs::remove_dir_all(&path)?;
            sync_dir(root)?;
        } else if let Some(original) = name.strip_prefix(".old-") {
            let target = root.join(original);
            if target.exists() {
                fs::remove_dir_all(&path)?;
            } else {
                fs::rename(&path, &target)?;
                if let Some(day) = daily_name(original) {
                    recovered.push(day);
                }
            }
            sync_dir(root)?;
        }
    }
    recovered.sort();
    Ok(recovered)
}

/// The `(name, path)` of every folder directly under `root` (none if it is missing).
pub(crate) fn folders(root: &Path) -> Result<Vec<(String, PathBuf)>, StorageError> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            out.push((name.to_owned(), entry.path()));
        }
    }
    out.sort();
    Ok(out)
}

/// A folder named exactly `^\d{4}-\d{2}-\d{2}$` that is a valid date.
pub(crate) fn daily_name(name: &str) -> Option<Date> {
    let bytes = name.as_bytes();
    let shape = bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    if !shape {
        return None;
    }
    name.parse().ok()
}

/// The days pruned, and each removed folder with its size in bytes.
pub(crate) type Pruned = (Vec<Date>, Vec<(PathBuf, u64)>);

/// Retention pruning of daily sets: every `^\d{4}-\d{2}-\d{2}$` folder not kept by
/// [`retained`]. Returns the pruned days and the removed folders with their sizes.
pub(crate) fn prune(root: &Path, dry_run: bool) -> Result<Pruned, StorageError> {
    let sets: Vec<(Date, PathBuf)> = folders(root)?
        .into_iter()
        .filter_map(|(name, path)| daily_name(&name).map(|day| (day, path)))
        .collect();
    let days: Vec<Date> = sets.iter().map(|(day, _)| *day).collect();
    let keep = retained(&days);
    let (mut pruned, mut removed) = (Vec::new(), Vec::new());
    for (day, path) in sets {
        if keep.contains_key(&day) {
            continue;
        }
        let bytes = tree_size(&path)?;
        if !dry_run {
            fs::remove_dir_all(&path)?;
            sync_dir(root)?;
        }
        pruned.push(day);
        removed.push((path, bytes));
    }
    Ok((pruned, removed))
}

/// Total size of the regular files under `path`; links are never followed.
pub(crate) fn tree_size(path: &Path) -> Result<u64, StorageError> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_file() {
        return Ok(meta.len());
    }
    if !meta.is_dir() {
        return Ok(0);
    }
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        total += tree_size(&entry?.path())?;
    }
    Ok(total)
}

/// Keeps the 14 newest sets (`"daily"`) and the newest set of each of the 8 newest ISO
/// weeks that have a set (`"weekly"`). A set may carry both tags.
#[must_use]
pub fn retained(days: &[Date]) -> BTreeMap<Date, Vec<&'static str>> {
    let mut sorted: Vec<Date> = days.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut kept: BTreeMap<Date, Vec<&'static str>> = BTreeMap::new();
    for day in sorted.iter().rev().take(DAILY_KEPT) {
        kept.entry(*day).or_default().push("daily");
    }
    let mut weeks: BTreeMap<(i16, i8), Date> = BTreeMap::new();
    for day in &sorted {
        let week = day.iso_week_date();
        let newest = weeks.entry((week.year(), week.week())).or_insert(*day);
        if *day > *newest {
            *newest = *day;
        }
    }
    for day in weeks.values().rev().take(WEEKLY_KEPT) {
        kept.entry(*day).or_default().push("weekly");
    }
    kept
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use jiff::civil::date;

    use super::*;

    /// Review HK-2: a failure after the old set was set aside puts it back.
    #[test]
    fn failed_install_restores_the_previous_set() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let day = date(2026, 12, 7);
        let set = root.join("2026-12-07");
        fs::create_dir_all(&set).unwrap();
        fs::write(set.join(SET_FILE), b"previous").unwrap();
        let work = root.join(".tmp-2026-12-07-1-1");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join(SET_FILE), b"new").unwrap();
        let fail = || Err(StorageError::InvalidData("injected install failure"));
        assert!(install_set(root, &work, day, &fail).is_err());
        assert_eq!(fs::read(set.join(SET_FILE)).unwrap(), b"previous");
        assert!(!root.join(".old-2026-12-07").exists());
        // Without a failure the new set replaces the old one and no `.old-` is left.
        assert_eq!(install_set(root, &work, day, &|| Ok(())).unwrap(), set);
        assert_eq!(fs::read(set.join(SET_FILE)).unwrap(), b"new");
        assert!(!root.join(".old-2026-12-07").exists());
    }

    #[test]
    fn daily_names() {
        assert_eq!(daily_name("2026-12-07"), Some(date(2026, 12, 7)));
        for bad in [
            "2026-12-7",
            "2026-13-01",
            "x026-12-07",
            "2026-12-07x",
            "pre-migration-x",
        ] {
            assert_eq!(daily_name(bad), None, "{bad}");
        }
    }
}
