#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rusqlite::params;
use sentinel_core::{Figi, OpenDataId, ProviderId};
use sentinel_storage::state::{IngestionJob, LayoutProfile, WatchlistItem};
use sentinel_storage::{SecretBytes, SecretString, StateStore, StorageConfig, StorageError, Vault};

#[tokio::test]
async fn sqlite_migration_and_transactional_state_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let state = StateStore::open(&config).await.unwrap();
    let provider = ProviderId::new("test").unwrap();
    let watchlist = state.create_watchlist("Rates").await.unwrap();
    assert_eq!(state.create_watchlist("Rates").await.unwrap(), watchlist);
    let figi = WatchlistItem::Figi(Figi::parse("BBG000B9XRY4").unwrap());
    let entity = WatchlistItem::OpenData(OpenDataId::parse("od:1").unwrap());
    assert!(state
        .add_watchlist_item(watchlist + 1, figi.clone())
        .await
        .is_err());
    for item in [figi.clone(), figi.clone(), entity.clone()] {
        state.add_watchlist_item(watchlist, item).await.unwrap();
    }
    for (profile, layout) in [
        (LayoutProfile::Widescreen, "[1]"),
        (LayoutProfile::SuperUltrawide, "[1,2]"),
    ] {
        state
            .put_workspace_layout("Daily", profile, layout)
            .await
            .unwrap();
    }
    let job = IngestionJob {
        job_id: "job-1".into(),
        provider_id: provider.clone(),
        status: "complete".into(),
        updated_at: "2025-05-13T12:34:56Z".parse().unwrap(),
    };
    state.put_ingestion_job(job.clone()).await.unwrap();
    state
        .put_provider_entitlement(&provider, "delayed", true)
        .await
        .unwrap();
    drop(state);
    let state = StateStore::open(&config).await.unwrap();
    assert_eq!(
        state.watchlist_items(watchlist).await.unwrap(),
        [figi, entity]
    );
    assert_eq!(
        state
            .workspace_layout("Daily", LayoutProfile::Widescreen)
            .await
            .unwrap()
            .as_deref(),
        Some("[1]")
    );
    assert_eq!(
        state
            .workspace_layout("Daily", LayoutProfile::SuperUltrawide)
            .await
            .unwrap()
            .as_deref(),
        Some("[1,2]")
    );
    assert_eq!(state.ingestion_job("job-1").await.unwrap(), Some(job));
    assert_eq!(
        state
            .provider_entitlement(&provider, "delayed")
            .await
            .unwrap(),
        Some(true)
    );
}

#[tokio::test]
async fn vault_reopens_and_rotates_nonce_without_plaintext_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let provider = ProviderId::new("fixture").unwrap();
    let token = "sentinel-utf8-fixture-crédito-0123456789";
    let state = StateStore::open(&config).await.unwrap();
    let vault = Vault::open(&state, SecretString::new("test passphrase"))
        .await
        .unwrap();
    assert!(vault
        .get_secret(&provider, "token")
        .await
        .unwrap()
        .is_none());
    vault
        .put_secret(&provider, "token", SecretString::new(token))
        .await
        .unwrap();
    let nonce_before = read_nonce(config.sqlite_path.clone()).await;
    vault
        .put_secret(&provider, "token", SecretString::new(token))
        .await
        .unwrap();
    let nonce_after = read_nonce(config.sqlite_path.clone()).await;
    assert_eq!(nonce_after.len(), 12);
    assert_ne!(nonce_after, nonce_before);
    let path = config.sqlite_path.clone();
    tokio::task::spawn_blocking(move || {
        let sqlite = rusqlite::Connection::open(&path).unwrap();
        let assert_ciphertext_only = |path| {
            let data = std::fs::read(path).unwrap();
            assert!(!data
                .windows(token.len())
                .any(|window| window == token.as_bytes()));
        };
        assert_ciphertext_only(path.clone());
        assert_ciphertext_only(path.with_extension("sqlite3-wal"));
        sqlite
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        assert_ciphertext_only(path);
    })
    .await
    .unwrap();
    drop(vault);
    drop(state);

    let state = StateStore::open(&config).await.unwrap();
    let vault = Vault::open(&state, SecretString::new("test passphrase"))
        .await
        .unwrap();
    let recovered = vault.get_secret(&provider, "token").await.unwrap().unwrap();
    assert_eq!(recovered.expose_secret(), token);
    let metadata = vault.list_secret_metadata().await.unwrap();
    assert_eq!(metadata.len(), 1);
    assert_eq!(metadata[0].provider_id, provider);
    assert_eq!(metadata[0].key_name, "token");
    assert!(!format!("{metadata:?}").contains(token));
    vault.delete_secret(&provider, "token").await.unwrap();
    assert!(vault
        .get_secret(&provider, "token")
        .await
        .unwrap()
        .is_none());
}

async fn read_nonce(path: PathBuf) -> Vec<u8> {
    tokio::task::spawn_blocking(move || {
        let sqlite = rusqlite::Connection::open(path).unwrap();
        sqlite
            .query_row("SELECT nonce FROM byok_vault", [], |row| row.get(0))
            .unwrap()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn vault_authentication_rejects_paired_nonce_and_ciphertext_swap() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::new(dir.path());
    let state = StateStore::open(&config).await.unwrap();
    let vault = Vault::open_with_key_material(&state, SecretBytes::new(vec![4; 32]))
        .await
        .unwrap();
    let a = ProviderId::new("fixture-a").unwrap();
    let b = ProviderId::new("fixture-b").unwrap();
    vault
        .put_secret(&a, "key", SecretString::new("test secret a"))
        .await
        .unwrap();
    vault
        .put_secret(&b, "key", SecretString::new("test secret b"))
        .await
        .unwrap();
    let (first, second) = (a.clone(), b.clone());
    tokio::task::spawn_blocking(move || {
        let mut sqlite = rusqlite::Connection::open(config.sqlite_path).unwrap();
        let transaction = sqlite.transaction().unwrap();
        let entry = |provider: &ProviderId| {
            transaction
                .query_row(
                    "SELECT nonce, ciphertext FROM byok_vault WHERE provider_id = ?",
                    [provider.as_str()],
                    |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?)),
                )
                .unwrap()
        };
        let (from_a, from_b) = (entry(&first), entry(&second));
        for (target, (nonce, ciphertext)) in [(first.as_str(), from_b), (second.as_str(), from_a)] {
            transaction
                .execute(
                    "UPDATE byok_vault SET nonce = ?, ciphertext = ? WHERE provider_id = ?",
                    params![nonce, ciphertext, target],
                )
                .unwrap();
        }
        transaction.commit().unwrap();
    })
    .await
    .unwrap();
    for provider in [&a, &b] {
        assert!(matches!(
            vault.get_secret(provider, "key").await,
            Err(StorageError::VaultAuthentication)
        ));
    }
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn vault_wrappers_redact_debug_display_and_tracing() {
    let secret_text = "not-a-real-key";
    let secret = SecretString::new(secret_text);
    let bytes = SecretBytes::new(secret_text.as_bytes().to_vec());
    assert_eq!(
        format!("{secret:?} {secret} {bytes:?} {bytes}"),
        "[REDACTED] [REDACTED] [REDACTED] [REDACTED]"
    );
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(secret = ?secret, bytes = %bytes, "vault formatting fixture");
    });
    let output = capture.0.lock().unwrap();
    let output = std::str::from_utf8(&output).unwrap();
    assert!(
        output.contains("secret=[REDACTED] bytes=[REDACTED]"),
        "{output}"
    );
    assert!(!output.contains(secret_text));
}
