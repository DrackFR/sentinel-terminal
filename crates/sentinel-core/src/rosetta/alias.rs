//! Point-in-time aliases and bitemporal versions (Rule D3, SPEC-0025 §4.1.2).

use jiff::Timestamp;

use crate::entity::{Cusip, ExchangeMic, Figi, Isin, ResolutionState, Sedol, VendorTickerMapping};
use crate::error::CoreError;
use crate::provider::ProviderId;
use crate::rosetta::evidence::{IdentifierKind, ResolutionEvidence};
use crate::rosetta::exchange::{is_composite_exch_code, FigiExchCode};

/// Namespace of a point-in-time alias.
///
/// Identifier namespaces (`Isin`, `Cusip`, `Sedol`) MUST be scoped by a Table B composite
/// [`FigiExchCode`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AliasNamespace {
    Vendor(ProviderId),
    ExchangeTicker(ExchangeMic),
    FigiExchCode(FigiExchCode),
    Isin(FigiExchCode),
    Cusip(FigiExchCode),
    Sedol(FigiExchCode),
    FigiAlias,
}

impl AliasNamespace {
    /// Validates namespace invariants (identifier scopes must be Table B composites).
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::Isin(c) | Self::Cusip(c) | Self::Sedol(c) => {
                if !is_composite_exch_code(c) {
                    return Err(CoreError::identifier(
                        "AliasNamespace",
                        "identifier alias scope must be a Table B composite exchCode",
                    ));
                }
                Ok(())
            }
            Self::Vendor(_) | Self::ExchangeTicker(_) | Self::FigiExchCode(_) | Self::FigiAlias => {
                Ok(())
            }
        }
    }

    /// Whether this namespace is an immutable identifier namespace (never supersedes on conflict).
    #[must_use]
    pub const fn is_identifier(&self) -> bool {
        matches!(
            self,
            Self::Isin(_) | Self::Cusip(_) | Self::Sedol(_) | Self::FigiAlias
        )
    }

    /// Whether this namespace is a mutable ticker namespace (newer deterministic mapping supersedes).
    #[must_use]
    pub const fn is_ticker(&self) -> bool {
        matches!(
            self,
            Self::Vendor(_) | Self::ExchangeTicker(_) | Self::FigiExchCode(_)
        )
    }

    /// Returns `(IdentifierKind, composite_scope)` for scoped identifier namespaces.
    #[must_use]
    pub fn identifier_scope(&self) -> Option<(IdentifierKind, &FigiExchCode)> {
        match self {
            Self::Isin(c) => Some((IdentifierKind::Isin, c)),
            Self::Cusip(c) => Some((IdentifierKind::Cusip, c)),
            Self::Sedol(c) => Some((IdentifierKind::Sedol, c)),
            _ => None,
        }
    }

    /// Canonical wire/storage encoding matching the SQLite schema (`§4.4.2`).
    #[must_use]
    pub fn to_wire_str(&self) -> String {
        match self {
            Self::Vendor(p) => format!("vendor:{}", p.as_str()),
            Self::ExchangeTicker(m) => format!("mic:{}", m.as_str()),
            Self::FigiExchCode(c) => format!("exch:{}", c.as_str()),
            Self::Isin(c) => format!("isin:{}", c.as_str()),
            Self::Cusip(c) => format!("cusip:{}", c.as_str()),
            Self::Sedol(c) => format!("sedol:{}", c.as_str()),
            Self::FigiAlias => "figi".to_owned(),
        }
    }

    /// Parses the canonical wire/storage encoding and validates composite scope rules.
    pub fn from_wire_str(s: &str) -> Result<Self, CoreError> {
        if s == "figi" {
            return Ok(Self::FigiAlias);
        }
        let Some((prefix, rest)) = s.split_once(':') else {
            return Err(CoreError::identifier(
                "AliasNamespace",
                "missing namespace prefix or scope",
            ));
        };
        let ns = match prefix {
            "vendor" => Self::Vendor(ProviderId::new(rest)?),
            "mic" => Self::ExchangeTicker(ExchangeMic::parse(rest)?),
            "exch" => Self::FigiExchCode(FigiExchCode::parse(rest)?),
            "isin" => Self::Isin(FigiExchCode::parse(rest)?),
            "cusip" => Self::Cusip(FigiExchCode::parse(rest)?),
            "sedol" => Self::Sedol(FigiExchCode::parse(rest)?),
            _ => {
                return Err(CoreError::identifier(
                    "AliasNamespace",
                    "unknown alias namespace prefix",
                ));
            }
        };
        ns.validate()?;
        Ok(ns)
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        match self {
            Self::Vendor(p) => p.as_str().len(),
            Self::ExchangeTicker(m) => m.as_str().len(),
            Self::FigiExchCode(c) | Self::Isin(c) | Self::Cusip(c) | Self::Sedol(c) => {
                c.as_str().len()
            }
            Self::FigiAlias => 0,
        }
    }
}

