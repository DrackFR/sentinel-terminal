//! AES-256-GCM BYOK vault backed by local SQLite state (SPEC-0003, hardened by SPEC-0027
//! §4.4–§4.9: a versioned key record, a closed KDF registry with downgrade refusal,
//! HKDF-SHA256 subkeys and a key-check tag, a versioned length-prefixed AAD, a nonce
//! ledger with a per-key seal budget, and the atomic re-encryption of legacy entries).
//!
//! Unreadable entries are never a reason to reset: nothing here deletes a ciphertext
//! except [`Vault::delete_secret`] and [`Vault::purge_quarantine`], both user actions.

mod format;
mod hkdf;
mod kdf;
mod nonce;
mod upgrade;

use std::fmt;
use std::sync::Arc;

use aes_gcm::{aead::AeadInPlace, Aes256Gcm, KeyInit, Tag};
use jiff::Timestamp;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use sentinel_core::ProviderId;
use zeroize::{Zeroize, Zeroizing};

use self::format::{aad_v2, check_key_name, FORMAT_V1, FORMAT_V2};
use self::kdf::{
    check_record, default_kdf, derive_root, needs_upgrade, raised_floor, subkeys, tags_equal,
    Method, KDF_LEGACY,
};
use self::nonce::{Budget, NonceSource, OsNonce, Sealer};
use self::upgrade::{metadata, quarantine, read_rows, OldScheme, Outcome, Rekeyed, Row};
use crate::{StateStore, StorageError};

/// Owned secret bytes, wiped when dropped.
pub struct SecretBytes(Zeroizing<Vec<u8>>);

impl SecretBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn expose_secret(&self) -> &[u8] {
        self.0.as_slice()
    }
}

/// Owned UTF-8 secret, wiped when dropped.
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    pub fn expose_secret(&self) -> &str {
        self.0.as_str()
    }
}

impl From<SecretString> for SecretBytes {
    fn from(mut secret: SecretString) -> Self {
        Self::new(std::mem::take(&mut *secret.0).into_bytes())
    }
}

macro_rules! redact {
    ($secret:ty) => {
        impl fmt::Debug for $secret {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("[REDACTED]")
            }
        }

        impl fmt::Display for $secret {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(self, f)
            }
        }
    };
}

redact!(SecretBytes);
redact!(SecretString);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretMetadata {
    pub provider_id: ProviderId,
    pub key_name: String,
    pub updated_at: Timestamp,
}

/// What one unlock did to the stored entries (SPEC-0027 §4.7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultOpenReport {
    /// The kdf id the record was upgraded from, if this unlock rekeyed it.
    pub upgraded_from: Option<u16>,
    /// Entries resealed by that upgrade.
    pub resealed: usize,
    /// Entries moved to quarantine by that upgrade.
    pub quarantined: Vec<SecretMetadata>,
}

/// Every entry's readability (SPEC-0027 §4.9).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultAudit {
    pub readable: usize,
    /// Entries that do not authenticate under the active key; left in place.
    pub unreadable: Vec<SecretMetadata>,
    /// Entries in `byok_vault_quarantine`, kept until [`Vault::purge_quarantine`].
    pub quarantined: Vec<SecretMetadata>,
}

/// The unlocked subkey of the active record. The root key is never kept.
pub(crate) struct Keys {
    pub(crate) key_id: u32,
    pub(crate) aes: Zeroizing<[u8; 32]>,
}

#[derive(Clone)]
pub struct Vault {
    state: StateStore,
    method: Method,
    keys: Arc<Keys>,
    report: Arc<VaultOpenReport>,
    nonces: Arc<dyn NonceSource>,
}

/// The key record as stored.
struct Record {
    key_id: u32,
    kdf_id: u16,
    salt: [u8; 16],
    check_tag: Option<Vec<u8>>,
}

struct Snapshot {
    record: Option<Record>,
    floor: u16,
    rows: i64,
}

impl Vault {
    /// Unlocks with a passphrase (kdf 1, 2 or 65520), creating the key record on first
    /// use. A legacy (kdf 1) vault is re-encrypted atomically (§4.7).
    ///
    /// # Errors
    ///
    /// [`StorageError::VaultWrongKey`], [`StorageError::VaultModeMismatch`],
    /// [`StorageError::VaultKdfDowngrade`], [`StorageError::VaultFormatUnsupported`] and
    /// [`StorageError::InvalidData`] refuse with nothing written.
    pub async fn open(state: &StateStore, passphrase: SecretString) -> Result<Self, StorageError> {
        let secret: SecretBytes = passphrase.into();
        if secret.expose_secret().is_empty() {
            return Err(StorageError::InvalidInput(
                "vault passphrase must not be empty",
            ));
        }
        Self::unlock(state, Method::Passphrase, secret, Arc::new(OsNonce)).await
    }

