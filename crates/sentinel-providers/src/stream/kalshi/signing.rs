//! Kalshi signed WebSocket handshake (SPEC-0007 §4.3).
//!
//! Three headers: `KALSHI-ACCESS-KEY`, `KALSHI-ACCESS-TIMESTAMP` (Unix ms) and
//! `KALSHI-ACCESS-SIGNATURE` = base64(sign(`timestamp_ms + "GET" + "/trade-api/ws/v2"`)).
//!
//! - **Ed25519 (default):** `ed25519-dalek`'s `pkcs8` feature is off, so the 32-byte seed
//!   is read from the PKCS#8 `OneAsymmetricKey` DER (OID `1.3.101.112`) after PEM armor
//!   removal.
//! - **RSA-PSS:** `rsa::pss::SigningKey::<Sha256>` (salt = digest length) with
//!   `rand::rng()`. In `rsa` 0.10 `BlindedSigningKey` is a deprecated alias of this
//!   type, which always blinds. PKCS#8 keys load with `from_pkcs8_pem`, PKCS#1 keys with
//!   `from_pkcs1_der` after armor removal.
//!
//! Key material and signatures never reach logs, errors or `Debug` (Rule S5).

use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use ed25519_dalek::Signer as _;
use rsa::pkcs1::DecodeRsaPrivateKey as _;
use rsa::pkcs8::DecodePrivateKey as _;
use rsa::signature::{RandomizedSigner as _, SignatureEncoding as _};
use zeroize::Zeroizing;

use crate::http::{SecretString, REDACTED};
use crate::stream::error::StreamError;

/// Path signed into the WebSocket handshake.
pub const WS_SIGN_PATH: &str = "/trade-api/ws/v2";
/// API key id header.
pub const HEADER_KEY: &str = "KALSHI-ACCESS-KEY";
/// Unix-ms timestamp header.
pub const HEADER_TIMESTAMP: &str = "KALSHI-ACCESS-TIMESTAMP";
/// Signature header.
pub const HEADER_SIGNATURE: &str = "KALSHI-ACCESS-SIGNATURE";
/// DER of OID 1.3.101.112 (Ed25519).
const ED25519_OID: [u8; 3] = [0x2b, 0x65, 0x70];

/// Signature algorithm of a Kalshi API key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KalshiKeyAlgorithm {
    /// Ed25519 (default).
    #[default]
    Ed25519,
    /// RSA-PSS with SHA-256.
    RsaPss,
}

/// BYOK Kalshi credentials (bridged from the vault by the composition root).
#[derive(Clone)]
pub struct KalshiCredentials {
    /// API key id.
    pub key_id: SecretString,
    /// PEM private key.
    pub private_key_pem: SecretString,
    /// Algorithm.
    pub algorithm: KalshiKeyAlgorithm,
}

impl fmt::Debug for KalshiCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KalshiCredentials")
            .field("key_id", &REDACTED)
            .field("private_key_pem", &REDACTED)
            .field("algorithm", &self.algorithm)
            .finish()
    }
}

/// The three handshake header values. `Debug` prints `[REDACTED]` for each.
#[derive(Clone)]
pub struct SignedHeaders {
    /// `KALSHI-ACCESS-KEY`.
    pub key_id: SecretString,
    /// `KALSHI-ACCESS-TIMESTAMP` (not secret).
    pub timestamp_ms: String,
    /// `KALSHI-ACCESS-SIGNATURE` (base64).
    pub signature: SecretString,
}

impl fmt::Debug for SignedHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedHeaders")
            .field("key_id", &REDACTED)
            .field("timestamp_ms", &self.timestamp_ms)
            .field("signature", &REDACTED)
            .finish()
    }
}

fn signing(reason: &str) -> StreamError {
    StreamError::Signing(reason.to_owned())
}

/// Removes PEM armor: returns the label and the decoded DER (zeroized on drop).
pub fn pem_to_der(pem: &str) -> Result<(String, Zeroizing<Vec<u8>>), StreamError> {
    let mut label = None;
    let mut body = Zeroizing::new(String::new());
    let mut in_body = false;
    for line in pem.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("-----BEGIN ") {
            label = Some(rest.trim_end_matches('-').to_owned());
            in_body = true;
        } else if line.starts_with("-----END ") {
            in_body = false;
            break;
        } else if in_body {
            body.push_str(line);
        }
    }
    let label = label.ok_or_else(|| signing("private key is not PEM armored"))?;
    if in_body {
        return Err(signing("unterminated PEM block"));
    }
    let der = STANDARD
        .decode(body.as_bytes())
        .map_err(|_| signing("PEM body is not base64"))?;
    Ok((label, Zeroizing::new(der)))
}

