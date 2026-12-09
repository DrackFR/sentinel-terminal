//! AES-GCM nonce discipline (SPEC-0027 §4.8).
//!
//! Two encryptions under one `(key, nonce)` leak the XOR of their plaintexts and enough of
//! GHASH to forge any ciphertext under that key, so one reuse breaks the whole key. The
//! controls: no caller-supplied nonce (the only sealing function draws its own), a
//! persisted per-key ledger written in the same transaction as the row (at most 3 draws,
//! then `VaultNonceReuse`), and a per-key seal budget of 2³² (NIST SP 800-38D §8.3).

use aes_gcm::{aead::AeadInPlace, Aes256Gcm, KeyInit};
use rusqlite::{params, OptionalExtension};
use zeroize::Zeroizing;

use crate::StorageError;

/// Draws per seal before the ledger refuses the nonce source.
pub(crate) const MAX_DRAWS: usize = 3;
/// Seals per key (2³²) before a rekey is required.
pub(crate) const SEAL_BUDGET: i64 = 1 << 32;

/// Where nonces come from. Production always uses [`OsNonce`].
pub(crate) trait NonceSource: Send + Sync {
    fn draw(&self) -> Result<[u8; 12], StorageError>;
}

/// 96 uniformly random bits from the operating system.
pub(crate) struct OsNonce;

impl NonceSource for OsNonce {
    fn draw(&self) -> Result<[u8; 12], StorageError> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|_| StorageError::Randomness)?;
        Ok(nonce)
    }
}

/// One sealed entry: the drawn nonce and `ciphertext ‖ 16-byte tag`.
pub(crate) struct Sealed {
    pub(crate) nonce: [u8; 12],
    pub(crate) ciphertext: Vec<u8>,
}

/// How the seal counter is kept.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Budget {
    /// Check and increment `byok_vault_key.seals` of the active record (`key_id` must match).
    Record,
    /// Inside a rekey: the record is replaced at the end with the resealed count.
    Rekey,
}

/// Seals entries under one AES subkey and `key_id`.
pub(crate) struct Sealer<'a> {
    pub(crate) key: &'a [u8; 32],
    pub(crate) key_id: u32,
    pub(crate) nonces: &'a dyn NonceSource,
    pub(crate) budget: Budget,
}

