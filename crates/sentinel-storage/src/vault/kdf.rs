//! The closed KDF registry, key-record rules and subkeys (SPEC-0027 §4.4, §4.5).
//!
//! The parameters live only in code; the database stores just the `kdf_id`, so no
//! parameter can be edited down within an id.

use argon2::{Algorithm, Argon2, Block, Params, Version};
use zeroize::Zeroizing;

use super::hkdf;
use crate::{StorageError, StorageProfile};

/// `argon2id-m19456-t2-p1-legacy`: the merged SPEC-0003 parameters. Read once, then upgraded.
pub(crate) const KDF_LEGACY: u16 = 1;
/// `argon2id-m65536-t3-p4` (RFC 9106 §4): the passphrase default for `Prod` and `Dev`.
pub(crate) const KDF_PASSPHRASE: u16 = 2;
/// `hkdf-sha256-material32`: the key-material default for every profile.
pub(crate) const KDF_MATERIAL: u16 = 3;
/// `argon2id-m64-t1-p1-test-only`: the passphrase default for `Test`; never sets the floor.
pub(crate) const KDF_TEST: u16 = 65520;

/// How a vault is unlocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Passphrase,
    Material,
}

/// Argon2id parameters `(m KiB, t, p)` of a registered Argon2 id.
pub(crate) fn argon2_params(kdf_id: u16) -> Option<(u32, u32, u32)> {
    match kdf_id {
        KDF_LEGACY => Some((19_456, 2, 1)),
        KDF_PASSPHRASE => Some((65_536, 3, 4)),
        KDF_TEST => Some((64, 1, 1)),
        _ => None,
    }
}

pub(crate) fn registered(kdf_id: u16) -> bool {
    argon2_params(kdf_id).is_some() || kdf_id == KDF_MATERIAL
}

/// The kdf a new record or a rekey uses for `method` under `profile`.
pub(crate) fn default_kdf(method: Method, profile: StorageProfile) -> u16 {
    match (method, profile) {
        (Method::Material, _) => KDF_MATERIAL,
        (Method::Passphrase, StorageProfile::Test) => KDF_TEST,
        (Method::Passphrase, StorageProfile::Prod | StorageProfile::Dev) => KDF_PASSPHRASE,
    }
}

/// Whether `method` may unlock a record with `kdf_id` (rule 5).
fn accepts(method: Method, kdf_id: u16) -> bool {
    match method {
        Method::Passphrase => matches!(kdf_id, KDF_LEGACY | KDF_PASSPHRASE | KDF_TEST),
        Method::Material => matches!(kdf_id, KDF_LEGACY | KDF_MATERIAL),
    }
}

/// Unlock rules 2–5 of §4.4, in order. `floor` is `vault.kdf_floor` (0 when absent).
/// The first failing rule returns its error; the caller writes nothing.
pub(crate) fn check_record(
    kdf_id: u16,
    floor: u16,
    profile: StorageProfile,
    method: Method,
) -> Result<(), StorageError> {
    if !registered(kdf_id) {
        return Err(StorageError::VaultFormatUnsupported { kdf_id });
    }
    if kdf_id == KDF_TEST && profile != StorageProfile::Test {
        return Err(StorageError::VaultKdfDowngrade {
            record: kdf_id,
            floor,
        });
    }
    if kdf_id < floor {
        return Err(StorageError::VaultKdfDowngrade {
            record: kdf_id,
            floor,
        });
    }
    if !accepts(method, kdf_id) {
        return Err(StorageError::VaultModeMismatch);
    }
    Ok(())
}

/// The floor after a rekey to `new`: `max(floor, new)`, unchanged for the test-only kdf.
pub(crate) fn raised_floor(floor: u16, new: u16) -> u16 {
    if new == KDF_TEST {
        floor
    } else {
        floor.max(new)
    }
}

/// Rule 7: whether a record on `kdf_id` must be rekeyed to the default of its method. The
/// test-only kdf is never an upgrade target.
pub(crate) fn needs_upgrade(kdf_id: u16, method: Method, profile: StorageProfile) -> Option<u16> {
    let target = default_kdf(method, profile);
    (kdf_id != KDF_LEGACY && target != KDF_TEST && kdf_id != target && kdf_id < target)
        .then_some(target)
}

/// The 32-byte root key of `kdf_id` (blocking: Argon2id runs here).
pub(crate) fn derive_root(
    kdf_id: u16,
    secret: &[u8],
    salt: &[u8; 16],
) -> Result<Zeroizing<[u8; 32]>, StorageError> {
    if kdf_id == KDF_MATERIAL {
        if secret.len() != 32 {
            return Err(StorageError::InvalidInput(
                "vault key material must contain exactly 32 bytes",
            ));
        }
        return Ok(hkdf::extract(salt, secret));
    }
    let (m, t, p) = argon2_params(kdf_id).ok_or(StorageError::VaultFormatUnsupported { kdf_id })?;
    let params = Params::new(m, t, p, Some(32)).map_err(|_| StorageError::KeyDerivation)?;
    let mut memory = Zeroizing::new(vec![Block::default(); params.block_count()]);
    let kdf = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    kdf.hash_password_into_with_memory(secret, salt, key.as_mut_slice(), &mut *memory)
        .map_err(|_| StorageError::KeyDerivation)?;
    Ok(key)
}

