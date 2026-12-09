//! SPEC-0027 §4.4–§4.9 / §7 "Vault v2". Synthetic secrets only.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::time::Instant;

use aes_gcm::{aead::AeadInPlace, Aes256Gcm, KeyInit, Tag};
use common::{hkdf_expand32, hmac, read_only, vault_hash};
use sentinel_core::ProviderId;
use sentinel_storage::{
    SecretBytes, SecretString, StateStore, StorageConfig, StorageError, StorageProfile, Vault,
    VaultAudit, VaultOpenReport,
};

const MATERIAL: [u8; 32] = [0x42; 32];
const SECRETS: [&str; 4] = [
    "synthetic-token-1",
    "synthetic-fred-2",
    "synthetic-new-value-3",
    "synthetic-passphrase",
];

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).unwrap()
}

fn material(byte: u8) -> SecretBytes {
    SecretBytes::new(vec![byte; 32])
}

async fn store(dir: &Path, profile: StorageProfile) -> (StorageConfig, StateStore) {
    let config = StorageConfig::for_profile(profile, dir);
    let state = StateStore::open(&config).await.unwrap();
    (config, state)
}

fn exec(path: &Path, sql: &str) {
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

fn query_i64(path: &Path, sql: &str) -> i64 {
    read_only(path)
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn record(path: &Path) -> (i64, i64, Vec<u8>, Vec<u8>, i64) {
    read_only(path)
        .query_row(
            "SELECT key_id, kdf_id, salt, check_tag, seals FROM byok_vault_key",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap()
}

fn expect_err<T>(result: Result<T, StorageError>) -> StorageError {
    match result {
        Err(error) => error,
        Ok(_) => panic!("expected an error"),
    }
}

/// The v2 AAD, byte by byte.
fn aad(version: u8, key_id: u32, provider: &[u8], name: &[u8], lens: (u16, u16)) -> Vec<u8> {
    let mut aad = b"SNTL-VAULT".to_vec();
    aad.push(version);
    aad.extend_from_slice(&key_id.to_be_bytes());
    aad.extend_from_slice(&lens.0.to_be_bytes());
    aad.extend_from_slice(provider);
    aad.extend_from_slice(&lens.1.to_be_bytes());
    aad.extend_from_slice(name);
    aad
}

fn gcm_open(key: &[u8; 32], nonce: &[u8], ciphertext: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let (body, tag) = ciphertext.split_at(ciphertext.len() - 16);
    let mut plaintext = body.to_vec();
    Aes256Gcm::new(key.into())
        .decrypt_in_place_detached(
            aes_gcm::Nonce::from_slice(nonce),
            aad,
            &mut plaintext,
            Tag::from_slice(tag),
        )
        .ok()?;
    Some(plaintext)
}

#[tokio::test]
async fn independent_construction_decrypts_the_raw_row() {
    let dir = tempfile::tempdir().unwrap();
    let (config, state) = store(dir.path(), StorageProfile::Test).await;
    let vault = Vault::open_with_key_material(&state, SecretBytes::new(MATERIAL.to_vec()))
        .await
        .unwrap();
    vault
        .put_secret(&provider("brapi"), "token", SecretString::new(SECRETS[0]))
        .await
        .unwrap();
    let (key_id, kdf_id, salt, check_tag, _) = record(&config.sqlite_path);
    assert_eq!((key_id, kdf_id), (1, 3));
    // kdf 3: root = HKDF-Extract(salt, material); subkeys by HKDF-Expand.
    let root = hmac(&salt, &MATERIAL);
    let mut aes_info = b"sentinel/vault/v2/aes-256-gcm".to_vec();
    aes_info.extend_from_slice(&1u32.to_be_bytes());
    let aes = hkdf_expand32(&root, &aes_info);
    let mut check_info = b"sentinel/vault/v2/check".to_vec();
    check_info.extend_from_slice(&3u16.to_be_bytes());
    check_info.extend_from_slice(&1u32.to_be_bytes());
    check_info.extend_from_slice(&salt);
    assert_eq!(hkdf_expand32(&root, &check_info).to_vec(), check_tag);
    let (nonce, ciphertext, format): (Vec<u8>, Vec<u8>, i64) = read_only(&config.sqlite_path)
        .query_row(
            "SELECT nonce, ciphertext, format FROM byok_vault",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(format, 2);
    let good = aad(2, 1, b"brapi", b"token", (5, 5));
    assert_eq!(good.len(), 29);
    assert_eq!(
        gcm_open(&aes, &nonce, &ciphertext, &good).unwrap(),
        SECRETS[0].as_bytes()
    );
    for (label, bad) in [
        ("version", aad(1, 1, b"brapi", b"token", (5, 5))),
        ("key_id", aad(2, 2, b"brapi", b"token", (5, 5))),
        ("provider length", aad(2, 1, b"brapi", b"token", (6, 5))),
        ("name length", aad(2, 1, b"brapi", b"token", (5, 4))),
        ("provider", aad(2, 1, b"brapX", b"token", (5, 5))),
        ("name", aad(2, 1, b"brapi", b"tokeX", (5, 5))),
    ] {
        assert!(
            gcm_open(&aes, &nonce, &ciphertext, &bad).is_none(),
            "{label}"
        );
    }
}

#[tokio::test]
async fn round_trips_on_material_and_test_passphrase_vaults() {
    for passphrase in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (config, state) = store(dir.path(), StorageProfile::Test).await;
        let open = |state: StateStore| async move {
            if passphrase {
                Vault::open(&state, SecretString::new(SECRETS[3])).await
            } else {
                Vault::open_with_key_material(&state, material(7)).await
            }
        };
        let vault = open(state.clone()).await.unwrap();
        vault
            .put_secret(&provider("brapi"), "token", SecretString::new(SECRETS[0]))
            .await
            .unwrap();
        vault
            .put_secret(&provider("fred"), "api_key", SecretString::new(SECRETS[1]))
            .await
            .unwrap();
        drop(vault);
        let vault = open(state.clone()).await.unwrap();
        let value = vault
            .get_secret(&provider("fred"), "api_key")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(value.expose_secret(), SECRETS[1]);
        let expected_kdf = if passphrase { 65_520 } else { 3 };
        assert_eq!(record(&config.sqlite_path).1, expected_kdf);
        assert_eq!(
            query_i64(
                &config.sqlite_path,
                "SELECT count(*) FROM byok_vault WHERE format = 2 AND key_id = 1"
            ),
            2
        );
    }
}

#[tokio::test]
async fn wrong_key_is_refused_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (config, state) = store(dir.path(), StorageProfile::Test).await;
    let vault = Vault::open_with_key_material(&state, material(1))
        .await
        .unwrap();
    vault
        .put_secret(&provider("brapi"), "token", SecretString::new(SECRETS[0]))
        .await
        .unwrap();
    let before = vault_hash(&config.sqlite_path);
    assert!(matches!(
        Vault::open_with_key_material(&state, material(2)).await,
        Err(StorageError::VaultWrongKey)
    ));
    assert_eq!(vault_hash(&config.sqlite_path), before);

    let dir = tempfile::tempdir().unwrap();
    let (config, state) = store(dir.path(), StorageProfile::Test).await;
    Vault::open(&state, SecretString::new(SECRETS[3]))
        .await
        .unwrap();
    let before = vault_hash(&config.sqlite_path);
    assert!(matches!(
        Vault::open(&state, SecretString::new("synthetic-wrong")).await,
        Err(StorageError::VaultWrongKey)
    ));
    assert_eq!(vault_hash(&config.sqlite_path), before);
}

#[tokio::test]
async fn one_damaged_entry_is_isolated_then_quarantined_by_a_put() {
    let dir = tempfile::tempdir().unwrap();
    let (config, state) = store(dir.path(), StorageProfile::Test).await;
    let vault = Vault::open_with_key_material(&state, material(3))
        .await
        .unwrap();
    vault
        .put_secret(&provider("brapi"), "token", SecretString::new(SECRETS[0]))
        .await
        .unwrap();
    vault
        .put_secret(&provider("fred"), "api_key", SecretString::new(SECRETS[1]))
        .await
        .unwrap();
    // Flip one ciphertext byte of one entry.
    let db = rusqlite::Connection::open(&config.sqlite_path).unwrap();
    let mut bytes: Vec<u8> = db
        .query_row(
            "SELECT ciphertext FROM byok_vault WHERE provider_id = 'fred'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    bytes[0] ^= 0x01;
    db.execute(
        "UPDATE byok_vault SET ciphertext = ?1 WHERE provider_id = 'fred'",
        [&bytes],
    )
    .unwrap();
    drop(db);
    let damaged_row: (Vec<u8>, Vec<u8>, String) = read_only(&config.sqlite_path)
        .query_row(
            "SELECT nonce, ciphertext, updated_at FROM byok_vault WHERE provider_id = 'fred'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert!(matches!(
        vault.get_secret(&provider("fred"), "api_key").await,
        Err(StorageError::VaultAuthentication)
    ));
    assert_eq!(
        vault
            .get_secret(&provider("brapi"), "token")
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        SECRETS[0]
    );
    let audit = vault.audit().await.unwrap();
    assert_eq!(audit.readable, 1);
    assert_eq!(audit.unreadable.len(), 1);
    assert_eq!(audit.unreadable[0].key_name, "api_key");
    // Opening still succeeds with one damaged entry.
    Vault::open_with_key_material(&state, material(3))
        .await
        .unwrap();
    vault
        .put_secret(&provider("fred"), "api_key", SecretString::new(SECRETS[2]))
        .await
        .unwrap();
    let audit = vault.audit().await.unwrap();
    assert_eq!(audit.quarantined.len(), 1);
    let moved: (Vec<u8>, Vec<u8>, String, String, i64, i64) = read_only(&config.sqlite_path)
        .query_row(
            "SELECT nonce, ciphertext, original_updated_at, reason, format, key_id
             FROM byok_vault_quarantine WHERE provider_id = 'fred'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!((moved.0, moved.1, moved.2), damaged_row, "byte-identical");
    assert_eq!(moved.3, "authentication_failed");
    assert_eq!((moved.4, moved.5), (2, 1));
    assert_eq!(
        vault
            .get_secret(&provider("fred"), "api_key")
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        SECRETS[2]
    );
}

#[tokio::test]
async fn registry_and_downgrade_refusals_write_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (config, state) = store(dir.path(), StorageProfile::Dev).await;
    let vault = Vault::open_with_key_material(&state, material(5))
        .await
        .unwrap();
    vault
        .put_secret(&provider("brapi"), "token", SecretString::new(SECRETS[0]))
        .await
        .unwrap();
    drop(vault);
    assert_eq!(
        query_i64(
            &config.sqlite_path,
            "SELECT CAST(value AS INTEGER) FROM storage_meta WHERE key = 'vault.kdf_floor'"
        ),
        3
    );
    let path = &config.sqlite_path;
    let cases: [(&str, &str); 5] = [
        ("UPDATE byok_vault_key SET kdf_id = 1", "VaultKdfDowngrade { record: 1, floor: 3 }"),
        ("UPDATE byok_vault_key SET kdf_id = 65520", "VaultKdfDowngrade { record: 65520, floor: 3 }"),
        ("UPDATE byok_vault_key SET kdf_id = 9", "VaultFormatUnsupported { kdf_id: 9 }"),
        ("UPDATE byok_vault_key SET kdf_id = 2", "VaultKdfDowngrade { record: 2, floor: 3 }"),
        (
            "UPDATE byok_vault_key SET kdf_id = 1; UPDATE storage_meta SET value = '1' WHERE key = 'vault.kdf_floor'",
            "InvalidData(\"vault rows are newer than the key record\")",
        ),
    ];
    for (tamper, expected) in cases {
        exec(path, tamper);
        let before = vault_hash(path);
        let rows = query_i64(path, "SELECT count(*) FROM byok_vault");
        let error = expect_err(Vault::open_with_key_material(&state, material(5)).await);
        assert_eq!(format!("{error:?}"), expected, "{tamper}");
        assert_eq!(vault_hash(path), before, "{tamper}");
        assert_eq!(query_i64(path, "SELECT count(*) FROM byok_vault"), rows);
        assert_eq!(
            query_i64(path, "SELECT count(*) FROM byok_vault_quarantine"),
            0
        );
        exec(
            path,
            "UPDATE byok_vault_key SET kdf_id = 3; UPDATE storage_meta SET value = '3' WHERE key = 'vault.kdf_floor'",
        );
    }
    Vault::open_with_key_material(&state, material(5))
        .await
        .unwrap();
}

#[tokio::test]
async fn unlock_method_must_match_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state) = store(dir.path(), StorageProfile::Test).await;
    Vault::open_with_key_material(&state, material(6))
        .await
        .unwrap();
    assert!(matches!(
        Vault::open(&state, SecretString::new(SECRETS[3])).await,
        Err(StorageError::VaultModeMismatch)
    ));
    let dir = tempfile::tempdir().unwrap();
    let (_, state) = store(dir.path(), StorageProfile::Test).await;
    Vault::open(&state, SecretString::new(SECRETS[3]))
        .await
        .unwrap();
    assert!(matches!(
        Vault::open_with_key_material(&state, material(6)).await,
        Err(StorageError::VaultModeMismatch)
    ));
}

