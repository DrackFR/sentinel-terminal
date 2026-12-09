//! SPEC-0027 §4.3 / §4.10 / §7 "Housekeeping". The crash-and-reconcile cases that need
//! the internal `RestoreHooks` are unit tests in `src/housekeeping/restore.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::{listing, read_only};
use jiff::civil::{date, Date};
use jiff::Timestamp;
use sentinel_storage::{
    collect_garbage, damaged_reason, reconcile_restore, restore_state_backup, retained,
    AnalyticalStore, BackupSet, DbKind, RestoreOutcome, StateStore, StorageConfig, StorageError,
};

const ID: &str = "0123456789abcdef";

fn day() -> Date {
    date(2026, 12, 7)
}

fn companion(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Waits until no handle of this process holds the store (closes are asynchronous):
/// a restore needs the exclusive lock, so it is retried while it says `StoreBusy`.
async fn restore_when_closed(
    config: &StorageConfig,
    set: BackupSet,
    id: &str,
) -> Result<sentinel_storage::RestoreReport, StorageError> {
    for _ in 0..400 {
        match restore_state_backup(config, set.clone(), id).await {
            Err(StorageError::StoreBusy) => std::thread::sleep(Duration::from_millis(10)),
            other => return other,
        }
    }
    panic!("store still busy");
}

/// Waits until no handle of this process holds the state lock: a dropped store closes
/// its connection asynchronously on the blocking pool.
fn wait_closed(config: &StorageConfig) {
    let lock = companion(&config.sqlite_path, ".lock");
    for _ in 0..400 {
        let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(&lock) else {
            return;
        };
        if file.try_lock().is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("state lock still held");
}

async fn names(config: &StorageConfig) -> Vec<String> {
    let state = StateStore::open(config).await.unwrap();
    drop(state);
    wait_closed(config);
    let db = read_only(&config.sqlite_path);
    let mut stmt = db
        .prepare("SELECT name FROM watchlists ORDER BY name")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A store holding `base`, its backup set for 2026-12-07, then `later` (not in the set).
async fn store_with_backup() -> (tempfile::TempDir, StorageConfig) {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let state = StateStore::open(&config).await.unwrap();
    state.create_watchlist("base").await.unwrap();
    state.backup_now(day()).await.unwrap();
    state.create_watchlist("later").await.unwrap();
    drop(state);
    wait_closed(&config);
    (dir, config)
}

fn set_age(path: &Path, age: Duration) {
    let time = SystemTime::now() - age;
    let file = fs::OpenOptions::new().write(true).open(path);
    match file {
        Ok(file) => file.set_modified(time).unwrap(),
        // Folders: set the time through a read handle where the platform allows it.
        Err(_) => fs::File::open(path).unwrap().set_modified(time).unwrap(),
    }
}

// ---- damaged_reason ----

#[tokio::test]
async fn damaged_state_is_detected_without_opening() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let main = &config.sqlite_path;
    let wal = companion(main, "-wal");
    // Nothing on disk: a new database.
    assert_eq!(damaged_reason(main, DbKind::Sqlite).unwrap(), None);
    // A missing main next to a -wal.
    fs::write(&wal, [7u8; 100]).unwrap();
    assert!(damaged_reason(main, DbKind::Sqlite).unwrap().is_some());
    // A 0-byte main next to a 100-byte -wal: refused, the -wal unchanged.
    fs::write(main, []).unwrap();
    assert!(damaged_reason(main, DbKind::Sqlite).unwrap().is_some());
    assert!(matches!(
        StateStore::open(&config).await,
        Err(StorageError::DamagedState(_))
    ));
    assert_eq!(fs::read(&wal).unwrap(), [7u8; 100]);
    assert_eq!(fs::metadata(main).unwrap().len(), 0);
    // 4,096 bytes of non-SQLite: refused, unchanged.
    fs::remove_file(&wal).unwrap();
    let garbage: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    fs::write(main, &garbage).unwrap();
    assert!(damaged_reason(main, DbKind::Sqlite).unwrap().is_some());
    assert!(matches!(
        StateStore::open(&config).await,
        Err(StorageError::DamagedState(_))
    ));
    assert_eq!(fs::read(main).unwrap(), garbage);
    // Nothing on disk again: the open creates the database.
    fs::remove_file(main).unwrap();
    StateStore::open(&config).await.unwrap();
    assert!(main.exists());

    // DuckDB: a 0-byte main with a non-empty .wal.
    let dir = tempfile::tempdir().unwrap();
    let duck = dir.path().join("analytical.duckdb");
    fs::write(&duck, []).unwrap();
    fs::write(companion(&duck, ".wal"), [1u8; 10]).unwrap();
    assert!(damaged_reason(&duck, DbKind::DuckDb).unwrap().is_some());
    let config = StorageConfig::for_test(dir.path());
    assert!(matches!(
        AnalyticalStore::open(&config).await,
        Err(StorageError::DamagedState(_))
    ));
}

#[test]
fn a_fresh_duckdb_file_carries_the_magic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.duckdb");
    let db = duckdb::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE t (x INTEGER); CHECKPOINT;")
        .unwrap();
    drop(db);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(&bytes[8..12], b"DUCK");
    assert_eq!(damaged_reason(&path, DbKind::DuckDb).unwrap(), None);
}

// ---- retention ----

fn days(from: Date, to: Date) -> Vec<Date> {
    let mut out = Vec::new();
    let mut day = from;
    while day <= to {
        out.push(day);
        day = day.tomorrow().unwrap();
    }
    out
}

#[test]
fn retention_vectors() {
    let all = days(date(2026, 10, 1), date(2026, 12, 7));
    assert_eq!(all.len(), 68);
    let kept = retained(&all);
    let mut expected: BTreeMap<Date, Vec<&str>> = BTreeMap::new();
    for d in days(date(2026, 11, 24), date(2026, 12, 7)) {
        expected.insert(d, vec!["daily"]);
    }
    for d in [date(2026, 11, 29), date(2026, 12, 6), date(2026, 12, 7)] {
        expected.get_mut(&d).unwrap().push("weekly");
    }
    for d in [
        date(2026, 10, 25),
        date(2026, 11, 1),
        date(2026, 11, 8),
        date(2026, 11, 15),
        date(2026, 11, 22),
    ] {
        expected.insert(d, vec!["weekly"]);
    }
    assert_eq!(kept, expected);
    assert_eq!(kept.len(), 19);
    assert_eq!(all.iter().filter(|d| !kept.contains_key(d)).count(), 49);

    let all = days(date(2025, 12, 16), date(2026, 1, 4));
    assert_eq!(all.len(), 20);
    let kept = retained(&all);
    let mut expected: BTreeMap<Date, Vec<&str>> = BTreeMap::new();
    for d in days(date(2025, 12, 22), date(2026, 1, 4)) {
        expected.insert(d, vec!["daily"]);
    }
    for d in [date(2026, 1, 4), date(2025, 12, 28)] {
        expected.get_mut(&d).unwrap().push("weekly");
    }
    expected.insert(date(2025, 12, 21), vec!["weekly"]);
    assert_eq!(kept, expected);
    let removed: Vec<Date> = all.into_iter().filter(|d| !kept.contains_key(d)).collect();
    assert_eq!(removed, days(date(2025, 12, 16), date(2025, 12, 20)));
}

// ---- backup_now ----

#[tokio::test]
async fn daily_backup_installs_replaces_and_recovers() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let state = StateStore::open(&config).await.unwrap();
    state.create_watchlist("one").await.unwrap();
    let backups = dir.path().join("backups");
    fs::create_dir_all(backups.join(".old-2026-12-01")).unwrap();
    fs::write(backups.join(".old-2026-12-01").join("state.sqlite3"), b"x").unwrap();
    fs::create_dir_all(backups.join(".tmp-x")).unwrap();
    let report = state.backup_now(day()).await.unwrap();
    assert_eq!(report.set, backups.join("2026-12-07"));
    assert_eq!(report.recovered_old_sets, vec![date(2026, 12, 1)]);
    assert!(backups.join("2026-12-01").exists());
    assert!(!backups.join(".tmp-x").exists());
    let copy = read_only(&backups.join("2026-12-07").join("state.sqlite3"));
    let check: String = copy
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    let count: i64 = copy
        .query_row("SELECT count(*) FROM watchlists", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
    drop(copy);
    state.create_watchlist("two").await.unwrap();
    state.backup_now(day()).await.unwrap();
    let copy = read_only(&backups.join("2026-12-07").join("state.sqlite3"));
    let count: i64 = copy
        .query_row("SELECT count(*) FROM watchlists", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 2, "the second backup of the day replaced the set");
    let leftovers: Vec<String> = fs::read_dir(&backups)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".old-") || n.starts_with(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

// ---- restore ----

#[tokio::test]
async fn restore_moves_a_healthy_target_with_companions_aside() {
    let (_dir, config) = store_with_backup().await;
    let planted: Vec<(PathBuf, Vec<u8>)> = ["-wal", "-shm", "-journal"]
        .iter()
        .enumerate()
        .map(|(i, suffix)| {
            (
                companion(&config.sqlite_path, suffix),
                vec![i as u8 + 1; 64],
            )
        })
        .collect();
    // Let the store close (checkpoint) before planting companions.
    let state = StateStore::open(&config).await.unwrap();
    drop(state);
    wait_closed(&config);
    let main_bytes = fs::read(&config.sqlite_path).unwrap();
    for (path, bytes) in &planted {
        fs::write(path, bytes).unwrap();
    }
    let report = restore_when_closed(&config, BackupSet::Daily(day()), ID)
        .await
        .unwrap();
    assert_eq!(report.outcome, RestoreOutcome::Restored);
    let aside = config
        .data_root
        .join("backups")
        .join(format!("pre-restore-{ID}"));
    assert_eq!(fs::read(aside.join("state.sqlite3")).unwrap(), main_bytes);
    for (path, bytes) in &planted {
        let name = path.file_name().unwrap();
        assert_eq!(&fs::read(aside.join(name)).unwrap(), bytes);
        assert!(!path.exists());
    }
    let plan = fs::read_to_string(aside.join("restore.plan")).unwrap();
    assert!(plan.contains("state=completed"));
    assert!(plan.contains(&format!("restore_id={ID}")));
    assert_eq!(names(&config).await, vec!["base".to_owned()]);
    // The same id again: refused, nothing moves.
    let before = listing(&config.data_root);
    assert!(matches!(
        restore_when_closed(&config, BackupSet::Daily(day()), ID).await,
        Err(StorageError::RestoreFailed(_))
    ));
    assert_eq!(listing(&config.data_root), before);
}

#[tokio::test]
async fn restore_over_garbage_empty_and_missing_targets() {
    for target in ["garbage", "empty", "missing"] {
        let (_dir, config) = store_with_backup().await;
        let state = StateStore::open(&config).await.unwrap();
        drop(state);
        wait_closed(&config);
        let garbage = vec![0x5a; 4096];
        match target {
            "garbage" => fs::write(&config.sqlite_path, &garbage).unwrap(),
            "empty" => fs::write(&config.sqlite_path, []).unwrap(),
            _ => fs::remove_file(&config.sqlite_path).unwrap(),
        }
        let report = restore_when_closed(&config, BackupSet::Daily(day()), ID)
            .await
            .unwrap();
        assert_eq!(report.outcome, RestoreOutcome::Restored, "{target}");
        let aside = config
            .data_root
            .join("backups")
            .join(format!("pre-restore-{ID}"));
        match target {
            "garbage" => assert_eq!(fs::read(aside.join("state.sqlite3")).unwrap(), garbage),
            "empty" => assert_eq!(fs::metadata(aside.join("state.sqlite3")).unwrap().len(), 0),
            _ => assert!(!aside.exists(), "no aside folder for a missing target"),
        }
        assert_eq!(names(&config).await, vec!["base".to_owned()], "{target}");
    }
}

#[tokio::test]
async fn a_damaged_backup_is_refused_and_nothing_moves() {
    let (_dir, config) = store_with_backup().await;
    let state = StateStore::open(&config).await.unwrap();
    drop(state);
    wait_closed(&config);
    let copy = config
        .data_root
        .join("backups")
        .join("2026-12-07")
        .join("state.sqlite3");
    let mut bytes = fs::read(&copy).unwrap();
    assert!(bytes.len() >= 4 * 4096);
    bytes[2 * 4096..3 * 4096].fill(0);
    fs::write(&copy, &bytes).unwrap();
    let before = listing(&config.data_root);
    assert!(matches!(
        restore_when_closed(&config, BackupSet::Daily(day()), ID).await,
        Err(StorageError::RestoreFailed(_))
    ));
    assert_eq!(
        listing(&config.data_root),
        before,
        "nothing moved, no temp copy left"
    );
}

#[tokio::test]
async fn restore_inputs_are_validated_before_anything_changes() {
    let (_dir, config) = store_with_backup().await;
    let before = listing(&config.data_root);
    for name in ["../x", "pre-migration-bad"] {
        assert!(matches!(
            restore_state_backup(&config, BackupSet::PreMigration(name.to_owned()), ID).await,
            Err(StorageError::InvalidInput(_))
        ));
    }
    for id in ["../x", "ABCDEF0123456789", "0123456789abcde"] {
        assert!(matches!(
            restore_state_backup(&config, BackupSet::Daily(day()), id).await,
            Err(StorageError::InvalidInput(_))
        ));
    }
    assert_eq!(listing(&config.data_root), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn restore_is_refused_while_the_store_is_open() {
    let (_dir, config) = store_with_backup().await;
    let state = StateStore::open(&config).await.unwrap();
    let before = listing(&config.data_root);
    let start = std::time::Instant::now();
    let result = restore_state_backup(&config, BackupSet::Daily(day()), ID).await;
    assert!(
        start.elapsed() < Duration::from_millis(100),
        "{:?}",
        start.elapsed()
    );
    assert!(matches!(result, Err(StorageError::StoreBusy)));
    assert!(matches!(
        reconcile_restore(&config).await,
        Err(StorageError::StoreBusy)
    ));
    assert_eq!(listing(&config.data_root), before);
    drop(state);
}

/// docs/recovery.md "Undo a restore", in Rust.
#[tokio::test(flavor = "multi_thread")]
async fn undo_rehearsal_brings_back_the_wal_only_rows() {
    let source = tempfile::tempdir().unwrap();
    let source_config = StorageConfig::for_test(source.path());
    let state = StateStore::open(&source_config).await.unwrap();
    state.create_watchlist("base").await.unwrap();
    state.backup_now(day()).await.unwrap();
    drop(state);
    wait_closed(&source_config);
    let writer = rusqlite::Connection::open(&source_config.sqlite_path).unwrap();
    writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    writer
        .execute_batch("INSERT INTO watchlists (name) VALUES ('wal-1'), ('wal-2');")
        .unwrap();
    let target = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(target.path());
    for suffix in ["", "-wal", "-shm"] {
        fs::copy(
            companion(&source_config.sqlite_path, suffix),
            companion(&config.sqlite_path, suffix),
        )
        .unwrap();
    }
    let set = target.path().join("backups").join("2026-12-07");
    fs::create_dir_all(&set).unwrap();
    fs::copy(
        source
            .path()
            .join("backups")
            .join("2026-12-07")
            .join("state.sqlite3"),
        set.join("state.sqlite3"),
    )
    .unwrap();
    drop(writer);
    assert!(
        fs::metadata(companion(&config.sqlite_path, "-wal"))
            .unwrap()
            .len()
            > 0
    );

    restore_when_closed(&config, BackupSet::Daily(day()), ID)
        .await
        .unwrap();
    assert_eq!(names(&config).await, vec!["base".to_owned()]);
    wait_closed(&config);
    // Undo: move the restored files aside, move the pre-restore files back.
    let undo = target.path().join("undo");
    fs::create_dir_all(&undo).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let path = companion(&config.sqlite_path, suffix);
        if path.exists() {
            fs::rename(&path, undo.join(path.file_name().unwrap())).unwrap();
        }
    }
    let aside = target
        .path()
        .join("backups")
        .join(format!("pre-restore-{ID}"));
    for entry in fs::read_dir(&aside).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != "restore.plan" {
            fs::rename(entry.path(), target.path().join(entry.file_name())).unwrap();
        }
    }
    assert_eq!(
        names(&config).await,
        vec!["base".to_owned(), "wal-1".to_owned(), "wal-2".to_owned()]
    );
}

// ---- garbage collection ----

#[tokio::test]
async fn garbage_collection_removes_only_stale_temp_files() {
    let (dir, config) = store_with_backup().await;
    let now: Timestamp = Timestamp::now();
    let parquet = &config.parquet_root;
    let nested = parquet.join("raw_ohlcv").join("asset_class=EQ");
    fs::create_dir_all(&nested).unwrap();
    let hours = |h: u64| Duration::from_secs(h * 3600);
    let files = [
        (nested.join(".sentinel-tmp-abc"), hours(7), false),
        (nested.join(".sentinel-tmp-new"), hours(5), true),
        (parquet.join(".tmpAb12Cd"), hours(7), false),
        (parquet.join(".tmpAb12Cd.parquet"), hours(7), true),
        (nested.join("x.parquet"), hours(24 * 365), true),
        (
            parquet.join("stream_l2").join(".sentinel-tmp-rec"),
            hours(7),
            true,
        ),
    ];
    for (path, age, _) in &files {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"tmp").unwrap();
        set_age(path, *age);
    }
    // A link inside parquet_root to an outside folder with a stale temp file.
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let outside_tmp = outside.join(".sentinel-tmp-z");
    fs::write(&outside_tmp, b"tmp").unwrap();
    set_age(&outside_tmp, hours(7));
    let link = parquet.join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let status = std::process::Command::new("cmd")
            .raw_arg(format!(
                "/C mklink /J \"{}\" \"{}\"",
                link.display(),
                outside.display()
            ))
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
    }
    // Protected neighbours.
    let backups = config.data_root.join("backups");
    for name in [
        format!("pre-restore-{ID}"),
        "pre-migration-20261207T120000Z".to_owned(),
    ] {
        fs::create_dir_all(backups.join(&name)).unwrap();
        fs::write(backups.join(&name).join("state.sqlite3"), b"keep").unwrap();
    }

    let before = common::listing(&config.data_root);
    let dry = collect_garbage(&config, now, true).await.unwrap();
    assert_eq!(
        common::listing(&config.data_root),
        before,
        "a dry run changes nothing"
    );
    let real = collect_garbage(&config, now, false).await.unwrap();
    assert_eq!(
        dry, real,
        "the dry run reports exactly what the real run does"
    );
    for (path, _, kept) in &files {
        assert_eq!(path.exists(), *kept, "{}", path.display());
    }
    assert!(outside_tmp.exists(), "links are never followed");
    let mut removed = real.removed.clone();
    removed.sort();
    let mut expected = vec![nested.join(".sentinel-tmp-abc"), parquet.join(".tmpAb12Cd")];
    expected.sort();
    assert_eq!(removed, expected);
    assert_eq!(real.bytes, 6);
    let after = common::listing(&config.data_root);
    for (path, entry) in &before {
        let name = path.to_string_lossy();
        if name.contains("pre-restore-")
            || name.contains("pre-migration-")
            || name.ends_with(".lock")
            || name.starts_with("state.sqlite3")
            || name.starts_with("backups")
        {
            assert_eq!(after.get(path), Some(entry), "{name}");
        }
    }
    #[cfg(windows)]
    fs::remove_dir(&link).unwrap();
}

/// Review HK-1: on a first start (or a new dev slot) the state folder does not exist yet:
/// nothing is pending and nothing is created.
#[tokio::test]
async fn reconcile_on_a_missing_state_folder_is_nothing_pending() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("new-slot");
    let config = StorageConfig::for_test(&root);
    assert_eq!(reconcile_restore(&config).await.unwrap(), None);
    assert!(!root.exists());
}
