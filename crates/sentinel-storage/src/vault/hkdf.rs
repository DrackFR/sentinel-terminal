//! HMAC-SHA256 (RFC 2104) and HKDF-SHA256 (RFC 5869) over the existing `sha2`
//! dependency (SPEC-0027 §4.5, Q2), pinned by the RFC 4231 and RFC 5869 vectors.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::StorageError;

const BLOCK: usize = 64;
const HASH: usize = 32;

/// HMAC-SHA256 over the concatenation of `parts`.
pub(crate) fn hmac(key: &[u8], parts: &[&[u8]]) -> Zeroizing<[u8; HASH]> {
    let mut block = Zeroizing::new([0u8; BLOCK]);
    if key.len() > BLOCK {
        let digest: [u8; HASH] = Sha256::digest(key).into();
        block[..HASH].copy_from_slice(&digest);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut pad = Zeroizing::new([0u8; BLOCK]);
    for (out, byte) in pad.iter_mut().zip(block.iter()) {
        *out = byte ^ 0x36;
    }
    let mut inner = Sha256::new();
    inner.update(pad.as_slice());
    for part in parts {
        inner.update(part);
    }
    let inner = Zeroizing::new(<[u8; HASH]>::from(inner.finalize()));
    for (out, byte) in pad.iter_mut().zip(block.iter()) {
        *out = byte ^ 0x5c;
    }
    let mut outer = Sha256::new();
    outer.update(pad.as_slice());
    outer.update(inner.as_slice());
    Zeroizing::new(outer.finalize().into())
}

/// HKDF-Extract (RFC 5869 §2.2): `PRK = HMAC(salt, IKM)`.
pub(crate) fn extract(salt: &[u8], ikm: &[u8]) -> Zeroizing<[u8; HASH]> {
    hmac(salt, &[ikm])
}

/// HKDF-Expand (RFC 5869 §2.3) into `out`.
///
/// # Errors
///
/// [`StorageError::KeyDerivation`] when `out` is longer than 255 × 32 bytes.
pub(crate) fn expand(prk: &[u8], info: &[u8], out: &mut [u8]) -> Result<(), StorageError> {
    if out.len() > 255 * HASH {
        return Err(StorageError::KeyDerivation);
    }
    let mut previous: Zeroizing<[u8; HASH]> = Zeroizing::new([0; HASH]);
    let mut have_previous = false;
    for (index, chunk) in out.chunks_mut(HASH).enumerate() {
        let counter = [u8::try_from(index + 1).map_err(|_| StorageError::KeyDerivation)?];
        let t_prev: &[u8] = if have_previous {
            previous.as_slice()
        } else {
            &[]
        };
        let block = hmac(prk, &[t_prev, info, &counter]);
        chunk.copy_from_slice(&block[..chunk.len()]);
        *previous = *block;
        have_previous = true;
    }
    Ok(())
}

/// One 32-byte HKDF-Expand output.
pub(crate) fn expand32(prk: &[u8], info: &[u8]) -> Result<Zeroizing<[u8; 32]>, StorageError> {
    let mut out = Zeroizing::new([0u8; 32]);
    expand(prk, info, out.as_mut_slice())?;
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn unhex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn rfc4231_hmac_vectors() {
        let tc1 = hmac(&[0x0b; 20], &[b"Hi There"]);
        assert_eq!(
            hex(tc1.as_slice()),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        let tc2 = hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(
            hex(tc2.as_slice()),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        let tc6 = hmac(
            &[0xaa; 131],
            &[b"Test Using Larger Than Block-Size Key - Hash Key First"],
        );
        assert_eq!(
            hex(tc6.as_slice()),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    fn hkdf_case(ikm: &[u8], salt: &[u8], info: &[u8], prk: &str, okm: &str) {
        let got_prk = extract(salt, ikm);
        assert_eq!(hex(got_prk.as_slice()), prk);
        let mut out = vec![0u8; okm.len() / 2];
        expand(got_prk.as_slice(), info, &mut out).unwrap();
        assert_eq!(hex(&out), okm);
    }

    #[test]
    fn rfc5869_a1() {
        hkdf_case(
            &[0x0b; 22],
            &unhex("000102030405060708090a0b0c"),
            &unhex("f0f1f2f3f4f5f6f7f8f9"),
            "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5",
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865",
        );
    }

    #[test]
    fn rfc5869_a2() {
        let ikm: Vec<u8> = (0x00..=0x4f).collect();
        let salt: Vec<u8> = (0x60..=0xaf).collect();
        let info: Vec<u8> = (0xb0..=0xff).collect();
        hkdf_case(
            &ikm,
            &salt,
            &info,
            "06a6b88c5853361a06104c9ceb35b45cef760014904671014a193f40c15fc244",
            "b11e398dc80327a1c8e7f78c596a49344f012eda2d4efad8a050cc4c19afa97c\
             59045a99cac7827271cb41c65e590e09da3275600c2f09b8367793a9aca3db71\
             cc30c58179ec3e87c14c01d5c1f3434f1d87",
        );
    }

    #[test]
    fn rfc5869_a3() {
        hkdf_case(
            &[0x0b; 22],
            &[],
            &[],
            "19ef24a32c717b167f33a91d6f648bdf96596776afdb6377ac434c1c293ccb04",
            "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8",
        );
    }

    #[test]
    fn expand_limit() {
        let prk = [7u8; 32];
        let mut max = vec![0u8; 255 * 32];
        expand(&prk, b"", &mut max).unwrap();
        let mut over = vec![0u8; 255 * 32 + 1];
        assert!(matches!(
            expand(&prk, b"", &mut over),
            Err(StorageError::KeyDerivation)
        ));
    }
}