/// The one test that derives kdf 2 (m=64 MiB, t=3, p=4) several times; timed in the handoff.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::print_stderr)] // test-only timing line for the handoff (§5)
async fn kdf2_full_parameters_on_a_dev_passphrase_vault() {
    let start = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let (config, state) = store(dir.path(), StorageProfile::Dev).await;
    let vault = Vault::open(&state, SecretString::new(SECRETS[3]))
        .await
        .unwrap();
    vault
        .put_secret(&provider("brapi"), "token", SecretString::new(SECRETS[0]))
        .await
        .unwrap();
    drop(vault);
    let (key_id, kdf_id, salt, check_tag, _) = record(&config.sqlite_path);
    assert_eq!((key_id, kdf_id), (1, 2));
    // Record and registry agree: the check tag recomputes with Argon2id m=65536, t=3, p=4.
    let params = argon2::Params::new(65_536, 3, 4, Some(32)).unwrap();
    let mut root = [0u8; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(SECRETS[3].as_bytes(), &salt, &mut root)
        .unwrap();
    let mut info = b"sentinel/vault/v2/check".to_vec();
    info.extend_from_slice(&2u16.to_be_bytes());
    info.extend_from_slice(&1u32.to_be_bytes());
    info.extend_from_slice(&salt);
    assert_eq!(hkdf_expand32(&root, &info).to_vec(), check_tag);
    let vault = Vault::open(&state, SecretString::new(SECRETS[3]))
        .await
        .unwrap();
    assert_eq!(
        vault
            .get_secret(&provider("brapi"), "token")
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        SECRETS[0]
    );
    assert!(matches!(
        Vault::open(&state, SecretString::new("synthetic-wrong")).await,
        Err(StorageError::VaultWrongKey)
    ));
    eprintln!("KDF2_TEST_SECONDS={:.2}", start.elapsed().as_secs_f64());
}

#[tokio::test]
async fn change_passphrase_and_rotate_key_material() {
    for passphrase in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (config, state) = store(dir.path(), StorageProfile::Test).await;
        let vault = if passphrase {
            Vault::open(&state, SecretString::new("synthetic-old")).await
        } else {
            Vault::open_with_key_material(&state, material(1)).await
        }
        .unwrap();
        for (name, value) in [("a", SECRETS[0]), ("b", SECRETS[1])] {
            vault
                .put_secret(&provider("brapi"), name, SecretString::new(value))
                .await
                .unwrap();
        }
        let old = record(&config.sqlite_path);
        let stale = vault.clone();
        let rotated = if passphrase {
            vault
                .change_passphrase(SecretString::new("synthetic-new"))
                .await
        } else {
            vault.rotate_key_material(material(2)).await
        }
        .unwrap();
        let new = record(&config.sqlite_path);
        assert_eq!(new.0, old.0 + 1);
        assert_ne!(new.2, old.2, "new salt");
        assert_ne!(new.3, old.3, "new check tag");
        assert_eq!(new.4, 2, "seals = resealed rows");
        let reopened = if passphrase {
            Vault::open(&state, SecretString::new("synthetic-new")).await
        } else {
            Vault::open_with_key_material(&state, material(2)).await
        }
        .unwrap();
        for v in [&rotated, &reopened] {
            assert_eq!(
                v.get_secret(&provider("brapi"), "b")
                    .await
                    .unwrap()
                    .unwrap()
                    .expose_secret(),
                SECRETS[1]
            );
        }
        let wrong = if passphrase {
            Vault::open(&state, SecretString::new("synthetic-old")).await
        } else {
            Vault::open_with_key_material(&state, material(1)).await
        };
        assert!(matches!(wrong, Err(StorageError::VaultWrongKey)));
        assert_eq!(
            query_i64(
                &config.sqlite_path,
                &format!(
                    "SELECT count(*) FROM byok_vault_nonce WHERE key_id <> {}",
                    new.0
                )
            ),
            0
        );
        assert!(matches!(
            stale
                .put_secret(&provider("brapi"), "c", SecretString::new(SECRETS[2]))
                .await,
            Err(StorageError::VaultStale)
        ));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ledger_and_seal_budget() {
    let dir = tempfile::tempdir().unwrap();
    let (config, state) = store(dir.path(), StorageProfile::Test).await;
    let vault = Vault::open_with_key_material(&state, material(8))
        .await
        .unwrap();
    let seals_before = record(&config.sqlite_path).4;
    for i in 0..2_048 {
        vault
            .put_secret(
                &provider("fixture"),
                &format!("k{}", i % 16),
                SecretString::new(SECRETS[0]),
            )
            .await
            .unwrap();
    }
    assert_eq!(
        query_i64(
            &config.sqlite_path,
            "SELECT count(DISTINCT key_id || ':' || hex(nonce)) FROM byok_vault_nonce"
        ),
        2_048
    );
    assert_eq!(record(&config.sqlite_path).4 - seals_before, 2_048);

    exec(
        &config.sqlite_path,
        "UPDATE byok_vault_key SET seals = 4294967295",
    );
    vault
        .put_secret(&provider("fixture"), "last", SecretString::new(SECRETS[0]))
        .await
        .unwrap();
    assert_eq!(record(&config.sqlite_path).4, 4_294_967_296);
    assert!(matches!(
        vault
            .put_secret(&provider("fixture"), "over", SecretString::new(SECRETS[0]))
            .await,
        Err(StorageError::VaultKeyExhausted)
    ));
    let rows = query_i64(&config.sqlite_path, "SELECT count(*) FROM byok_vault");
    let rotated = vault.rotate_key_material(material(9)).await.unwrap();
    assert_eq!(record(&config.sqlite_path).4, rows);
    rotated
        .put_secret(&provider("fixture"), "over", SecretString::new(SECRETS[0]))
        .await
        .unwrap();
}

#[tokio::test]
async fn no_secret_in_any_error_or_report() {
    let dir = tempfile::tempdir().unwrap();
    let (config, state) = store(dir.path(), StorageProfile::Test).await;
    let vault = Vault::open(&state, SecretString::new(SECRETS[3]))
        .await
        .unwrap();
    vault
        .put_secret(&provider("brapi"), "token", SecretString::new(SECRETS[0]))
        .await
        .unwrap();
    let mut errors: Vec<StorageError> = vec![
        expect_err(Vault::open(&state, SecretString::new("synthetic-wrong")).await),
        expect_err(Vault::open_with_key_material(&state, material(1)).await),
    ];
    let stale = vault.clone();
    let vault = vault
        .change_passphrase(SecretString::new(SECRETS[1]))
        .await
        .unwrap();
    errors.push(expect_err(
        stale
            .put_secret(&provider("brapi"), "x", SecretString::new(SECRETS[2]))
            .await,
    ));
    exec(&config.sqlite_path, "UPDATE byok_vault_key SET kdf_id = 9");
    errors.push(expect_err(
        Vault::open(&state, SecretString::new(SECRETS[1])).await,
    ));
    exec(
        &config.sqlite_path,
        "UPDATE byok_vault_key SET kdf_id = 65520",
    );
    errors.extend([
        StorageError::VaultKdfDowngrade {
            record: 1,
            floor: 3,
        },
        StorageError::VaultNonceReuse,
        StorageError::VaultKeyExhausted,
        StorageError::VaultAuthentication,
        StorageError::ProfileMismatch {
            stored: "test".to_owned(),
            running: StorageProfile::Dev,
        },
        StorageError::ForeignDatabase("application_id"),
        StorageError::DamagedState("x".to_owned()),
        StorageError::StoreBusy,
        StorageError::RestoreFailed("x".to_owned()),
        StorageError::RestoreUnfinished("x".to_owned()),
        StorageError::ProfileRefused("x".to_owned()),
    ]);
    let report = vault.open_report().clone();
    let audit = vault.audit().await.unwrap();
    let mut texts: Vec<String> = errors
        .iter()
        .map(|error| format!("{error} {error:?}"))
        .collect();
    texts.push(format!("{report:?}"));
    texts.push(format!("{audit:?}"));
    texts.push(format!("{:?}", VaultOpenReport::default()));
    texts.push(format!("{:?}", VaultAudit::default()));
    for text in &texts {
        for secret in SECRETS.iter().chain(&["synthetic-wrong"]) {
            assert!(!text.contains(secret), "{text}");
        }
    }
}