    /// Unlocks with exactly 32 bytes of key material (kdf 1 or 3).
    ///
    /// # Errors
    ///
    /// As [`Self::open`]; [`StorageError::InvalidInput`] unless the material is 32 bytes.
    pub async fn open_with_key_material(
        state: &StateStore,
        material: SecretBytes,
    ) -> Result<Self, StorageError> {
        check_material(&material)?;
        Self::unlock(state, Method::Material, material, Arc::new(OsNonce)).await
    }

    pub(crate) async fn unlock(
        state: &StateStore,
        method: Method,
        secret: SecretBytes,
        nonces: Arc<dyn NonceSource>,
    ) -> Result<Self, StorageError> {
        let secret = Arc::new(secret);
        let profile = state.profile;
        // A concurrent rekey restarts the unlock once; a second change is `StoreBusy`.
        for _ in 0..2 {
            let snapshot = state.connection.run(read_snapshot).await?;
            let Some(record) = snapshot.record else {
                if snapshot.rows > 0 {
                    return Err(StorageError::InvalidData(
                        "vault entries without key record",
                    ));
                }
                if let Some(vault) =
                    Self::create(state, method, Arc::clone(&secret), Arc::clone(&nonces)).await?
                {
                    return Ok(vault);
                }
                continue;
            };
            check_record(record.kdf_id, snapshot.floor, profile, method)?;
            let (kdf_id, salt) = (record.kdf_id, record.salt);
            let input = Arc::clone(&secret);
            let root = tokio::task::spawn_blocking(move || {
                derive_root(kdf_id, input.expose_secret(), &salt)
            })
            .await??;
            if kdf_id == KDF_LEGACY {
                let root_copy = root.clone();
                state
                    .connection
                    .run(move |db| legacy_trial(db, &root_copy))
                    .await?;
                let old = OldScheme::Legacy(root);
                let target = default_kdf(method, profile);
                match upgrade::rekey(
                    state,
                    &old,
                    record.key_id,
                    target,
                    Arc::clone(&secret),
                    Arc::clone(&nonces),
                )
                .await?
                {
                    Outcome::Done(done) => {
                        return Ok(Self::from_rekey(
                            state,
                            method,
                            done,
                            Some(KDF_LEGACY),
                            nonces,
                        ))
                    }
                    Outcome::RecordChanged => continue,
                }
            }
            let derived = subkeys(&root, kdf_id, record.key_id, &salt)?;
            drop(root);
            let stored = record.check_tag.ok_or(StorageError::InvalidData(
                "vault key record without check tag",
            ))?;
            if !tags_equal(&derived.check, &stored) {
                return Err(StorageError::VaultWrongKey);
            }
            let keys = Arc::new(Keys {
                key_id: record.key_id,
                aes: derived.aes,
            });
            if let Some(target) = needs_upgrade(kdf_id, method, profile) {
                let old = OldScheme::V2(Arc::clone(&keys));
                match upgrade::rekey(
                    state,
                    &old,
                    record.key_id,
                    target,
                    Arc::clone(&secret),
                    Arc::clone(&nonces),
                )
                .await?
                {
                    Outcome::Done(done) => {
                        return Ok(Self::from_rekey(state, method, done, Some(kdf_id), nonces))
                    }
                    Outcome::RecordChanged => continue,
                }
            }
            return Ok(Self {
                state: state.clone(),
                method,
                keys,
                report: Arc::new(VaultOpenReport::default()),
                nonces,
            });
        }
        Err(StorageError::StoreBusy)
    }