impl Sealer<'_> {
    /// Draws a fresh nonce recorded in the ledger within `tx`, then encrypts. The caller
    /// writes the row in the same transaction; any error rolls everything back.
    pub(crate) fn seal(
        &self,
        tx: &rusqlite::Transaction<'_>,
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Sealed, StorageError> {
        if self.budget == Budget::Record {
            let seals: Option<i64> = tx
                .query_row(
                    "SELECT seals FROM byok_vault_key WHERE id = 1 AND key_id = ?1",
                    [self.key_id],
                    |row| row.get(0),
                )
                .optional()?;
            let seals = seals.ok_or(StorageError::VaultStale)?;
            if seals >= SEAL_BUDGET {
                return Err(StorageError::VaultKeyExhausted);
            }
        }
        let mut drawn = None;
        for _ in 0..MAX_DRAWS {
            let candidate = self.nonces.draw()?;
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO byok_vault_nonce (key_id, nonce) VALUES (?1, ?2)",
                params![self.key_id, candidate.as_slice()],
            )?;
            if inserted == 1 {
                drawn = Some(candidate);
                break;
            }
        }
        let nonce = drawn.ok_or(StorageError::VaultNonceReuse)?;
        if self.budget == Budget::Record {
            tx.execute(
                "UPDATE byok_vault_key SET seals = seals + 1 WHERE id = 1 AND key_id = ?1",
                [self.key_id],
            )?;
        }
        let cipher = Aes256Gcm::new(self.key.into());
        let mut ciphertext = Zeroizing::new(Vec::with_capacity(plaintext.len() + 16));
        ciphertext.extend_from_slice(plaintext);
        let tag = cipher
            .encrypt_in_place_detached(&nonce.into(), aad, &mut ciphertext)
            .map_err(|_| StorageError::VaultEncryption)?;
        ciphertext.extend_from_slice(&tag);
        Ok(Sealed {
            nonce,
            ciphertext: ciphertext.to_vec(),
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rusqlite::TransactionBehavior;

    use super::*;

    /// A broken RNG that always returns the same nonce, counting its draws.
    pub(crate) struct StuckNonce(pub(crate) [u8; 12], pub(crate) AtomicUsize);

    impl StuckNonce {
        pub(crate) fn new(nonce: [u8; 12]) -> Self {
            Self(nonce, AtomicUsize::new(0))
        }

        pub(crate) fn draws(&self) -> usize {
            self.1.load(Ordering::SeqCst)
        }
    }

    impl NonceSource for StuckNonce {
        fn draw(&self) -> Result<[u8; 12], StorageError> {
            self.1.fetch_add(1, Ordering::SeqCst);
            Ok(self.0)
        }
    }

    fn migrated() -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../migrations/0001_init.sql"))
            .unwrap();
        db.execute_batch(include_str!("../../migrations/0002_vault_v2_and_meta.sql"))
            .unwrap();
        db.execute(
            "INSERT INTO byok_vault_key (id, key_id, kdf_id, salt, check_tag, seals, created_at)
             VALUES (1, 1, 3, zeroblob(16), zeroblob(32), 0, 'now')",
            [],
        )
        .unwrap();
        db
    }

    fn put(
        db: &mut rusqlite::Connection,
        sealer: &Sealer<'_>,
        name: &str,
    ) -> Result<(), StorageError> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sealed = sealer.seal(&tx, name.as_bytes(), b"synthetic-secret")?;
        tx.execute(
            "INSERT INTO byok_vault (provider_id, key_name, nonce, ciphertext, updated_at, format, key_id)
             VALUES ('p', ?1, ?2, ?3, 'now', 2, 1)",
            params![name, sealed.nonce.as_slice(), sealed.ciphertext],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn counts(db: &rusqlite::Connection) -> (i64, i64, i64) {
        let one = |sql: &str| db.query_row(sql, [], |row| row.get(0)).unwrap();
        (
            one("SELECT count(*) FROM byok_vault"),
            one("SELECT seals FROM byok_vault_key"),
            one("SELECT count(*) FROM byok_vault_nonce"),
        )
    }

    #[test]
    fn stuck_nonce_fails_closed_after_three_draws() {
        let mut db = migrated();
        let stuck = StuckNonce::new([7; 12]);
        let key = [1u8; 32];
        let sealer = Sealer {
            key: &key,
            key_id: 1,
            nonces: &stuck,
            budget: Budget::Record,
        };
        put(&mut db, &sealer, "a").unwrap();
        assert_eq!(stuck.draws(), 1);
        let before = counts(&db);
        assert_eq!(before, (1, 1, 1));
        assert!(matches!(
            put(&mut db, &sealer, "b"),
            Err(StorageError::VaultNonceReuse)
        ));
        assert_eq!(stuck.draws(), 1 + MAX_DRAWS);
        assert_eq!(counts(&db), before, "the failed call changed nothing");
    }

    #[test]
    fn seal_budget_is_enforced_before_sealing() {
        let mut db = migrated();
        db.execute("UPDATE byok_vault_key SET seals = 4294967295", [])
            .unwrap();
        let key = [1u8; 32];
        let sealer = Sealer {
            key: &key,
            key_id: 1,
            nonces: &OsNonce,
            budget: Budget::Record,
        };
        put(&mut db, &sealer, "a").unwrap();
        assert_eq!(counts(&db).1, SEAL_BUDGET);
        assert!(matches!(
            put(&mut db, &sealer, "b"),
            Err(StorageError::VaultKeyExhausted)
        ));
        let stale = Sealer {
            key_id: 9,
            ..sealer
        };
        assert!(matches!(
            put(&mut db, &stale, "c"),
            Err(StorageError::VaultStale)
        ));
    }
}