/// Stable lineage id shared by every bitemporal version of one logical alias.
/// Assigned by core (`AliasLineage::compute`), never by storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AliasLineage(pub u64);

impl AliasLineage {
    /// Deterministic 63-bit FNV-1a hash of `(namespace, symbol, canonical_figi, valid_from)`.
    /// Always non-negative when cast to SQLite `i64`.
    #[must_use]
    pub fn compute(
        namespace: &AliasNamespace,
        symbol: &str,
        canonical_figi: &Figi,
        valid_from: Timestamp,
    ) -> Self {
        const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut h = OFFSET;
        let mut feed = |bytes: &[u8]| {
            for &b in bytes {
                h ^= u64::from(b);
                h = h.wrapping_mul(PRIME);
            }
            h ^= 0xff;
            h = h.wrapping_mul(PRIME);
        };
        feed(namespace.to_wire_str().as_bytes());
        feed(symbol.as_bytes());
        feed(canonical_figi.as_str().as_bytes());
        feed(&valid_from.as_nanosecond().to_le_bytes());
        Self(h & 0x7fff_ffff_ffff_ffff)
    }
}

/// Normalizes an alias symbol: trimmed, ASCII upper-case, 1–32 chars of `[A-Z0-9.\-_/ ]`.
pub fn normalize_alias_symbol(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err(CoreError::identifier(
            "AliasSymbol",
            "must be 1-32 characters after trimming",
        ));
    }
    let upper = trimmed.to_ascii_uppercase();
    let ok = upper.bytes().all(|b| {
        b.is_ascii_uppercase()
            || b.is_ascii_digit()
            || matches!(b, b'.' | b'-' | b'_' | b'/' | b' ')
    });
    if !ok {
        return Err(CoreError::identifier(
            "AliasSymbol",
            "must contain only [A-Z0-9.-_/ ]",
        ));
    }
    Ok(upper)
}

/// One immutable bitemporal version of an alias mapping.
#[derive(Debug, Clone, PartialEq)]
pub struct TickerAlias {
    pub lineage: AliasLineage,
    pub namespace: AliasNamespace,
    pub symbol: String,
    pub canonical_figi: Figi,
    pub valid_from: Timestamp,
    pub valid_to: Option<Timestamp>,
    pub known_at: Timestamp,
    pub superseded_known_at: Option<Timestamp>,
    pub state: ResolutionState,
    pub evidence: ResolutionEvidence,
    pub confidence: Option<f32>,
    pub source: ProviderId,
}

impl TickerAlias {
    /// Validates every domain and bitemporal invariant (§4.1.2).
    pub fn validate(&self) -> Result<(), CoreError> {
        self.namespace.validate()?;
        let normalized = normalize_alias_symbol(&self.symbol)?;
        if normalized != self.symbol {
            return Err(CoreError::identifier(
                "TickerAlias",
                "symbol must be normalized (trimmed, upper-case)",
            ));
        }
        match &self.namespace {
            AliasNamespace::Isin(_) => {
                Isin::parse(&self.symbol)?;
            }
            AliasNamespace::Cusip(_) => {
                Cusip::parse(&self.symbol)?;
            }
            AliasNamespace::Sedol(_) => {
                Sedol::parse(&self.symbol)?;
            }
            AliasNamespace::FigiAlias => {
                Figi::parse(&self.symbol)?;
            }
            AliasNamespace::Vendor(_)
            | AliasNamespace::ExchangeTicker(_)
            | AliasNamespace::FigiExchCode(_) => {}
        }
        if let Some(vt) = self.valid_to {
            if vt <= self.valid_from {
                return Err(CoreError::InvalidAdjustment(
                    "alias valid_to must be strictly greater than valid_from".into(),
                ));
            }
        }
        if let Some(sk) = self.superseded_known_at {
            if sk <= self.known_at {
                return Err(CoreError::InvalidAdjustment(
                    "alias superseded_known_at must be strictly greater than known_at".into(),
                ));
            }
        }
        if let Some(c) = self.confidence {
            if !c.is_finite() || !(0.0..=1.0).contains(&c) {
                return Err(CoreError::InvalidAdjustment(
                    "alias confidence must be finite and in [0, 1]".into(),
                ));
            }
        }
        if self.state == ResolutionState::DeterministicVerified {
            if self.confidence.is_some() {
                return Err(CoreError::InvalidAdjustment(
                    "verified alias must have confidence == None".into(),
                ));
            }
            if !self.evidence.is_deterministic() {
                return Err(CoreError::InvalidAdjustment(
                    "verified alias must carry deterministic evidence".into(),
                ));
            }
        }
        Ok(())
    }