    /// Rule 1: a new record with the default kdf. `None` if another handle created one
    /// (or wrote entries) meanwhile.
    async fn create(
        state: &StateStore,
        method: Method,
        secret: Arc<SecretBytes>,
        nonces: Arc<dyn NonceSource>,
    ) -> Result<Option<Self>, StorageError> {
        let kdf_id = default_kdf(method, state.profile);
        let salt = random::<16>()?;
        let derived = tokio::task::spawn_blocking(move || {
            let root = derive_root(kdf_id, secret.expose_secret(), &salt)?;
            subkeys(&root, kdf_id, 1, &salt)
        })
        .await??;
        let check_tag = *derived.check;
        let created = state
            .connection
            .run(move |db| {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let taken: bool = tx.query_row(
                    "SELECT (SELECT count(*) FROM byok_vault_key) + (SELECT count(*) FROM byok_vault) > 0",
                    [],
                    |row| row.get(0),
                )?;
                if taken {
                    return Ok(false);
                }
                tx.execute(
                    "INSERT INTO byok_vault_key (id, key_id, kdf_id, salt, check_tag, seals, created_at)
                     VALUES (1, 1, ?1, ?2, ?3, 0, ?4)",
                    params![kdf_id, salt.as_slice(), check_tag.as_slice(), Timestamp::now().to_string()],
                )?;
                let floor = read_floor(&tx)?;
                let raised = raised_floor(floor, kdf_id);
                if raised != floor {
                    write_floor(&tx, raised)?;
                }
                tx.commit()?;
                Ok(true)
            })
            .await?;
        Ok(created.then(|| Self {
            state: state.clone(),
            method,
            keys: Arc::new(Keys {
                key_id: 1,
                aes: derived.aes,
            }),
            report: Arc::new(VaultOpenReport::default()),
            nonces,
        }))
    }

    fn from_rekey(
        state: &StateStore,
        method: Method,
        done: Rekeyed,
        upgraded_from: Option<u16>,
        nonces: Arc<dyn NonceSource>,
    ) -> Self {
        Self {
            state: state.clone(),
            method,
            keys: done.keys,
            report: Arc::new(VaultOpenReport {
                upgraded_from,
                resealed: done.resealed,
                quarantined: done.quarantined,
            }),
            nonces,
        }
    }

    /// What the unlock that produced this handle did.
    #[must_use]
    pub fn open_report(&self) -> &VaultOpenReport {
        &self.report
    }

    /// Rekeys a passphrase vault under `new` (new salt, `key_id + 1`, the profile's
    /// passphrase kdf). The old passphrase stops working.
    ///
    /// # Errors
    ///
    /// [`StorageError::VaultModeMismatch`] for a key-material vault;
    /// [`StorageError::VaultStale`] if another handle rekeyed first.
    pub async fn change_passphrase(self, new: SecretString) -> Result<Vault, StorageError> {
        if self.method != Method::Passphrase {
            return Err(StorageError::VaultModeMismatch);
        }
        let secret: SecretBytes = new.into();
        if secret.expose_secret().is_empty() {
            return Err(StorageError::InvalidInput(
                "vault passphrase must not be empty",
            ));
        }
        self.rekey_with(secret).await
    }

    /// Rekeys a key-material vault under `new` (exactly 32 bytes, kdf 3).
    ///
    /// # Errors
    ///
    /// [`StorageError::VaultModeMismatch`] for a passphrase vault;
    /// [`StorageError::VaultStale`] if another handle rekeyed first.
    pub async fn rotate_key_material(self, new: SecretBytes) -> Result<Vault, StorageError> {
        if self.method != Method::Material {
            return Err(StorageError::VaultModeMismatch);
        }
        check_material(&new)?;
        self.rekey_with(new).await
    }

    async fn rekey_with(self, secret: SecretBytes) -> Result<Vault, StorageError> {
        let target = default_kdf(self.method, self.state.profile);
        let old = OldScheme::V2(Arc::clone(&self.keys));
        match upgrade::rekey(
            &self.state,
            &old,
            self.keys.key_id,
            target,
            Arc::new(secret),
            Arc::clone(&self.nonces),
        )
        .await?
        {
            Outcome::Done(done) => Ok(Self::from_rekey(
                &self.state,
                self.method,
                done,
                None,
                Arc::clone(&self.nonces),
            )),
            Outcome::RecordChanged => Err(StorageError::VaultStale),
        }
    }