/// The per-unlock subkeys of a v2 record. The root key is not kept.
pub(crate) struct Subkeys {
    pub(crate) aes: Zeroizing<[u8; 32]>,
    pub(crate) check: Zeroizing<[u8; 32]>,
}

/// HKDF-Expand with `PRK = root` (§4.5).
pub(crate) fn subkeys(
    root: &[u8; 32],
    kdf_id: u16,
    key_id: u32,
    salt: &[u8; 16],
) -> Result<Subkeys, StorageError> {
    let mut aes_info = b"sentinel/vault/v2/aes-256-gcm".to_vec();
    aes_info.extend_from_slice(&key_id.to_be_bytes());
    let mut check_info = b"sentinel/vault/v2/check".to_vec();
    check_info.extend_from_slice(&kdf_id.to_be_bytes());
    check_info.extend_from_slice(&key_id.to_be_bytes());
    check_info.extend_from_slice(salt);
    Ok(Subkeys {
        aes: hkdf::expand32(root, &aes_info)?,
        check: hkdf::expand32(root, &check_info)?,
    })
}

/// Constant-time comparison of a stored check tag.
pub(crate) fn tags_equal(expected: &[u8; 32], stored: &[u8]) -> bool {
    if stored.len() != expected.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in expected.iter().zip(stored) {
        diff |= a ^ b;
    }
    core::hint::black_box(diff) == 0
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn registry_matches_the_spec() {
        assert_eq!(argon2_params(KDF_LEGACY), Some((19_456, 2, 1)));
        assert_eq!(argon2_params(KDF_PASSPHRASE), Some((65_536, 3, 4)));
        assert_eq!(argon2_params(KDF_TEST), Some((64, 1, 1)));
        assert!(registered(KDF_MATERIAL));
        for unknown in [0, 4, 9, 65_519, 65_535] {
            assert!(!registered(unknown));
        }
    }

    #[test]
    fn unlock_rules_in_order() {
        use StorageProfile::{Dev, Prod, Test};
        let err = |r: Result<(), StorageError>| format!("{:?}", r.unwrap_err());
        assert_eq!(
            err(check_record(9, 3, Dev, Method::Material)),
            "VaultFormatUnsupported { kdf_id: 9 }"
        );
        assert_eq!(
            err(check_record(KDF_TEST, 3, Dev, Method::Material)),
            "VaultKdfDowngrade { record: 65520, floor: 3 }"
        );
        assert_eq!(
            err(check_record(KDF_TEST, 0, Prod, Method::Passphrase)),
            "VaultKdfDowngrade { record: 65520, floor: 0 }"
        );
        assert_eq!(
            err(check_record(1, 3, Dev, Method::Material)),
            "VaultKdfDowngrade { record: 1, floor: 3 }"
        );
        assert_eq!(
            err(check_record(2, 3, Dev, Method::Material)),
            "VaultKdfDowngrade { record: 2, floor: 3 }"
        );
        assert_eq!(
            err(check_record(3, 3, Dev, Method::Passphrase)),
            "VaultModeMismatch"
        );
        assert_eq!(
            err(check_record(KDF_TEST, 0, Test, Method::Material)),
            "VaultModeMismatch"
        );
        check_record(KDF_TEST, 0, Test, Method::Passphrase).unwrap();
        check_record(1, 0, Dev, Method::Material).unwrap();
        check_record(2, 2, Prod, Method::Passphrase).unwrap();
    }

    #[test]
    fn floor_and_upgrade_rules() {
        assert_eq!(raised_floor(0, KDF_TEST), 0);
        assert_eq!(raised_floor(2, KDF_MATERIAL), 3);
        assert_eq!(raised_floor(3, KDF_PASSPHRASE), 3);
        assert_eq!(
            needs_upgrade(KDF_PASSPHRASE, Method::Passphrase, StorageProfile::Dev),
            None
        );
        assert_eq!(
            needs_upgrade(KDF_PASSPHRASE, Method::Passphrase, StorageProfile::Test),
            None
        );
        assert_eq!(
            needs_upgrade(KDF_MATERIAL, Method::Material, StorageProfile::Prod),
            None
        );
    }

    #[test]
    fn tag_comparison() {
        let a = [5u8; 32];
        let mut b = a;
        assert!(tags_equal(&a, &b));
        b[31] ^= 1;
        assert!(!tags_equal(&a, &b));
        assert!(!tags_equal(&a, &a[..31]));
    }
}
