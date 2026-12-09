//! SPEC-0027 §4.7 / §7 "Legacy migration". The v1 fixture is built here with `argon2` and
//! `aes_gcm` directly; no v1 code is used. Synthetic secrets only.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::Path;

use aes_gcm::{aead::AeadInPlace, Aes256Gcm, KeyInit};
use common::{hex, latest_migration, read_only, spec_0003_db, vault_hash};
use rusqlite::params;
use sentinel_core::ProviderId;
use sentinel_storage::{
    SecretBytes, SecretString, StateStore, StorageConfig, StorageError, StorageProfile, Vault,
};
use sha2::{Digest, Sha256};

const SALT: [u8; 16] = [0x11; 16];
const MATERIAL: [u8; 32] = [0x42; 32];
const PASSPHRASE: &str = "legacy passphrase";
const ENTRIES: [(&str, &str, &str); 4] = [
    ("brapi", "token", "synthetic-token-1"),
    ("fred", "api_key", "synthetic-fred-2"),
    ("eodhd", "key", "synthetic-é-3"),
    ("tiingo", "token", "synthetic-tiingo-4"),
];

#[derive(Clone, Copy, PartialEq)]
enum Variant {
    /// `0x42`×32 under a `Dev` profile.
    Material,
    /// `"legacy passphrase"` under a `Test` profile.
    Passphrase,
}

impl Variant {
    fn profile(self) -> StorageProfile {
        match self {
            Self::Material => StorageProfile::Dev,
            Self::Passphrase => StorageProfile::Test,
        }
    }

    fn secret(self) -> &'static [u8] {
        match self {
            Self::Material => &MATERIAL,
            Self::Passphrase => PASSPHRASE.as_bytes(),
        }
    }

    async fn open(self, state: &StateStore) -> Result<Vault, StorageError> {
        match self {
            Self::Material => {
                Vault::open_with_key_material(state, SecretBytes::new(MATERIAL.to_vec())).await
            }
            Self::Passphrase => Vault::open(state, SecretString::new(PASSPHRASE)).await,
        }
    }

    async fn open_wrong(self, state: &StateStore) -> Result<Vault, StorageError> {
        match self {
            Self::Material => {
                Vault::open_with_key_material(state, SecretBytes::new(vec![0x43; 32])).await
            }
            Self::Passphrase => Vault::open(state, SecretString::new("synthetic-wrong")).await,
        }
    }
}

/// Builds the SPEC-0003 v1 vault: Argon2id (19456, 2, 1) over the secret and the salt,
/// AES-256-GCM with the AAD `"provider:key"`, and one flipped ciphertext byte (tiingo).
/// Returns the tiingo row as stored.
fn legacy_fixture(
    path: &Path,
    variant: Variant,
    entries: &[(&str, &str, &str)],
) -> (Vec<u8>, Vec<u8>) {
    let db = spec_0003_db(path);
    db.execute(
        "INSERT INTO byok_vault_kdf (id, salt) VALUES (1, ?1)",
        [SALT.as_slice()],
    )
    .unwrap();
    let params_v1 = argon2::Params::new(19_456, 2, 1, Some(32)).unwrap();
    let mut key = [0u8; 32];
    argon2::Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        params_v1,
    )
    .hash_password_into(variant.secret(), &SALT, &mut key)
    .unwrap();
    let cipher = Aes256Gcm::new((&key).into());
    let mut tiingo = (Vec::new(), Vec::new());
    for (i, (provider, name, value)) in entries.iter().enumerate() {
        let nonce = [u8::try_from(i).unwrap() + 1; 12];
        let mut ciphertext = value.as_bytes().to_vec();
        let tag = cipher
            .encrypt_in_place_detached(
                (&nonce).into(),
                format!("{provider}:{name}").as_bytes(),
                &mut ciphertext,
            )
            .unwrap();
        ciphertext.extend_from_slice(&tag);
        if *provider == "tiingo" {
            ciphertext[0] ^= 0x01;
            tiingo = (nonce.to_vec(), ciphertext.clone());
        }
        db.execute(
            "INSERT INTO byok_vault (provider_id, key_name, nonce, ciphertext, updated_at)
             VALUES (?1, ?2, ?3, ?4, '2026-01-02T03:04:05Z')",
            params![provider, name, nonce.as_slice(), ciphertext],
        )
        .unwrap();
    }
    tiingo
}

