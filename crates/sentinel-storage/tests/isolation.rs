//! SPEC-0027 §7: profiles, keyring names and real-data isolation.
//!
//! This is the only test file that names the `Prod` profile.
#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: test code constructs a writer through `ParquetWriter::from_config`.
#![allow(clippy::disallowed_methods)]

mod common;

use std::path::{Path, PathBuf};

use common::{latest_migration, snapshot, spec_0003_db, wait_duckdb_closed, Fake};
use sentinel_storage::state::WatchlistItem;
use sentinel_storage::{
    collect_garbage, dev_slot_for_checkout, reconcile_restore, restore_state_backup,
    AnalyticalStore, BackupSet, ParquetWriter, StateStore, StorageConfig, StorageError,
    StorageProfile, DEV_DIR_NAME, PROD_DIR_NAME,
};

fn refused<T>(result: Result<T, StorageError>) -> String {
    match result {
        Err(StorageError::ProfileRefused(message)) => message,
        Err(other) => panic!("expected ProfileRefused, got {other}"),
        Ok(_) => panic!("expected ProfileRefused, got Ok"),
    }
}

#[test]
fn profile_parse_table() {
    use StorageProfile::{Dev, Prod, Test};
    let cases: [(Option<&str>, bool, StorageProfile); 7] = [
        (None, true, Dev),
        (None, false, Prod),
        (Some(""), false, Prod),
        (Some("  Dev "), false, Dev),
        (Some("TEST"), true, Test),
        (Some("prod"), true, Prod),
        (Some("dev\n"), false, Dev),
    ];
    for (value, debug, expected) in cases {
        assert_eq!(
            StorageProfile::parse(value, debug).unwrap(),
            expected,
            "{value:?} {debug}"
        );
    }
    for value in ["production", "live"] {
        for debug in [true, false] {
            assert!(matches!(
                StorageProfile::parse(Some(value), debug),
                Err(StorageError::InvalidInput(_))
            ));
        }
    }
    assert_eq!(Prod.to_string(), "prod");
    assert_eq!(Dev.to_string(), "dev");
    assert_eq!(Test.to_string(), "test");
}

#[test]
fn keyring_namespace_and_identifier_drift() {
    let profiles = [
        StorageProfile::Prod,
        StorageProfile::Dev,
        StorageProfile::Test,
    ];
    let services: Vec<_> = profiles.iter().map(|p| p.keyring_service()).collect();
    assert_eq!(
        services,
        [
            "dev.sentinel.terminal",
            "dev.sentinel.devprofile",
            "dev.sentinel.testprofile"
        ]
    );
    for (i, a) in services.iter().enumerate() {
        for (j, b) in services.iter().enumerate() {
            if i != j {
                assert!(!b.starts_with(a), "{a} is a prefix of {b}");
            }
        }
    }
    for profile in profiles {
        let entry = profile.vault_keyring_entry();
        assert_eq!(entry.service, profile.keyring_service());
        assert_eq!(entry.account, "byok-vault-master");
    }
    assert_eq!(PROD_DIR_NAME, "dev.sentinel.terminal");
    assert_eq!(DEV_DIR_NAME, "dev.sentinel.devprofile");
    // Drift test: Tauri's identifier and the production folder name are the same folder.
    let conf =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/tauri.conf.json");
    let text: String = std::fs::read_to_string(conf)
        .unwrap()
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    assert!(text.contains(&format!("\"identifier\":\"{PROD_DIR_NAME}\"")));
}

