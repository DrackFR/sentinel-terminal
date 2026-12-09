//! SDMX flow references and series keys (SPEC-0033 §4.5.1, grammar §4.2.1).

use crate::macro_intl::error::AddressError;

/// A dataflow reference. `version = None` means latest.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FlowRef {
    /// Agency id (`ESTAT`, `OECD.SDD.STES`, `BIS`).
    pub agency: String,
    /// Dataflow id.
    pub id: String,
    /// Version, or `None` for latest.
    pub version: Option<String>,
}

/// Maximum length of one key part.
pub const MAX_KEY_PART: usize = 40;

/// A validated single-series key: non-empty parts, no `+`, parts of
/// `[A-Za-z0-9_-]{1,40}`, case preserved.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SeriesKey(Vec<String>);

/// Template used in `address.syntax` messages about keys.
const KEY_TEMPLATE: &str = "<K1.K2…> (parts of A-Z a-z 0-9 _ -)";

impl SeriesKey {
    /// Parses a dotted key. Empty part → `address.wildcard`; `+` → `address.multi_value`;
    /// any other character outside the grammar → `address.invalid_char`; a part over 40
    /// bytes → `address.syntax`.
    pub fn parse(s: &str) -> Result<Self, AddressError> {
        if s.is_empty() {
            return Err(AddressError::Wildcard);
        }
        let mut parts = Vec::new();
        for part in s.split('.') {
            if part.is_empty() {
                return Err(AddressError::Wildcard);
            }
            for ch in part.chars() {
                if ch == '+' {
                    return Err(AddressError::MultiValue);
                }
                if !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') {
                    return Err(AddressError::InvalidChar { ch });
                }
            }
            if part.len() > MAX_KEY_PART {
                return Err(AddressError::Syntax {
                    template: KEY_TEMPLATE,
                    detail: "key part longer than 40 characters",
                    hint: None,
                });
            }
            parts.push(part.to_owned());
        }
        Ok(Self(parts))
    }

    /// Dotted form.
    #[must_use]
    pub fn as_dotted(&self) -> String {
        self.0.join(".")
    }

    /// Number of parts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Never true for a parsed key (kept for API symmetry with `len`).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The parts, in order.
    #[must_use]
    pub fn into_parts(self) -> Vec<String> {
        self.0
    }

    /// Key parts.
    #[must_use]
    pub fn parts(&self) -> &[String] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn key_grammar() {
        let k = SeriesKey::parse("M.RCH_A.TOTAL.EA").unwrap();
        assert_eq!(k.len(), 4);
        assert_eq!(k.as_dotted(), "M.RCH_A.TOTAL.EA");
        assert_eq!(SeriesKey::parse("M..EA"), Err(AddressError::Wildcard));
        assert_eq!(SeriesKey::parse("M.A+B"), Err(AddressError::MultiValue));
        assert_eq!(
            SeriesKey::parse("M.A B").unwrap_err().code(),
            "address.invalid_char"
        );
        assert_eq!(
            SeriesKey::parse(&"X".repeat(41)).unwrap_err().code(),
            "address.syntax"
        );
    }
}
