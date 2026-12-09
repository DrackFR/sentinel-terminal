//! Crate-local BYOK secret wrapper (SPEC-0004 Amendment A1, Rule S5).
//!
//! `sentinel-storage` owns the vault but providers must never import it (Rule S1),
//! so the desktop composition root bridges vault secrets into this type. The
//! value is zeroized on drop and never printed.

use std::fmt;

use zeroize::Zeroizing;

/// Text printed instead of any secret.
pub const REDACTED: &str = "[REDACTED]";

/// A secret string that zeroizes its buffer on drop; `Debug` and `Display` print
/// `"[REDACTED]"`. There is deliberately no `Serialize` implementation.
#[derive(Clone)]
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    /// Wraps a secret value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// The only way to read the value; call it at the last moment (header/query injection).
    #[must_use]
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }

    /// SHA-256 of the secret's bytes: an identity for single-flight keys and per-credential
    /// limiters (SPEC-0028 §4.2.3, §4.2.7). Never log it either.
    #[must_use]
    pub(crate) fn fingerprint(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        Sha256::digest(self.0.as_bytes()).into()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_display_are_redacted() {
        let s = SecretString::new("tok-abc-123");
        assert_eq!(format!("{s:?}"), "[REDACTED]");
        assert_eq!(format!("{s}"), "[REDACTED]");
        assert_eq!(format!("{:?}", Some(&s)), "Some([REDACTED])");
        assert_eq!(s.expose(), "tok-abc-123");
    }
}