    /// Two-axis bitemporal visibility check (no look-ahead):
    /// `known_at <= as_of && (superseded_known_at > as_of)` AND
    /// `valid_from <= as_of && (valid_to > as_of)`.
    #[must_use]
    pub fn is_visible_as_of(&self, as_of: Timestamp) -> bool {
        self.known_at <= as_of
            && self.superseded_known_at.is_none_or(|s| s > as_of)
            && self.valid_from <= as_of
            && self.valid_to.is_none_or(|v| v > as_of)
    }

    /// Whether this is the current (unsuperseded) version of its lineage.
    #[must_use]
    pub const fn is_current(&self) -> bool {
        self.superseded_known_at.is_none()
    }

    /// Converts a `Vendor` alias to the frozen [`VendorTickerMapping`] contract.
    #[must_use]
    pub fn to_vendor_mapping(&self) -> Option<VendorTickerMapping> {
        let AliasNamespace::Vendor(provider) = &self.namespace else {
            return None;
        };
        Some(VendorTickerMapping {
            provider: provider.clone(),
            vendor_symbol: self.symbol.clone(),
            figi: self.canonical_figi.clone(),
            confidence: self.confidence,
            state: self.state,
        })
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        self.namespace.approx_heap_bytes()
            + self.symbol.capacity()
            + self.canonical_figi.as_str().len()
            + self.evidence.approx_heap_bytes()
            + self.source.as_str().len()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn identifier_namespace_rejects_local_scope() {
        let uw = FigiExchCode::parse("UW").unwrap();
        let us = FigiExchCode::parse("US").unwrap();
        assert!(AliasNamespace::Isin(uw.clone()).validate().is_err());
        assert!(AliasNamespace::Cusip(uw.clone()).validate().is_err());
        assert!(AliasNamespace::Sedol(uw).validate().is_err());
        assert!(AliasNamespace::Isin(us.clone()).validate().is_ok());
        assert!(AliasNamespace::from_wire_str("isin:UW").is_err());
        assert!(AliasNamespace::from_wire_str("isin").is_err());
        assert_eq!(
            AliasNamespace::from_wire_str("isin:US").unwrap(),
            AliasNamespace::Isin(us)
        );
    }

    #[test]
    fn alias_visibility_enforces_both_axes() {
        let t1 = ts("2022-01-01T00:00:00Z");
        let t2 = ts("2022-06-09T00:00:00Z");
        let t3 = ts("2022-06-10T00:00:00Z");
        let figi = Figi::parse("BBG000MM2P62").unwrap();
        let ns = AliasNamespace::FigiExchCode(FigiExchCode::parse("US").unwrap());
        let lineage = AliasLineage::compute(&ns, "FB", &figi, t1);
        let v1 = TickerAlias {
            lineage,
            namespace: ns.clone(),
            symbol: "FB".into(),
            canonical_figi: figi.clone(),
            valid_from: t1,
            valid_to: None,
            known_at: t1,
            superseded_known_at: Some(t3),
            state: ResolutionState::DeterministicVerified,
            evidence: ResolutionEvidence::TickerExchangeUnique,
            confidence: None,
            source: ProviderId::new("openfigi").unwrap(),
        };
        v1.validate().unwrap();
        assert!(v1.is_visible_as_of(t2));
        assert!(!v1.is_visible_as_of(t3));

        let v2 = TickerAlias {
            valid_to: Some(t2),
            known_at: t3,
            superseded_known_at: None,
            ..v1
        };
        v2.validate().unwrap();
        assert!(!v2.is_visible_as_of(t2));
        assert!(!v2.is_visible_as_of(t3));
    }
}
