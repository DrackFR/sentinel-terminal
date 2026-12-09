//! SPEC-0031 §4.7.1 IBGE event key derivation (`Derived` keys, scope `feed`).
//!
//! `event_id = "ibge:" + first 32 hex of SHA-256(material)`, where `material` is the
//! length-prefixed UTF-8 product, the signed big-endian reference year, one month byte
//! (zero when absent) and the canonical UTC release timestamp. Core builds the material
//! and formats the id; the caller computes the SHA-256 (core has no `sha2`, §4.1).

use std::fmt::Write as _;

use jiff::Timestamp;

use crate::error::CoreError;

/// The scope of every IBGE calendar row (§4.7.1).
pub const IBGE_SCOPE: &str = "feed";

/// The frozen key material of one IBGE release (§4.7.1): `u32` big-endian byte length +
/// UTF-8 `product`, `i16` big-endian `ref_year`, one month byte (`0` when absent), then
/// the canonical UTC timestamp text of `released_at` (`2027-02-10T12:00:00Z`; fractional
/// seconds only when present). A changed schedule therefore yields a new key.
///
/// # Errors
/// [`CoreError::InvalidIdentifier`] for an empty product or a month outside 1-12.
pub fn ibge_key_material(
    product: &str,
    ref_year: i16,
    ref_month: Option<i8>,
    released_at: Timestamp,
) -> Result<Vec<u8>, CoreError> {
    if product.is_empty() {
        return Err(CoreError::identifier("IbgeEventKey", "empty product"));
    }
    let month = match ref_month {
        None => 0,
        Some(month @ 1..=12) => month.unsigned_abs(),
        Some(_) => {
            return Err(CoreError::identifier(
                "IbgeEventKey",
                "reference month outside 1-12",
            ))
        }
    };
    let len = u32::try_from(product.len())
        .map_err(|_| CoreError::identifier("IbgeEventKey", "product too long"))?;
    let stamp = released_at.to_string();
    let mut out = Vec::with_capacity(4 + product.len() + 3 + stamp.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(product.as_bytes());
    out.extend_from_slice(&ref_year.to_be_bytes());
    out.push(month);
    out.extend_from_slice(stamp.as_bytes());
    Ok(out)
}

/// `ibge:<first 32 lowercase hex of digest>`, the `source_event_id` of an IBGE row, from
/// the SHA-256 of [`ibge_key_material`].
#[must_use]
pub fn ibge_event_id(sha256_of_material: &[u8; 32]) -> String {
    let mut id = String::with_capacity(5 + 32);
    id.push_str("ibge:");
    for byte in &sha256_of_material[..16] {
        // Writing to a String is infallible.
        let _ = write!(id, "{byte:02x}");
    }
    id
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    /// Brief PR1 test: the IBGE key derivation is stable (golden bytes; the storage
    /// integration test pins the resulting SHA-256 id).
    #[test]
    fn ibge_key_material_is_stable() {
        let material =
            ibge_key_material("IPCA", 2027, Some(1), at("2027-02-10T12:00:00Z")).unwrap();
        let mut expected = vec![0, 0, 0, 4];
        expected.extend_from_slice(b"IPCA");
        expected.extend_from_slice(&[0x07, 0xEB, 1]);
        expected.extend_from_slice(b"2027-02-10T12:00:00Z");
        assert_eq!(material, expected);
        // Deterministic, and every component changes the key.
        let again = ibge_key_material("IPCA", 2027, Some(1), at("2027-02-10T12:00:00Z"));
        assert_eq!(again.unwrap(), material);
        for other in [
            ibge_key_material("IPCA-15", 2027, Some(1), at("2027-02-10T12:00:00Z")),
            ibge_key_material("IPCA", 2026, Some(1), at("2027-02-10T12:00:00Z")),
            ibge_key_material("IPCA", 2027, None, at("2027-02-10T12:00:00Z")),
            ibge_key_material("IPCA", 2027, Some(1), at("2027-02-11T12:00:00Z")),
            ibge_key_material("IPCA", 2027, Some(1), at("2027-02-10T12:00:00.5Z")),
        ] {
            assert_ne!(other.unwrap(), material);
        }
        // Fractional seconds are kept, never rounded away.
        let fractional =
            ibge_key_material("IPCA", 2027, Some(1), at("2027-02-10T12:00:00.5Z")).unwrap();
        assert!(fractional.ends_with(b"12:00:00.5Z"));
        assert!(ibge_key_material("IPCA", 2027, Some(13), at("2027-02-10T12:00:00Z")).is_err());
        assert!(ibge_key_material("IPCA", 2027, Some(0), at("2027-02-10T12:00:00Z")).is_err());
        assert!(ibge_key_material("", 2027, None, at("2027-02-10T12:00:00Z")).is_err());
        let mut digest = [0u8; 32];
        digest[0] = 0xAB;
        digest[15] = 0x01;
        digest[16] = 0xFF;
        assert_eq!(
            ibge_event_id(&digest),
            "ibge:ab000000000000000000000000000001"
        );
    }
}