/// One DER TLV: `(tag, content, rest)`.
fn tlv(input: &[u8]) -> Result<(u8, &[u8], &[u8]), StreamError> {
    let bad = || signing("malformed PKCS#8 DER");
    let (&tag, rest) = input.split_first().ok_or_else(bad)?;
    let (&first, rest) = rest.split_first().ok_or_else(bad)?;
    let (len, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let n = usize::from(first & 0x7f);
        if n == 0 || n > 4 || rest.len() < n {
            return Err(bad());
        }
        let (len_bytes, rest) = rest.split_at(n);
        let len = len_bytes
            .iter()
            .fold(0_usize, |acc, b| (acc << 8) | usize::from(*b));
        (len, rest)
    };
    if rest.len() < len {
        return Err(bad());
    }
    let (content, rest) = rest.split_at(len);
    Ok((tag, content, rest))
}

/// Ed25519 seed from a PKCS#8 `OneAsymmetricKey` (v1 or v2) DER.
pub fn ed25519_seed_from_pkcs8(der: &[u8]) -> Result<Zeroizing<[u8; 32]>, StreamError> {
    let (tag, seq, _) = tlv(der)?;
    if tag != 0x30 {
        return Err(signing("PKCS#8 must be a SEQUENCE"));
    }
    let (tag, _version, rest) = tlv(seq)?;
    if tag != 0x02 {
        return Err(signing("PKCS#8 version missing"));
    }
    let (tag, alg, rest) = tlv(rest)?;
    if tag != 0x30 {
        return Err(signing("PKCS#8 algorithm missing"));
    }
    let (tag, oid, _) = tlv(alg)?;
    if tag != 0x06 || oid != ED25519_OID {
        return Err(signing("key is not Ed25519 (OID 1.3.101.112)"));
    }
    let (tag, outer, _) = tlv(rest)?;
    if tag != 0x04 {
        return Err(signing("PKCS#8 private key missing"));
    }
    let (tag, inner, _) = tlv(outer)?;
    if tag != 0x04 || inner.len() != 32 {
        return Err(signing("Ed25519 seed must be 32 bytes"));
    }
    let mut seed = Zeroizing::new([0_u8; 32]);
    seed.copy_from_slice(inner);
    Ok(seed)
}

/// The signed message: `timestamp_ms + "GET" + "/trade-api/ws/v2"`.
#[must_use]
pub fn handshake_message(timestamp_ms: i64) -> String {
    format!("{timestamp_ms}GET{WS_SIGN_PATH}")
}

/// Raw signature bytes over `message`.
pub fn sign(creds: &KalshiCredentials, message: &[u8]) -> Result<Vec<u8>, StreamError> {
    let pem = creds.private_key_pem.expose();
    match creds.algorithm {
        KalshiKeyAlgorithm::Ed25519 => {
            let (label, der) = pem_to_der(pem)?;
            if label != "PRIVATE KEY" {
                return Err(signing("Ed25519 keys must be PKCS#8 PRIVATE KEY"));
            }
            let seed = ed25519_seed_from_pkcs8(&der)?;
            let key = ed25519_dalek::SigningKey::from_bytes(&seed);
            Ok(key.sign(message).to_bytes().to_vec())
        }
        KalshiKeyAlgorithm::RsaPss => {
            let (label, der) = pem_to_der(pem)?;
            let key = match label.as_str() {
                "PRIVATE KEY" => rsa::PrivateKey::from_pkcs8_pem(pem)
                    .map_err(|_| signing("invalid PKCS#8 RSA key"))?,
                "RSA PRIVATE KEY" => rsa::PrivateKey::from_pkcs1_der(&der)
                    .map_err(|_| signing("invalid PKCS#1 RSA key"))?,
                _ => return Err(signing("unsupported RSA key label")),
            };
            let signer = rsa::pss::SigningKey::<sha2::Sha256>::new(key);
            let signature = signer
                .try_sign_with_rng(&mut rand::rng(), message)
                .map_err(|_| signing("rsa-pss signing failed"))?;
            Ok(signature.to_vec())
        }
    }
}

/// Signs the WebSocket handshake at `timestamp_ms`.
pub fn sign_handshake(
    creds: &KalshiCredentials,
    timestamp_ms: i64,
) -> Result<SignedHeaders, StreamError> {
    let signature = sign(creds, handshake_message(timestamp_ms).as_bytes())?;
    Ok(SignedHeaders {
        key_id: creds.key_id.clone(),
        timestamp_ms: timestamp_ms.to_string(),
        signature: SecretString::new(STANDARD.encode(signature)),
    })
}

#[cfg(test)]
pub(crate) mod test_keys {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    //! Keys generated at test time (nothing committed): a fixed Ed25519 seed wrapped in
    //! PKCS#8 by hand, and one RSA-1024 key per test process.
    use std::sync::OnceLock;

    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use rsa::pkcs1::EncodeRsaPrivateKey as _;
    use rsa::pkcs8::{EncodePrivateKey as _, LineEnding};

    pub(crate) const ED25519_SEED: [u8; 32] = [7; 32];

