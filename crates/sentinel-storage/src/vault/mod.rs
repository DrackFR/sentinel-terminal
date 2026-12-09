//! AES-256-GCM BYOK vault backed by local SQLite state.

use std::fmt;
use std::sync::Arc;

use aes_gcm::{aead::AeadInPlace, Aes256Gcm, KeyInit, Tag};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use jiff::Timestamp;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use sentinel_core::ProviderId;
use zeroize::{Zeroize, Zeroizing};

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

#[derive(Clone)]
pub struct Vault {
    state: StateStore,
    master_key: Arc<Zeroizing<[u8; 32]>>,
}

impl Vault {
    /// Derives a master key from the passphrase and this vault's persisted salt.
    pub async fn open(state: &StateStore, passphrase: SecretString) -> Result<Self, StorageError> {
        Self::derive(state, passphrase.into()).await
    }

    /// Derives a master key from 32 bytes of injected material and the vault salt.
    pub async fn open_with_key_material(
        state: &StateStore,
        material: SecretBytes,
    ) -> Result<Self, StorageError> {
        if material.expose_secret().len() != 32 {
            return Err(StorageError::InvalidInput(
                "vault key material must contain exactly 32 bytes",
            ));
        }
        Self::derive(state, material).await
    }

    async fn derive(state: &StateStore, material: SecretBytes) -> Result<Self, StorageError> {
        if material.expose_secret().is_empty() {
            return Err(StorageError::InvalidInput(
                "vault passphrase must not be empty",
            ));
        }
        let salt = state.connection.run(kdf_salt).await?;
        let master_key = tokio::task::spawn_blocking(move || {
            // Keep the v1 parameters stable so existing vaults can be unlocked.
            let params =
                Params::new(19 * 1024, 2, 1, Some(32)).map_err(|_| StorageError::KeyDerivation)?;
            let mut memory = Zeroizing::new(vec![Block::default(); params.block_count()]);
            let kdf = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
            let mut key = Zeroizing::new([0; 32]);
            kdf.hash_password_into_with_memory(
                material.expose_secret(),
                &salt,
                &mut *key,
                &mut *memory,
            )
            .map_err(|_| StorageError::KeyDerivation)?;
            Ok::<_, StorageError>(Arc::new(key))
        })
        .await??;
        Ok(Self {
            state: state.clone(),
            master_key,
        })
    }

    pub async fn put_secret(
        &self,
        provider_id: &ProviderId,
        key_name: &str,
        secret: SecretString,
    ) -> Result<(), StorageError> {
        let (provider_id, key_name) = entry(provider_id, key_name)?;
        let key = Arc::clone(&self.master_key);
        self.state.connection.run(move |db| {
            let nonce = random::<12>()?;
            let cipher = Aes256Gcm::new((&**key).into());
            let aad = format!("{provider_id}:{key_name}");
            let plaintext = secret.expose_secret().as_bytes();
            let mut ciphertext = Zeroizing::new(Vec::with_capacity(plaintext.len() + 16));
            ciphertext.extend_from_slice(plaintext);
            let tag = cipher.encrypt_in_place_detached(&nonce.into(), aad.as_bytes(), &mut ciphertext)
                .map_err(|_| StorageError::VaultEncryption)?;
            ciphertext.extend_from_slice(&tag);
            db.execute(
                "INSERT INTO byok_vault (provider_id, key_name, nonce, ciphertext, updated_at)
                 VALUES (?, ?, ?, ?, ?) ON CONFLICT (provider_id, key_name) DO UPDATE SET
                 nonce = excluded.nonce, ciphertext = excluded.ciphertext, updated_at = excluded.updated_at",
                params![provider_id, key_name, nonce.as_slice(), ciphertext.as_slice(), Timestamp::now().to_string()],
            )?;
            Ok(())
        }).await
    }

    pub async fn get_secret(
        &self,
        provider_id: &ProviderId,
        key_name: &str,
    ) -> Result<Option<SecretString>, StorageError> {
        let (provider_id, key_name) = entry(provider_id, key_name)?;
        let key = Arc::clone(&self.master_key);
        self.state
            .connection
            .run(move |db| {
                let record: Option<(Vec<u8>, Vec<u8>)> = db.query_row(
                "SELECT nonce, ciphertext FROM byok_vault WHERE provider_id = ? AND key_name = ?",
                params![provider_id, key_name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional()?;
                let Some((nonce, ciphertext)) = record else {
                    return Ok(None);
                };
                let nonce: [u8; 12] = nonce
                    .try_into()
                    .map_err(|_| StorageError::VaultAuthentication)?;
                let mut plaintext = Zeroizing::new(ciphertext);
                let tag_offset = plaintext
                    .len()
                    .checked_sub(16)
                    .ok_or(StorageError::VaultAuthentication)?;
                let tag: [u8; 16] = plaintext[tag_offset..]
                    .try_into()
                    .map_err(|_| StorageError::VaultAuthentication)?;
                plaintext.truncate(tag_offset);
                let aad = format!("{provider_id}:{key_name}");
                let cipher = Aes256Gcm::new((&**key).into());
                cipher
                    .decrypt_in_place_detached(
                        &nonce.into(),
                        aad.as_bytes(),
                        &mut plaintext,
                        &Tag::from(tag),
                    )
                    .map_err(|_| StorageError::VaultAuthentication)?;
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
        self.state
            .connection
            .run(move |db| {
                db.execute(
                    "DELETE FROM byok_vault WHERE provider_id = ? AND key_name = ?",
                    params![provider_id, key_name],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn list_secret_metadata(&self) -> Result<Vec<SecretMetadata>, StorageError> {
        self.state.connection.run(move |db| {
            let mut stmt = db.prepare_cached(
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
}

fn entry(provider_id: &ProviderId, key_name: &str) -> Result<(String, String), StorageError> {
    if key_name.is_empty() || key_name.chars().any(char::is_control) {
        return Err(StorageError::InvalidInput("invalid vault key name"));
    }
    // A canonical provider ID cannot contain the AAD separator.
    Ok((provider_id.as_str().to_owned(), key_name.to_owned()))
}

fn kdf_salt(db: &mut crate::state::StateDb) -> Result<[u8; 16], StorageError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing: Option<Vec<u8>> = tx
        .query_row("SELECT salt FROM byok_vault_key WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()?;
    let salt = match existing {
        Some(salt) => salt
            .try_into()
            .map_err(|_| StorageError::InvalidData("invalid vault salt length"))?,
        None => {
            let salt = random::<16>()?;
            tx.execute(
                "INSERT INTO byok_vault_key (id, key_id, kdf_id, salt, check_tag, seals, created_at)
                 VALUES (1, 1, 1, ?, NULL, 0, ?)",
                params![salt.as_slice(), Timestamp::now().to_string()],
            )?;
            salt
        }
    };
    tx.commit()?;
    Ok(salt)
}

fn random<const N: usize>() -> Result<[u8; N], StorageError> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| StorageError::Randomness)?;
    Ok(bytes)
}