#[test]
fn extra_protected_roots_are_additive() {
    let fake = Fake::new();
    let base = StorageConfig::for_test(fake.sibling.join("x"));
    let before = base.protected_roots().to_vec();
    assert!(!before.is_empty(), "production roots are always protected");
    let extended = base.with_extra_protected_root(&fake.real);
    for root in &before {
        assert!(extended.protected_roots().contains(root));
    }
    assert!(extended.protected_roots().contains(&fake.real));
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "pins the debug-build fallback")]
fn compatibility_constructor_resolves_dev_in_a_debug_build() {
    assert!(
        std::env::var_os("SENTINEL_PROFILE").is_none(),
        "SENTINEL_PROFILE must be absent from the test environment"
    );
    let dir = tempfile::tempdir().unwrap();
    // The legacy constructor, named through a function pointer: no storage test calls it
    // directly (ISOLATION_SCAN_OK), and this test exists to pin its fallback.
    let legacy: fn(PathBuf) -> StorageConfig = StorageConfig::new;
    let config = legacy(dir.path().to_path_buf());
    assert_eq!(config.profile(), StorageProfile::Dev);
    assert_eq!(
        config.protected_roots(),
        StorageConfig::for_profile(StorageProfile::Dev, dir.path()).protected_roots()
    );
    #[cfg(windows)]
    if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
        if appdata.is_absolute() {
            assert!(config
                .protected_roots()
                .contains(&appdata.join(PROD_DIR_NAME)));
        }
    }
}

#[tokio::test]
async fn dev_root_inside_production_is_refused_before_any_file() {
    let fake = Fake::new();
    let config = fake.config(StorageProfile::Dev, fake.real.join("state").join("sub"));
    let message = refused(StateStore::open(&config).await);
    assert!(
        message.starts_with("dev profile refused: data_root="),
        "{message}"
    );
    assert!(
        message.contains("is inside the production data folder"),
        "{message}"
    );
    refused(AnalyticalStore::open(&config).await);
    refused(
        restore_state_backup(
            &config,
            BackupSet::Daily(jiff::civil::date(2026, 12, 7)),
            "0123456789abcdef",
        )
        .await,
    );
    refused(reconcile_restore(&config).await);
    refused(collect_garbage(&config, jiff::Timestamp::now(), false).await);
    assert_eq!(fake.real_entries(), 0, "no file, no folder, no lock");
}

#[tokio::test]
async fn overridden_paths_inside_production_are_refused() {
    let fake = Fake::new();
    let data_root = fake.sibling.join("x");
    let mut sqlite = fake.config(StorageProfile::Dev, &data_root);
    sqlite.sqlite_path = fake.real.join("state.sqlite3");
    let message = refused(StateStore::open(&sqlite).await);
    assert!(message.contains("sqlite_path="), "{message}");
    let mut duckdb = fake.config(StorageProfile::Dev, &data_root);
    duckdb.duckdb_path = fake.real.join("analytical.duckdb");
    assert!(refused(AnalyticalStore::open(&duckdb).await).contains("duckdb_path="));
    let mut parquet = fake.config(StorageProfile::Dev, &data_root);
    parquet.parquet_root = fake.real.join("parquet");
    assert!(refused(AnalyticalStore::open(&parquet).await).contains("parquet_root="));
    assert_eq!(fake.real_entries(), 0);
    assert!(!data_root.exists(), "the sibling data_root was not created");
}

#[tokio::test]
async fn test_profile_is_isolated_too() {
    let fake = Fake::new();
    refused(StateStore::open(&fake.test_config(fake.real.join("x"))).await);
    let ok = fake.test_config(fake.sibling.join("x"));
    StateStore::open(&ok).await.unwrap();
    AnalyticalStore::open(&ok).await.unwrap();
    assert_eq!(fake.real_entries(), 0);
}

#[tokio::test]
async fn prod_profile_opens_the_production_folder() {
    let fake = Fake::new();
    let config = fake.config(StorageProfile::Prod, fake.real.join("state"));
    config.verify_isolation().unwrap();
    StateStore::open(&config).await.unwrap();
    AnalyticalStore::open(&config).await.unwrap();
    assert!(fake.real.join("state").join("state.sqlite3").exists());
}

#[tokio::test]
async fn parquet_writer_from_config_refuses_a_dev_root_inside_production() {
    let fake = Fake::new();
    let config = fake.config(StorageProfile::Dev, fake.real.join("state"));
    refused(ParquetWriter::from_config(&config).await);
    assert_eq!(fake.real_entries(), 0);
    let outside = fake.config(StorageProfile::Dev, fake.sibling.join("w"));
    ParquetWriter::from_config(&outside).await.unwrap();
}

