//! The one rekey routine (SPEC-0027 §4.7): the legacy upgrade, the KDF upgrade of §4.4
//! rule 7, `change_passphrase` and `rotate_key_material`.
//!
//! Amendment A2.5: the KDF runs before `BEGIN IMMEDIATE`; the transaction holds only the
//! reseal and key-record writes (SPEC-0003 A3 rule W5).

use std::sync::Arc;

use jiff::Timestamp;
use rusqlite::{params, TransactionBehavior};
use zeroize::Zeroizing;

use super::format::{aad_v1, aad_v2, FORMAT_V1, FORMAT_V2};
use super::kdf::{derive_root, raised_floor, subkeys};
use super::nonce::{Budget, NonceSource, Sealer};
use super::{decrypt, random, read_floor, write_floor, Keys, SecretBytes, SecretMetadata};
use crate::{StateStore, StorageError};

/// The scheme the current rows are sealed under.
pub(crate) enum OldScheme {
    /// Format 1: the kdf-1 root key directly, AAD `"provider:key"`.
    Legacy(Zeroizing<[u8; 32]>),
    /// Format 2 under the active record's AES subkey.
    V2(Arc<Keys>),
}

impl OldScheme {
    /// Opens one row; `None` when it does not authenticate under this scheme.
    fn open(&self, row: &Row) -> Option<Zeroizing<Vec<u8>>> {
        match self {
            Self::Legacy(root) => (row.format == i64::from(FORMAT_V1))
                .then(|| {
                    decrypt(
                        root,
                        &row.nonce,
                        &row.ciphertext,
                        &aad_v1(&row.provider_id, &row.key_name),
                    )
                })
                .flatten(),
            Self::V2(keys) => {
                if row.format != i64::from(FORMAT_V2) || row.key_id != i64::from(keys.key_id) {
                    return None;
                }
                let aad = aad_v2(keys.key_id, &row.provider_id, &row.key_name).ok()?;
                decrypt(&keys.aes, &row.nonce, &row.ciphertext, &aad)
            }
        }
    }
}

/// One `byok_vault` row, byte for byte.
pub(crate) struct Row {
    pub(crate) provider_id: String,
    pub(crate) key_name: String,
    pub(crate) nonce: Vec<u8>,
    pub(crate) ciphertext: Vec<u8>,
    pub(crate) format: i64,
    pub(crate) key_id: i64,
    pub(crate) updated_at: String,
}

