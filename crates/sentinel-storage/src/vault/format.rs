//! Versioned, length-prefixed AAD and the entry formats (SPEC-0027 §4.6).

use crate::StorageError;

/// The domain tag that starts every v2 AAD.
const DOMAIN: &[u8; 10] = b"SNTL-VAULT";
/// Legacy (SPEC-0003) rows: AES key = kdf-1 root, AAD = `"provider:key"`.
pub(crate) const FORMAT_V1: u8 = 1;
/// Current rows: HKDF entry subkey and the v2 AAD.
pub(crate) const FORMAT_V2: u8 = 2;
/// Longest accepted `key_name` in `put_secret`, in UTF-8 bytes.
pub(crate) const MAX_KEY_NAME: usize = 255;

/// `"SNTL-VAULT" ‖ 0x02 ‖ u32_be(key_id) ‖ u16_be(len) ‖ provider_id ‖ u16_be(len) ‖ key_name`.
///
/// # Errors
///
/// [`StorageError::InvalidInput`] when a name does not fit its 16-bit length prefix.
pub(crate) fn aad_v2(
    key_id: u32,
    provider_id: &str,
    key_name: &str,
) -> Result<Vec<u8>, StorageError> {
    let mut aad = Vec::with_capacity(DOMAIN.len() + 9 + provider_id.len() + key_name.len());
    aad.extend_from_slice(DOMAIN);
    aad.push(FORMAT_V2);
    aad.extend_from_slice(&key_id.to_be_bytes());
    for field in [provider_id, key_name] {
        let len = u16::try_from(field.len())
            .map_err(|_| StorageError::InvalidInput("vault name too long for the AAD"))?;
        aad.extend_from_slice(&len.to_be_bytes());
        aad.extend_from_slice(field.as_bytes());
    }
    Ok(aad)
}

/// The legacy AAD, `format!("{provider_id}:{key_name}")`. Read-only.
pub(crate) fn aad_v1(provider_id: &str, key_name: &str) -> Vec<u8> {
    format!("{provider_id}:{key_name}").into_bytes()
}

/// `key_name` rules of `put_secret`: 1–255 UTF-8 bytes, no control characters.
pub(crate) fn check_key_name(key_name: &str) -> Result<(), StorageError> {
    if key_name.is_empty()
        || key_name.len() > MAX_KEY_NAME
        || key_name.chars().any(char::is_control)
    {
        return Err(StorageError::InvalidInput("invalid vault key name"));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn golden_vector() {
        let aad = aad_v2(1, "brapi", "token").unwrap();
        assert_eq!(
            aad,
            [
                0x53, 0x4e, 0x54, 0x4c, 0x2d, 0x56, 0x41, 0x55, 0x4c, 0x54, 0x02, 0x00, 0x00, 0x00,
                0x01, 0x00, 0x05, 0x62, 0x72, 0x61, 0x70, 0x69, 0x00, 0x05, 0x74, 0x6f, 0x6b, 0x65,
                0x6e
            ]
        );
        assert_eq!(aad.len(), 29);
    }

    #[test]
    fn no_splicing() {
        assert_ne!(aad_v2(1, "ab", "c").unwrap(), aad_v2(1, "a", "bc").unwrap());
        assert_ne!(aad_v2(1, "a", "b").unwrap(), aad_v2(2, "a", "b").unwrap());
    }

    #[test]
    fn key_name_limits() {
        assert!(check_key_name("token").is_ok());
        assert!(check_key_name(&"x".repeat(255)).is_ok());
        assert!(check_key_name(&"x".repeat(256)).is_err());
        assert!(check_key_name("").is_err());
        assert!(check_key_name("a\nb").is_err());
        assert!(aad_v2(1, "p", &"x".repeat(70_000)).is_err());
    }
}