#[test]
fn dev_slot_vectors() {
    assert_eq!(
        dev_slot_for_checkout(Path::new("/home/dev/sentinel")),
        "sentinel-58f2d56c"
    );
    #[cfg(windows)]
    assert_eq!(
        dev_slot_for_checkout(Path::new(r"C:\Users\Dev\Sentinel")),
        "sentinel-82b7220b"
    );
    assert_eq!(
        dev_slot_for_checkout(Path::new("/srv/My Repo!")),
        "my-repo--fbf004a7"
    );
    let long = format!("/srv/{}", "a".repeat(70));
    let slot = dev_slot_for_checkout(Path::new(&long));
    assert_eq!(slot.len(), 40 + 9);
    assert!(slot.starts_with(&"a".repeat(40)));
    for path in [
        "/home/dev/sentinel",
        "/srv/My Repo!",
        &long,
        "/",
        "/srv/--Ünïcode--",
        "/srv/_",
    ] {
        let slot = dev_slot_for_checkout(Path::new(path));
        let bytes = slot.as_bytes();
        assert!((1..=64).contains(&bytes.len()), "{slot}");
        assert!(
            bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit(),
            "{slot}"
        );
        assert!(
            bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-'),
            "{slot}"
        );
    }
    assert!(dev_slot_for_checkout(Path::new("/")).starts_with("checkout-"));
}

#[test]
fn for_desktop_profiles() {
    let fake = Fake::new();
    let local = vec![fake.local()];
    let checkout = Path::new("/home/dev/sentinel");
    let prod = StorageConfig::for_desktop_with(StorageProfile::Prod, None, Some(checkout), &local)
        .unwrap();
    assert_eq!(prod.profile(), StorageProfile::Prod);
    assert_eq!(prod.data_root, fake.real);
    let devprofile = fake.local().join(DEV_DIR_NAME);
    let dev = [
        (
            StorageConfig::for_desktop_with(StorageProfile::Dev, None, Some(checkout), &local),
            devprofile.join("sentinel-58f2d56c"),
        ),
        (
            StorageConfig::for_desktop_with(
                StorageProfile::Dev,
                Some("feature-x"),
                Some(checkout),
                &local,
            ),
            devprofile.join("feature-x"),
        ),
        (
            StorageConfig::for_desktop_with(StorageProfile::Dev, None, None, &local),
            devprofile.join("default"),
        ),
    ];
    for (config, root) in dev {
        let config = config.unwrap();
        assert_eq!(config.profile(), StorageProfile::Dev);
        assert_eq!(config.data_root, root);
        assert!(config.protected_roots().contains(&fake.real));
        config.verify_isolation().unwrap();
    }
    assert!(matches!(
        StorageConfig::for_desktop_with(StorageProfile::Dev, Some("Bad Slot"), None, &local),
        Err(StorageError::InvalidInput(_))
    ));
    refused(StorageConfig::for_desktop_with(
        StorageProfile::Test,
        None,
        Some(checkout),
        &local,
    ));
    assert_eq!(fake.real_entries(), 0);
}

// ---- Store identity, profile marker and lock (SPEC-0027 §4.3, Amendment A2) ----

#[tokio::test]
async fn profile_marker_refuses_another_profile_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let test = StorageConfig::for_test(dir.path());
    let state = StateStore::open(&test).await.unwrap();
    state.create_watchlist("marker").await.unwrap();
    drop(state);
    let before = snapshot(&test.sqlite_path);
    assert!(before
        .3
        .contains(&("profile".to_owned(), "test".to_owned())));
    let dev = StorageConfig::for_profile(StorageProfile::Dev, dir.path());
    match StateStore::open(&dev).await {
        Err(StorageError::ProfileMismatch { stored, running }) => {
            assert_eq!(stored, "test");
            assert_eq!(running, StorageProfile::Dev);
        }
        Err(other) => panic!("expected ProfileMismatch, got {other}"),
        Ok(_) => panic!("expected ProfileMismatch, got Ok"),
    }
    assert_eq!(snapshot(&test.sqlite_path), before);

    let store = AnalyticalStore::open(&test).await.unwrap();
    drop(store);
    wait_duckdb_closed(&test.duckdb_path);
    assert!(matches!(
        AnalyticalStore::open(&dev).await,
        Err(StorageError::ProfileMismatch { ref stored, running: StorageProfile::Dev }) if stored == "test"
    ));
}