pub(crate) fn read_rows(db: &rusqlite::Connection) -> Result<Vec<Row>, StorageError> {
    let mut stmt = db.prepare(
        "SELECT provider_id, key_name, nonce, ciphertext, format, key_id, updated_at
         FROM byok_vault ORDER BY provider_id, key_name",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(Row {
                provider_id: row.get(0)?,
                key_name: row.get(1)?,
                nonce: row.get(2)?,
                ciphertext: row.get(3)?,
                format: row.get(4)?,
                key_id: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Moves one row byte for byte into `byok_vault_quarantine`; it is never deleted.
pub(crate) fn quarantine(
    tx: &rusqlite::Transaction<'_>,
    row: &Row,
    reason: &str,
) -> Result<SecretMetadata, StorageError> {
    tx.execute(
        "INSERT INTO byok_vault_quarantine (provider_id, key_name, format, key_id, nonce,
             ciphertext, original_updated_at, quarantined_at, reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            row.provider_id,
            row.key_name,
            row.format,
            row.key_id,
            row.nonce,
            row.ciphertext,
            row.updated_at,
            Timestamp::now().to_string(),
            reason
        ],
    )?;
    tx.execute(
        "DELETE FROM byok_vault WHERE provider_id = ?1 AND key_name = ?2",
        params![row.provider_id, row.key_name],
    )?;
    metadata(&row.provider_id, &row.key_name, &row.updated_at)
}

pub(crate) fn metadata(
    provider_id: &str,
    key_name: &str,
    updated_at: &str,
) -> Result<SecretMetadata, StorageError> {
    Ok(SecretMetadata {
        provider_id: sentinel_core::ProviderId::new(provider_id)?,
        key_name: key_name.to_owned(),
        updated_at: updated_at.parse()?,
    })
}

/// What a finished rekey produced.
pub(crate) struct Rekeyed {
    pub(crate) keys: Arc<Keys>,
    pub(crate) resealed: usize,
    pub(crate) quarantined: Vec<SecretMetadata>,
}

/// The rekey outcome: done, or the record changed under it (the caller decides).
pub(crate) enum Outcome {
    Done(Rekeyed),
    RecordChanged,
}

enum TxOutcome {
    Done(usize, Vec<SecretMetadata>),
    Changed,
}

/// Reseals every row under a new record (`key_id + 1`, a new salt, `target` kdf), in one
/// `BEGIN IMMEDIATE` transaction after the derivation. A row that does not open is moved
/// to quarantine. Any error, including a nonce failure, rolls everything back.
pub(crate) async fn rekey(
    state: &StateStore,
    old: &OldScheme,
    old_key_id: u32,
    target: u16,
    secret: Arc<SecretBytes>,
    nonces: Arc<dyn NonceSource>,
) -> Result<Outcome, StorageError> {
    // Step 0, before the transaction: new salt, new id and the derivation.
    let new_key_id = old_key_id
        .checked_add(1)
        .ok_or(StorageError::InvalidData("vault key id exhausted"))?;
    let salt = random::<16>()?;
    let derived = tokio::task::spawn_blocking(move || {
        let root = derive_root(target, secret.expose_secret(), &salt)?;
        subkeys(&root, target, new_key_id, &salt)
    })
    .await??;
    let check_tag = *derived.check;
    let keys = Arc::new(Keys {
        key_id: new_key_id,
        aes: derived.aes,
    });
    let old_rows = match old {
        OldScheme::Legacy(root) => OldScheme::Legacy(root.clone()),
        OldScheme::V2(keys) => OldScheme::V2(Arc::clone(keys)),
    };
    let new_keys = Arc::clone(&keys);
    let outcome = state
        .connection
        .run(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Step 1.
            let current: i64 = tx.query_row(
                "SELECT key_id FROM byok_vault_key WHERE id = 1",
                [],
                |row| row.get(0),
            )?;
            if current != i64::from(old_key_id) {
                return Ok(TxOutcome::Changed);
            }
            // Step 2.
            let sealer = Sealer {
                key: &new_keys.aes,
                key_id: new_key_id,
                nonces: nonces.as_ref(),
                budget: Budget::Rekey,
            };
            let (mut resealed, mut quarantined) = (0usize, Vec::new());
            for row in read_rows(&tx)? {
                let Some(plaintext) = old_rows.open(&row) else {
                    quarantined.push(quarantine(&tx, &row, "authentication_failed")?);
                    continue;
                };
                if std::str::from_utf8(&plaintext).is_err() {
                    quarantined.push(quarantine(&tx, &row, "invalid_utf8")?);
                    continue;
                }
                let aad = aad_v2(new_key_id, &row.provider_id, &row.key_name)?;
                // A fresh nonce per row: `seal` draws its own.
                let sealed = sealer.seal(&tx, &aad, &plaintext)?;
                tx.execute(
                    "UPDATE byok_vault SET nonce = ?1, ciphertext = ?2, format = ?3, key_id = ?4
                     WHERE provider_id = ?5 AND key_name = ?6",
                    params![
                        sealed.nonce.as_slice(),
                        sealed.ciphertext,
                        FORMAT_V2,
                        new_key_id,
                        row.provider_id,
                        row.key_name
                    ],
                )?;
                resealed += 1;
            }
            // Step 3.
            tx.execute(
                "UPDATE byok_vault_key SET key_id = ?1, kdf_id = ?2, salt = ?3, check_tag = ?4,
                     seals = ?5, created_at = ?6 WHERE id = 1",
                params![
                    new_key_id,
                    target,
                    salt.as_slice(),
                    check_tag.as_slice(),
                    i64::try_from(resealed)
                        .map_err(|_| StorageError::InvalidData("too many vault rows"))?,
                    Timestamp::now().to_string()
                ],
            )?;
            tx.execute(
                "DELETE FROM byok_vault_nonce WHERE key_id <> ?1",
                [new_key_id],
            )?;
            let floor = read_floor(&tx)?;
            let raised = raised_floor(floor, target);
            if raised != floor {
                write_floor(&tx, raised)?;
            }
            // Step 4.
            tx.commit()?;
            Ok(TxOutcome::Done(resealed, quarantined))
        })
        .await?;
    Ok(match outcome {
        TxOutcome::Changed => Outcome::RecordChanged,
        TxOutcome::Done(resealed, quarantined) => Outcome::Done(Rekeyed {
            keys,
            resealed,
            quarantined,
        }),
    })
}