    fn armor(label: &str, der: &[u8]) -> String {
        let b64 = STANDARD.encode(der);
        let mut out = format!("-----BEGIN {label}-----\n");
        for chunk in b64.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(chunk).unwrap());
            out.push('\n');
        }
        out.push_str(&format!("-----END {label}-----\n"));
        out
    }

    /// PKCS#8 v1 `OneAsymmetricKey` of the fixed seed.
    pub(crate) fn ed25519_pem() -> String {
        let mut der = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        der.extend_from_slice(&ED25519_SEED);
        armor("PRIVATE KEY", &der)
    }

    pub(crate) fn rsa_key() -> &'static rsa::PrivateKey {
        static KEY: OnceLock<rsa::PrivateKey> = OnceLock::new();
        KEY.get_or_init(|| rsa::PrivateKey::new(&mut rand::rng(), 1024).unwrap())
    }

    pub(crate) fn rsa_pkcs8_pem() -> String {
        rsa_key().to_pkcs8_pem(LineEnding::LF).unwrap().to_string()
    }

    pub(crate) fn rsa_pkcs1_pem() -> String {
        armor(
            "RSA PRIVATE KEY",
            rsa_key().to_pkcs1_der().unwrap().as_bytes(),
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use rsa::signature::{Keypair as _, Verifier as _};

    use super::test_keys::*;
    use super::*;

    fn creds(pem: String, algorithm: KalshiKeyAlgorithm) -> KalshiCredentials {
        KalshiCredentials {
            key_id: SecretString::new("key-id-0000-synthetic"),
            private_key_pem: SecretString::new(pem),
            algorithm,
        }
    }

    #[test]
    fn ed25519_handshake_signature_verifies_with_the_public_key() {
        let c = creds(ed25519_pem(), KalshiKeyAlgorithm::default());
        assert_eq!(c.algorithm, KalshiKeyAlgorithm::Ed25519);
        let h = sign_handshake(&c, 1_796_601_600_123).unwrap();
        assert_eq!(h.timestamp_ms, "1796601600123");
        let sig = STANDARD.decode(h.signature.expose()).unwrap();
        let sig = ed25519_dalek::Signature::from_slice(&sig).unwrap();
        let public = ed25519_dalek::SigningKey::from_bytes(&ED25519_SEED).verifying_key();
        public
            .verify_strict(b"1796601600123GET/trade-api/ws/v2", &sig)
            .unwrap();
        assert!(public
            .verify_strict(b"1796601600124GET/trade-api/ws/v2", &sig)
            .is_err());
    }

    #[test]
    fn rsa_pss_pkcs8_and_pkcs1_signatures_verify() {
        let msg = handshake_message(1_796_601_600_000);
        let verifier = rsa::pss::SigningKey::<sha2::Sha256>::new(rsa_key().clone()).verifying_key();
        for pem in [rsa_pkcs8_pem(), rsa_pkcs1_pem()] {
            let c = creds(pem, KalshiKeyAlgorithm::RsaPss);
            let h = sign_handshake(&c, 1_796_601_600_000).unwrap();
            let raw = STANDARD.decode(h.signature.expose()).unwrap();
            let sig = rsa::pss::Signature::try_from(raw.as_slice()).unwrap();
            verifier.verify(msg.as_bytes(), &sig).unwrap();
        }
    }

    #[test]
    fn wrong_or_malformed_keys_are_signing_errors_without_key_material() {
        let pem = ed25519_pem();
        let bad = [
            creds("not a pem".into(), KalshiKeyAlgorithm::Ed25519),
            creds(rsa_pkcs8_pem(), KalshiKeyAlgorithm::Ed25519),
            creds(
                pem.replace("PRIVATE KEY", "RSA PRIVATE KEY"),
                KalshiKeyAlgorithm::RsaPss,
            ),
            creds(
                "-----BEGIN PRIVATE KEY-----\n!!!!\n-----END PRIVATE KEY-----\n".into(),
                KalshiKeyAlgorithm::Ed25519,
            ),
        ];
        let body = pem.lines().nth(1).unwrap().to_owned();
        for c in bad {
            let err = sign_handshake(&c, 1).unwrap_err();
            assert!(matches!(err, StreamError::Signing(_)), "{err:?}");
            assert!(!err.to_string().contains(&body));
        }
    }

    #[test]
    fn debug_never_prints_credentials_or_signatures() {
        let pem = ed25519_pem();
        let c = creds(pem.clone(), KalshiKeyAlgorithm::Ed25519);
        let h = sign_handshake(&c, 5).unwrap();
        let dbg = format!("{c:?} {h:?}");
        assert!(dbg.contains(REDACTED));
        assert!(!dbg.contains("key-id-0000-synthetic"));
        assert!(!dbg.contains(h.signature.expose()));
        assert!(!dbg.contains(pem.lines().nth(1).unwrap()));
    }
}