#[tokio::test]
async fn foreign_databases_are_refused_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let db = rusqlite::Connection::open(&config.sqlite_path).unwrap();
    db.execute_batch("CREATE TABLE foo (x); INSERT INTO foo VALUES (1), (2);")
        .unwrap();
    db.pragma_update(None, "application_id", 0x1234_5678)
        .unwrap();
    drop(db);
    let before = snapshot(&config.sqlite_path);
    assert!(matches!(
        StateStore::open(&config).await,
        Err(StorageError::ForeignDatabase("application_id"))
    ));
    assert_eq!(snapshot(&config.sqlite_path), before);

    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let db = rusqlite::Connection::open(&config.sqlite_path).unwrap();
    db.execute_batch("CREATE TABLE foo (x); INSERT INTO foo VALUES (1);")
        .unwrap();
    drop(db);
    let before = snapshot(&config.sqlite_path);
    assert!(matches!(
        StateStore::open(&config).await,
        Err(StorageError::ForeignDatabase("unknown schema"))
    ));
    assert_eq!(snapshot(&config.sqlite_path), before);
}

#[tokio::test]
async fn spec_0003_database_is_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_profile(StorageProfile::Dev, dir.path());
    let db = spec_0003_db(&config.sqlite_path);
    db.execute("INSERT INTO watchlists (name) VALUES ('kept')", [])
        .unwrap();
    drop(db);
    let state = StateStore::open(&config).await.unwrap();
    drop(state);
    let (app, version, counts, meta) = snapshot(&config.sqlite_path);
    assert_eq!(app, 1_397_642_316);
    assert_eq!(version, latest_migration());
    assert_eq!(counts["watchlists"], 1);
    assert!(meta.contains(&("profile".to_owned(), "dev".to_owned())));
}

#[tokio::test]
async fn second_open_of_a_migrated_store_shares_it() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let first = StateStore::open(&config).await.unwrap();
    let second = StateStore::open(&config).await.unwrap();
    let a = first.create_watchlist("first").await.unwrap();
    let b = second.create_watchlist("second").await.unwrap();
    assert_eq!(second.create_watchlist("first").await.unwrap(), a);
    assert_eq!(first.create_watchlist("second").await.unwrap(), b);
    let figi = sentinel_core::Figi::parse("BBG000B9XRY4").unwrap();
    first
        .add_watchlist_item(b, WatchlistItem::Figi(figi.clone()))
        .await
        .unwrap();
    assert_eq!(
        second.watchlist_items(b).await.unwrap(),
        vec![WatchlistItem::Figi(figi)]
    );
    // drop-then-reopen works although the close is asynchronous.
    drop(first);
    StateStore::open(&config).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn two_openers_needing_a_migration() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    drop(spec_0003_db(&config.sqlite_path));
    let (a, b) = tokio::join!(StateStore::open(&config), StateStore::open(&config));
    let (a, b) = (a.unwrap(), b.unwrap());
    let id = a.create_watchlist("x").await.unwrap();
    assert_eq!(b.create_watchlist("x").await.unwrap(), id);
    let (_, version, _, meta) = snapshot(&config.sqlite_path);
    assert_eq!(version, latest_migration());
    assert!(meta.contains(&("profile".to_owned(), "test".to_owned())));
    let copies = std::fs::read_dir(config.data_root.join("backups"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("pre-migration-")
        })
        .count();
    assert_eq!(copies, 1, "exactly one opener migrated");
    // Both returned handles hold the shared lock: a restore is refused at once.
    assert!(matches!(
        restore_state_backup(
            &config,
            BackupSet::Daily(jiff::civil::date(2026, 12, 7)),
            "0123456789abcdef",
        )
        .await,
        Err(StorageError::StoreBusy)
    ));
    drop((a, b));
}

#[tokio::test(flavor = "multi_thread")]
async fn backup_runs_while_another_handle_commits() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let backup = StateStore::open(&config).await.unwrap();
    let writer = StateStore::open(&config).await.unwrap();
    let writes = tokio::spawn(async move {
        for i in 0..200 {
            writer.create_watchlist(&format!("w{i}")).await.unwrap();
        }
    });
    let day = jiff::civil::date(2026, 12, 7);
    let report = backup.backup_now(day).await.unwrap();
    writes.await.unwrap();
    assert!(report.set.join("state.sqlite3").exists());
}