    pub async fn put_secret(
        &self,
        provider_id: &ProviderId,
        key_name: &str,
        secret: SecretString,
    ) -> Result<(), StorageError> {
        check_key_name(key_name)?;
        let (provider_id, key_name) = entry(provider_id, key_name)?;
        let aad = aad_v2(self.keys.key_id, &provider_id, &key_name)?;
        let (keys, nonces) = (Arc::clone(&self.keys), Arc::clone(&self.nonces));
        self.state
            .connection
            .run(move |db| {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                ensure_current(&tx, &keys)?;
                let existing = row(&tx, &provider_id, &key_name)?;
                if let Some(existing) = existing {
                    if open_v2(&keys, &existing).is_none() {
                        quarantine(&tx, &existing, "authentication_failed")?;
                    }
                }
                let sealer = Sealer {
                    key: &keys.aes,
                    key_id: keys.key_id,
                    nonces: nonces.as_ref(),
                    budget: Budget::Record,
                };
                let sealed = sealer.seal(&tx, &aad, secret.expose_secret().as_bytes())?;
                tx.execute(
                    "INSERT INTO byok_vault (provider_id, key_name, nonce, ciphertext, updated_at, format, key_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (provider_id, key_name) DO UPDATE SET
                     nonce = excluded.nonce, ciphertext = excluded.ciphertext,
                     updated_at = excluded.updated_at, format = excluded.format, key_id = excluded.key_id",
                    params![
                        provider_id,
                        key_name,
                        sealed.nonce.as_slice(),
                        sealed.ciphertext,
                        Timestamp::now().to_string(),
                        FORMAT_V2,
                        keys.key_id
                    ],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// The entry's value; [`StorageError::VaultAuthentication`] for that entry alone when
    /// it does not authenticate under the active key (format, key id or tag).
    pub async fn get_secret(
        &self,
        provider_id: &ProviderId,
        key_name: &str,
    ) -> Result<Option<SecretString>, StorageError> {
        let (provider_id, key_name) = entry(provider_id, key_name)?;
        let keys = Arc::clone(&self.keys);
        self.state
            .connection
            .run(move |db| {
                let tx = db.transaction()?;
                ensure_current(&tx, &keys)?;
                let Some(row) = row(&tx, &provider_id, &key_name)? else {
                    return Ok(None);
                };
                drop(tx);
                let mut plaintext =
                    open_v2(&keys, &row).ok_or(StorageError::VaultAuthentication)?;
                let string =
                    String::from_utf8(std::mem::take(&mut *plaintext)).map_err(|error| {
                        error.into_bytes().zeroize();
                        StorageError::VaultAuthentication
                    })?;
                Ok(Some(SecretString::new(string)))
            })
            .await
    }

    pub async fn delete_secret(
        &self,
        provider_id: &ProviderId,
        key_name: &str,
    ) -> Result<(), StorageError> {
        let (provider_id, key_name) = entry(provider_id, key_name)?;
        let keys = Arc::clone(&self.keys);
        self.state
            .connection
            .run(move |db| {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                ensure_current(&tx, &keys)?;
                // The ledger keeps the deleted entry's nonce (§4.8 control 2).
                tx.execute(
                    "DELETE FROM byok_vault WHERE provider_id = ?1 AND key_name = ?2",
                    params![provider_id, key_name],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    pub async fn list_secret_metadata(&self) -> Result<Vec<SecretMetadata>, StorageError> {
        let keys = Arc::clone(&self.keys);
        self.state.connection.run(move |db| {
            let tx = db.transaction()?;
            ensure_current(&tx, &keys)?;
            let mut stmt = tx.prepare_cached(
                "SELECT provider_id, key_name, updated_at FROM byok_vault ORDER BY provider_id, key_name",
            )?;
            let mut metadata = Vec::new();
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                metadata.push(SecretMetadata {
                    provider_id: ProviderId::new(row.get::<_, String>(0)?)?,
                    key_name: row.get(1)?,
                    updated_at: row.get::<_, String>(2)?.parse()?,
                });
            }
            Ok(metadata)
        }).await
    }

    /// Lists readable, unreadable and quarantined entries. Changes nothing.
    pub async fn audit(&self) -> Result<VaultAudit, StorageError> {
        let keys = Arc::clone(&self.keys);
        self.state
            .connection
            .run(move |db| {
                let tx = db.transaction()?;
                ensure_current(&tx, &keys)?;
                let mut audit = VaultAudit::default();
                for row in read_rows(&tx)? {
                    let readable = open_v2(&keys, &row)
                        .is_some_and(|plaintext| std::str::from_utf8(&plaintext).is_ok());
                    if readable {
                        audit.readable += 1;
                    } else {
                        audit.unreadable.push(metadata(
                            &row.provider_id,
                            &row.key_name,
                            &row.updated_at,
                        )?);
                    }
                }
                let mut stmt = tx.prepare(
                    "SELECT provider_id, key_name, original_updated_at FROM byok_vault_quarantine
                     ORDER BY quarantined_at, provider_id, key_name",
                )?;
                let quarantined = stmt
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for (provider_id, key_name, updated_at) in quarantined {
                    audit
                        .quarantined
                        .push(metadata(&provider_id, &key_name, &updated_at)?);
                }
                Ok(audit)
            })
            .await
    }

    /// Permanently deletes every quarantined entry. User-initiated only: this crate never
    /// calls it. Returns the number of entries deleted.
    pub async fn purge_quarantine(&self) -> Result<usize, StorageError> {
        let keys = Arc::clone(&self.keys);
        self.state
            .connection
            .run(move |db| {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                ensure_current(&tx, &keys)?;
                let deleted = tx.execute("DELETE FROM byok_vault_quarantine", [])?;
                tx.commit()?;
                Ok(deleted)
            })
            .await
    }

    #[cfg(test)]
    pub(crate) fn with_nonces(mut self, nonces: Arc<dyn NonceSource>) -> Self {
        self.nonces = nonces;
        self
    }
}

fn check_material(material: &SecretBytes) -> Result<(), StorageError> {
    if material.expose_secret().len() != 32 {
        return Err(StorageError::InvalidInput(
            "vault key material must contain exactly 32 bytes",
        ));
    }
    Ok(())
}

/// The v1 name rule for reads and deletes (non-empty, no control characters): a legacy
/// entry with a name over 255 bytes stays readable and deletable after its upgrade.
/// `put_secret` adds the 255-byte limit ([`check_key_name`]).
fn entry(provider_id: &ProviderId, key_name: &str) -> Result<(String, String), StorageError> {
    if key_name.is_empty() || key_name.chars().any(char::is_control) {
        return Err(StorageError::InvalidInput("invalid vault key name"));
    }
    Ok((provider_id.as_str().to_owned(), key_name.to_owned()))
}

/// `VaultStale` unless the record still has this handle's key id.
fn ensure_current(db: &rusqlite::Connection, keys: &Keys) -> Result<(), StorageError> {
    let current: Option<i64> = db
        .query_row(
            "SELECT key_id FROM byok_vault_key WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if current != Some(i64::from(keys.key_id)) {
        return Err(StorageError::VaultStale);
    }
    Ok(())
}

fn row(
    db: &rusqlite::Connection,
    provider_id: &str,
    key_name: &str,
) -> Result<Option<Row>, StorageError> {
    Ok(db
        .query_row(
            "SELECT nonce, ciphertext, format, key_id, updated_at FROM byok_vault
             WHERE provider_id = ?1 AND key_name = ?2",
            params![provider_id, key_name],
            |row| {
                Ok(Row {
                    provider_id: provider_id.to_owned(),
                    key_name: key_name.to_owned(),
                    nonce: row.get(0)?,
                    ciphertext: row.get(1)?,
                    format: row.get(2)?,
                    key_id: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            },
        )
        .optional()?)
}

/// A v2 row under the active key, or `None`.
fn open_v2(keys: &Keys, row: &Row) -> Option<Zeroizing<Vec<u8>>> {
    if row.format != i64::from(FORMAT_V2) || row.key_id != i64::from(keys.key_id) {
        return None;
    }
    let aad = aad_v2(keys.key_id, &row.provider_id, &row.key_name).ok()?;
    decrypt(&keys.aes, &row.nonce, &row.ciphertext, &aad)
}

/// AES-256-GCM open of `ciphertext ‖ tag`; `None` on any failure.
pub(crate) fn decrypt(
    key: &[u8; 32],
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Option<Zeroizing<Vec<u8>>> {
    let nonce: [u8; 12] = nonce.try_into().ok()?;
    let tag_offset = ciphertext.len().checked_sub(16)?;
    let tag: [u8; 16] = ciphertext[tag_offset..].try_into().ok()?;
    let mut plaintext = Zeroizing::new(ciphertext[..tag_offset].to_vec());
    Aes256Gcm::new(key.into())
        .decrypt_in_place_detached(&nonce.into(), aad, &mut plaintext, &Tag::from(tag))
        .ok()?;
    Some(plaintext)
}

fn read_snapshot(db: &mut crate::state::StateDb) -> Result<Snapshot, StorageError> {
    let tx = db.transaction()?;
    let record = tx
        .query_row(
            "SELECT key_id, kdf_id, salt, check_tag FROM byok_vault_key WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Option<Vec<u8>>>(3)?,
                ))
            },
        )
        .optional()?;
    let record = match record {
        None => None,
        Some((key_id, kdf_id, salt, check_tag)) => Some(Record {
            key_id: u32::try_from(key_id)
                .map_err(|_| StorageError::InvalidData("invalid vault key id"))?,
            kdf_id: u16::try_from(kdf_id)
                .map_err(|_| StorageError::InvalidData("invalid vault kdf id"))?,
            salt: salt
                .try_into()
                .map_err(|_| StorageError::InvalidData("invalid vault salt length"))?,
            check_tag,
        }),
    };
    let floor = read_floor(&tx)?;
    let rows = tx.query_row("SELECT count(*) FROM byok_vault", [], |row| row.get(0))?;
    Ok(Snapshot {
        record,
        floor,
        rows,
    })
}

/// Rule 6, kdf 1: refuse rows newer than the record, then `VaultWrongKey` when at least
/// one row exists and every row fails the legacy scheme. Reads only.
fn legacy_trial(db: &mut crate::state::StateDb, root: &[u8; 32]) -> Result<(), StorageError> {
    let tx = db.transaction()?;
    let rows = read_rows(&tx)?;
    if rows.iter().any(|row| row.format != i64::from(FORMAT_V1)) {
        return Err(StorageError::InvalidData(
            "vault rows are newer than the key record",
        ));
    }
    let any_opens = rows.iter().any(|row| {
        decrypt(
            root,
            &row.nonce,
            &row.ciphertext,
            &format::aad_v1(&row.provider_id, &row.key_name),
        )
        .is_some()
    });
    if !rows.is_empty() && !any_opens {
        return Err(StorageError::VaultWrongKey);
    }
    Ok(())
}

/// `vault.kdf_floor`, 0 when absent.
pub(crate) fn read_floor(db: &rusqlite::Connection) -> Result<u16, StorageError> {
    let value: Option<String> = db
        .query_row(
            "SELECT value FROM storage_meta WHERE key = 'vault.kdf_floor'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    value.map_or(Ok(0), |value| {
        value
            .parse()
            .map_err(|_| StorageError::InvalidData("invalid vault.kdf_floor"))
    })
}

pub(crate) fn write_floor(db: &rusqlite::Connection, floor: u16) -> Result<(), StorageError> {
    db.execute(
        "INSERT INTO storage_meta (key, value) VALUES ('vault.kdf_floor', ?1)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [floor.to_string()],
    )?;
    Ok(())
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N], StorageError> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| StorageError::Randomness)?;
    Ok(bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::nonce::tests::StuckNonce;
    use super::*;
    use crate::StorageConfig;

    /// A rekey whose nonce source is stuck rolls back: the record and every value stay.
    #[tokio::test(flavor = "multi_thread")]
    async fn stuck_nonce_during_a_rekey_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateStore::open(&StorageConfig::for_test(dir.path()))
            .await
            .unwrap();
        let vault = Vault::open_with_key_material(&state, SecretBytes::new(vec![4; 32]))
            .await
            .unwrap();
        let provider = ProviderId::new("brapi").unwrap();
        for name in ["a", "b", "c"] {
            vault
                .put_secret(
                    &provider,
                    name,
                    SecretString::new(format!("synthetic-{name}")),
                )
                .await
                .unwrap();
        }
        let record = |state: &StateStore| {
            let state = state.clone();
            async move {
                state
                    .connection
                    .run(|db| {
                        Ok(db.query_row(
                            "SELECT key_id, salt, check_tag FROM byok_vault_key",
                            [],
                            |row| {
                                Ok((
                                    row.get::<_, i64>(0)?,
                                    row.get::<_, Vec<u8>>(1)?,
                                    row.get::<_, Vec<u8>>(2)?,
                                ))
                            },
                        )?)
                    })
                    .await
                    .unwrap()
            }
        };
        let before = record(&state).await;
        let stuck = Arc::new(StuckNonce::new([9; 12]));
        let result = vault
            .clone()
            .with_nonces(stuck.clone())
            .rotate_key_material(SecretBytes::new(vec![5; 32]))
            .await;
        assert!(matches!(result, Err(StorageError::VaultNonceReuse)));
        assert_eq!(
            stuck.draws(),
            1 + nonce::MAX_DRAWS,
            "first row sealed, second refused"
        );
        assert_eq!(record(&state).await, before);
        for name in ["a", "b", "c"] {
            let value = vault.get_secret(&provider, name).await.unwrap().unwrap();
            assert_eq!(value.expose_secret(), format!("synthetic-{name}"));
        }
    }
}