fn one<T: rusqlite::types::FromSql>(path: &Path, sql: &str) -> T {
    read_only(path)
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn floor(path: &Path) -> Option<String> {
    read_only(path)
        .query_row(
            "SELECT value FROM storage_meta WHERE key = 'vault.kdf_floor'",
            [],
            |row| row.get(0),
        )
        .ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn legacy_vault_migrates_and_upgrades_at_first_unlock() {
    for variant in [Variant::Material, Variant::Passphrase] {
        let dir = tempfile::tempdir().unwrap();
        let config = StorageConfig::for_profile(variant.profile(), dir.path());
        let path = config.sqlite_path.clone();
        let tiingo = legacy_fixture(&path, variant, &ENTRIES);
        let state = StateStore::open(&config).await.unwrap();

        // After the open: migrated schema, pre-migration copy, legacy record and ledger.
        let latest = latest_migration();
        assert_eq!(one::<u32>(&path, "PRAGMA user_version"), latest);
        let copies: Vec<_> = fs::read_dir(dir.path().join("backups"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("pre-migration-")
            })
            .collect();
        assert_eq!(copies.len(), 1);
        let copy = copies[0].join("state.sqlite3");
        let manifest = fs::read_to_string(copies[0].join("pre-migration.manifest")).unwrap();
        assert!(manifest.contains("from_user_version=1\n"), "{manifest}");
        assert!(
            manifest.contains(&format!("to_user_version={latest}\n")),
            "{manifest}"
        );
        let sha = hex(&Sha256::digest(fs::read(&copy).unwrap()));
        assert!(manifest.contains(&format!("sha256={sha}\n")), "{manifest}");
        assert!(manifest.contains("created_at="), "{manifest}");
        assert_eq!(
            one::<i64>(
                &path,
                "SELECT count(*) FROM sqlite_master WHERE name = 'byok_vault_kdf'"
            ),
            0
        );
        assert_eq!(one::<i64>(&path, "SELECT kdf_id FROM byok_vault_key"), 1);
        assert_eq!(
            one::<Vec<u8>>(&path, "SELECT salt FROM byok_vault_key"),
            SALT
        );
        assert_eq!(
            one::<i64>(
                &path,
                "SELECT count(*) FROM byok_vault_nonce WHERE key_id = 1"
            ),
            4
        );

        // First unlock: upgrade, three entries resealed, tiingo quarantined.
        let vault = variant.open(&state).await.unwrap();
        for (provider, name, value) in &ENTRIES[..3] {
            let got = vault
                .get_secret(&ProviderId::new(*provider).unwrap(), name)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(got.expose_secret(), *value);
        }
        let moved: (Vec<u8>, Vec<u8>, String, i64, i64) = read_only(&path)
            .query_row(
                "SELECT nonce, ciphertext, reason, format, key_id FROM byok_vault_quarantine
                 WHERE provider_id = 'tiingo' AND key_name = 'token'",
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
            .unwrap();
        assert_eq!((moved.0, moved.1), tiingo, "byte-identical");
        assert_eq!(moved.2, "authentication_failed");
        assert_eq!((moved.3, moved.4), (1, 1));
        assert_eq!(
            one::<i64>(
                &path,
                "SELECT count(*) FROM byok_vault WHERE format = 2 AND key_id = 2"
            ),
            3
        );
        assert_eq!(one::<i64>(&path, "SELECT count(*) FROM byok_vault"), 3);
        let (kdf, expected_floor) = match variant {
            Variant::Material => (3, Some("3".to_owned())),
            Variant::Passphrase => (65_520, None),
        };
        assert_eq!(one::<i64>(&path, "SELECT kdf_id FROM byok_vault_key"), kdf);
        assert_eq!(floor(&path), expected_floor);
        assert_eq!(
            one::<i64>(&path, "SELECT count(*) FROM byok_vault_nonce"),
            3
        );
        assert_eq!(
            one::<i64>(
                &path,
                "SELECT count(*) FROM byok_vault_nonce WHERE key_id = 2"
            ),
            3
        );
        assert_eq!(one::<i64>(&path, "SELECT seals FROM byok_vault_key"), 3);
        let report = vault.open_report();
        assert_eq!(report.upgraded_from, Some(1));
        assert_eq!(report.resealed, 3);
        assert_eq!(report.quarantined.len(), 1);
        assert_eq!(report.quarantined[0].key_name, "token");
        assert_eq!(report.quarantined[0].provider_id.as_str(), "tiingo");

        // A second open does not rekey.
        drop(vault);
        let again = variant.open(&state).await.unwrap();
        assert_eq!(one::<i64>(&path, "SELECT key_id FROM byok_vault_key"), 2);
        assert_eq!(again.open_report().upgraded_from, None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn legacy_vault_with_the_wrong_secret_is_untouched() {
    for variant in [Variant::Material, Variant::Passphrase] {
        let dir = tempfile::tempdir().unwrap();
        let config = StorageConfig::for_profile(variant.profile(), dir.path());
        let path = config.sqlite_path.clone();
        legacy_fixture(&path, variant, &ENTRIES);
        let state = StateStore::open(&config).await.unwrap();
        let before = vault_hash(&path);
        assert!(matches!(
            variant.open_wrong(&state).await,
            Err(StorageError::VaultWrongKey)
        ));
        assert_eq!(one::<i64>(&path, "SELECT kdf_id FROM byok_vault_key"), 1);
        assert_eq!(
            one::<i64>(&path, "SELECT count(*) FROM byok_vault WHERE format <> 1"),
            0
        );
        assert_eq!(
            one::<i64>(&path, "SELECT count(*) FROM byok_vault_quarantine"),
            0
        );
        assert_eq!(vault_hash(&path), before);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_legacy_vault_upgrades_directly() {
    for variant in [Variant::Material, Variant::Passphrase] {
        let dir = tempfile::tempdir().unwrap();
        let config = StorageConfig::for_profile(variant.profile(), dir.path());
        let path = config.sqlite_path.clone();
        legacy_fixture(&path, variant, &[]);
        let state = StateStore::open(&config).await.unwrap();
        let vault = variant.open(&state).await.unwrap();
        assert_eq!(vault.open_report().upgraded_from, Some(1));
        let (kdf, tag): (i64, Option<Vec<u8>>) = read_only(&path)
            .query_row("SELECT kdf_id, check_tag FROM byok_vault_key", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        let expected = if variant == Variant::Material {
            3
        } else {
            65_520
        };
        assert_eq!(kdf, expected);
        assert_eq!(tag.map(|tag| tag.len()), Some(32));
    }
}

/// Review VAULT-1: a v1 entry whose name is over the 255-byte `put_secret` limit stays
/// readable and deletable after the upgrade.
#[tokio::test(flavor = "multi_thread")]
async fn legacy_entry_with_a_long_name_stays_readable_and_deletable() {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_profile(StorageProfile::Dev, dir.path());
    let long = "n".repeat(300);
    legacy_fixture(
        &config.sqlite_path,
        Variant::Material,
        &[("brapi", long.as_str(), "synthetic-long-name-1")],
    );
    let state = StateStore::open(&config).await.unwrap();
    let vault = Variant::Material.open(&state).await.unwrap();
    assert_eq!(vault.open_report().resealed, 1);
    let provider = ProviderId::new("brapi").unwrap();
    let value = vault.get_secret(&provider, &long).await.unwrap().unwrap();
    assert_eq!(value.expose_secret(), "synthetic-long-name-1");
    vault.delete_secret(&provider, &long).await.unwrap();
    assert!(vault.get_secret(&provider, &long).await.unwrap().is_none());
    assert_eq!(
        one::<i64>(&config.sqlite_path, "SELECT count(*) FROM byok_vault"),
        0
    );
    // New entries keep the 255-byte limit.
    assert!(matches!(
        vault
            .put_secret(&provider, &long, SecretString::new("synthetic-x"))
            .await,
        Err(StorageError::InvalidInput(_))
    ));
}