const CHILD_ENV: &str = "SENTINEL_STORAGE_TEST_CHILD_DIR";

/// Re-executes this test binary: the child opens the same store while the parent holds
/// it, and each reads the other's committed row.
#[tokio::test(flavor = "multi_thread")]
async fn writer_in_child_process() {
    if let Some(dir) = std::env::var_os(CHILD_ENV) {
        let config = StorageConfig::for_test(PathBuf::from(dir));
        let state = StateStore::open(&config).await.unwrap();
        state.create_watchlist("child").await.unwrap();
        let db = common::read_only(&config.sqlite_path);
        let parent: i64 = db
            .query_row(
                "SELECT count(*) FROM watchlists WHERE name = 'parent'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(parent, 1, "the child reads the parent's row");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let state = StateStore::open(&config).await.unwrap();
    state.create_watchlist("parent").await.unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "writer_in_child_process",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(CHILD_ENV, dir.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("1 passed"), "{stdout}");
    let db = common::read_only(&config.sqlite_path);
    let child: i64 = db
        .query_row(
            "SELECT count(*) FROM watchlists WHERE name = 'child'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(child, 1, "the parent reads the child's row");
    drop(state);
}

/// Review ISO-1: a configured path that reaches the production root through `..` is
/// refused by every entry point, and the production tree is unchanged.
#[tokio::test]
async fn dot_segments_cannot_reach_the_production_root() {
    let fake = Fake::new();
    let r = &fake.real;
    let stale = r.join(".restore-state.sqlite3-ffffffffffffffff.tmp");
    std::fs::write(&stale, b"production").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7 * 3600))
        .unwrap();
    let old_set = r.join("backups").join(".old-2026-12-01");
    std::fs::create_dir_all(&old_set).unwrap();
    std::fs::write(old_set.join("state.sqlite3"), b"production").unwrap();
    let before = common::listing(r);
    for field in ["sqlite_path", "data_root", "parquet_root", "duckdb_path"] {
        let mut config = fake.test_config(fake.sibling.join("x"));
        match field {
            "sqlite_path" => config.sqlite_path = r.join(".."),
            "data_root" => config.data_root = r.join(".."),
            "parquet_root" => config.parquet_root = r.join(".."),
            _ => config.duckdb_path = r.join("..").join("a.duckdb"),
        }
        let message = refused(config.verify_isolation());
        assert!(message.contains(&format!("{field}=")), "{message}");
        assert!(message.contains("plain path"), "{message}");
        refused(StateStore::open(&config).await);
        refused(AnalyticalStore::open(&config).await);
        refused(collect_garbage(&config, jiff::Timestamp::now(), false).await);
        refused(reconcile_restore(&config).await);
        refused(
            restore_state_backup(
                &config,
                BackupSet::Daily(jiff::civil::date(2026, 12, 7)),
                "0123456789abcdef",
            )
            .await,
        );
    }
    assert_eq!(
        common::listing(r),
        before,
        "the production tree is unchanged"
    );
    assert!(!fake.sibling.join("x").exists());
}

/// Review ISO-1: the derived `backups/` root is guarded, so a link planted there that
/// points into the production root is refused.
#[tokio::test]
async fn backup_root_linked_into_production_is_refused() {
    let fake = Fake::new();
    let data_root = fake.sibling.join("x");
    std::fs::create_dir_all(&data_root).unwrap();
    let link = data_root.join("backups");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&fake.real, &link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("cmd")
            .raw_arg(format!(
                "/C mklink /J \"{}\" \"{}\"",
                link.display(),
                fake.real.display()
            ))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
    let config = fake.test_config(&data_root);
    let message = refused(config.verify_isolation());
    assert!(message.contains("backup_root="), "{message}");
    refused(collect_garbage(&config, jiff::Timestamp::now(), false).await);
    assert_eq!(fake.real_entries(), 0);
    #[cfg(windows)]
    std::fs::remove_dir(&link).unwrap();
}
