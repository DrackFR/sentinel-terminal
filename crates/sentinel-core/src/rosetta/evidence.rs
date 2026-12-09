//! Identifier kinds, resolution evidence and the deterministic promotion guard
//! (SPEC-0025 §4.1.3).

use crate::entity::ResolutionState;
use crate::error::CoreError;
use crate::provider::ProviderId;

/// Every identifier type named by Rosetta. Matches SPEC-0014 `id_type` (SA-4) exactly.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IdentifierKind {
    Ticker,
    Isin,
    Cnpj,
    Cusip,
    Sedol,
    Figi,
    Lei,
    CvmCode,
    SecCik,
    OpenDataId,
}

impl IdentifierKind {
    /// Frozen list of all 10 identifier kinds.
    pub const ALL: [Self; 10] = [
        Self::Ticker,
        Self::Isin,
        Self::Cnpj,
        Self::Cusip,
        Self::Sedol,
        Self::Figi,
        Self::Lei,
        Self::CvmCode,
        Self::SecCik,
        Self::OpenDataId,
    ];

    /// SPEC-0014 wire string (`id_type`).
    #[must_use]
    pub const fn as_id_type(self) -> &'static str {
        match self {
            Self::Ticker => "ticker",
            Self::Isin => "isin",
            Self::Cnpj => "cnpj",
            Self::Cusip => "cusip",
            Self::Sedol => "sedol",
            Self::Figi => "figi",
            Self::Lei => "lei",
            Self::CvmCode => "cvm_code",
            Self::SecCik => "sec_cik",
            Self::OpenDataId => "opendata_id",
        }
    }

    /// Exact, case-sensitive inverse of [`IdentifierKind::as_id_type`].
    #[must_use]
    pub fn from_id_type(s: &str) -> Option<Self> {
        match s {
            "ticker" => Some(Self::Ticker),
            "isin" => Some(Self::Isin),
            "cnpj" => Some(Self::Cnpj),
            "cusip" => Some(Self::Cusip),
            "sedol" => Some(Self::Sedol),
            "figi" => Some(Self::Figi),
            "lei" => Some(Self::Lei),
            "cvm_code" => Some(Self::CvmCode),
            "sec_cik" => Some(Self::SecCik),
            "opendata_id" => Some(Self::OpenDataId),
            _ => None,
        }
    }
}

/// Evidence supporting a resolution or explaining why it remains `Pending`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ResolutionEvidence {
    CanonicalInput,
    ExactIdentifier { id_type: IdentifierKind },
    TickerExchangeUnique,
    TickerGlobalUnique,
    VendorRule { provider: ProviderId },
    GleifIsinMapping,
    GleifRegisteredAs,
    OpenDataCrossReference { via: IdentifierKind },
    HumanConfirmed,
    AmbiguousCandidates { n: u16 },
    FuzzyName { score_milli: u16 },
    ConflictDetected,
}

impl ResolutionEvidence {
    /// Whether this evidence is deterministic and eligible to promote a link to
    /// [`ResolutionState::DeterministicVerified`].
    #[must_use]
    pub const fn is_deterministic(&self) -> bool {
        matches!(
            self,
            Self::CanonicalInput
                | Self::ExactIdentifier { .. }
                | Self::TickerExchangeUnique
                | Self::TickerGlobalUnique
                | Self::VendorRule { .. }
                | Self::GleifIsinMapping
                | Self::GleifRegisteredAs
                | Self::OpenDataCrossReference { .. }
                | Self::HumanConfirmed
        )
    }

    /// Canonical wire/storage representation.
    #[must_use]
    pub fn to_wire_str(&self) -> String {
        match self {
            Self::CanonicalInput => "canonical_input".to_owned(),
            Self::ExactIdentifier { id_type } => {
                format!("exact_identifier:{}", id_type.as_id_type())
            }
            Self::TickerExchangeUnique => "ticker_exchange_unique".to_owned(),
            Self::TickerGlobalUnique => "ticker_global_unique".to_owned(),
            Self::VendorRule { provider } => format!("vendor_rule:{}", provider.as_str()),
            Self::GleifIsinMapping => "gleif_isin_mapping".to_owned(),
            Self::GleifRegisteredAs => "gleif_registered_as".to_owned(),
            Self::OpenDataCrossReference { via } => {
                format!("opendata_cross_ref:{}", via.as_id_type())
            }
            Self::HumanConfirmed => "human_confirmed".to_owned(),
            Self::AmbiguousCandidates { n } => format!("ambiguous_candidates:{n}"),
            Self::FuzzyName { score_milli } => format!("fuzzy_name:{score_milli}"),
            Self::ConflictDetected => "conflict_detected".to_owned(),
        }
    }

    /// Parses the canonical wire/storage representation.
    pub fn from_wire_str(s: &str) -> Result<Self, CoreError> {
        match s {
            "canonical_input" => return Ok(Self::CanonicalInput),
            "ticker_exchange_unique" => return Ok(Self::TickerExchangeUnique),
            "ticker_global_unique" => return Ok(Self::TickerGlobalUnique),
            "gleif_isin_mapping" => return Ok(Self::GleifIsinMapping),
            "gleif_registered_as" => return Ok(Self::GleifRegisteredAs),
            "human_confirmed" => return Ok(Self::HumanConfirmed),
            "conflict_detected" => return Ok(Self::ConflictDetected),
            _ => {}
        }
        if let Some(rest) = s.strip_prefix("exact_identifier:") {
            let id_type = IdentifierKind::from_id_type(rest).ok_or_else(|| {
                CoreError::identifier("ResolutionEvidence", "unknown exact_identifier kind")
            })?;
            return Ok(Self::ExactIdentifier { id_type });
        }
        if let Some(rest) = s.strip_prefix("vendor_rule:") {
            let provider = ProviderId::new(rest)?;
            return Ok(Self::VendorRule { provider });
        }
        if let Some(rest) = s.strip_prefix("opendata_cross_ref:") {
            let via = IdentifierKind::from_id_type(rest).ok_or_else(|| {
                CoreError::identifier("ResolutionEvidence", "unknown opendata_cross_ref kind")
            })?;
            return Ok(Self::OpenDataCrossReference { via });
        }
        if let Some(rest) = s.strip_prefix("ambiguous_candidates:") {
            let n = rest.parse::<u16>().map_err(|_| {
                CoreError::identifier("ResolutionEvidence", "invalid ambiguous_candidates count")
            })?;
            return Ok(Self::AmbiguousCandidates { n });
        }
        if let Some(rest) = s.strip_prefix("fuzzy_name:") {
            let score_milli = rest.parse::<u16>().map_err(|_| {
                CoreError::identifier("ResolutionEvidence", "invalid fuzzy_name score")
            })?;
            return Ok(Self::FuzzyName { score_milli });
        }
        Err(CoreError::identifier(
            "ResolutionEvidence",
            "unrecognized evidence string",
        ))
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        match self {
            Self::VendorRule { provider } => provider.as_str().len(),
            _ => 0,
        }
    }
}

/// Deterministic promotion guard (frozen table, SPEC-0025 §4.1.3).
///
/// Non-deterministic evidence (`AmbiguousCandidates`, `FuzzyName`, `ConflictDetected`)
/// always yields [`ResolutionState::Pending`], regardless of input state or score.
/// Deterministic evidence promotes `Pending` to `DeterministicVerified`; `Rejected` stays
/// `Rejected` unless `HumanConfirmed`.
#[must_use]
pub fn promote(state: ResolutionState, evidence: &ResolutionEvidence) -> ResolutionState {
    if !evidence.is_deterministic() {
        return ResolutionState::Pending;
    }
    match (state, evidence) {
        (_, ResolutionEvidence::HumanConfirmed) => ResolutionState::DeterministicVerified,
        (ResolutionState::Rejected, _) => ResolutionState::Rejected,
        (ResolutionState::Pending | ResolutionState::DeterministicVerified, _) => {
            ResolutionState::DeterministicVerified
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn identifier_kind_all_round_trips_exact_spec_0014_strings() {
        let expected = [
            "ticker",
            "isin",
            "cnpj",
            "cusip",
            "sedol",
            "figi",
            "lei",
            "cvm_code",
            "sec_cik",
            "opendata_id",
        ];
        let actual: Vec<&str> = IdentifierKind::ALL.iter().map(|k| k.as_id_type()).collect();
        assert_eq!(actual, expected);
        for kind in IdentifierKind::ALL {
            let wire = kind.as_id_type();
            assert_eq!(IdentifierKind::from_id_type(wire), Some(kind));
            assert_eq!(
                IdentifierKind::from_id_type(&wire.to_ascii_uppercase()),
                None
            );
        }
        assert_eq!(IdentifierKind::from_id_type("unknown"), None);
    }

    #[test]
    fn promotion_table_tested_row_by_row() {
        let provider = ProviderId::new("brapi").unwrap();
        let deterministic = [
            ResolutionEvidence::CanonicalInput,
            ResolutionEvidence::ExactIdentifier {
                id_type: IdentifierKind::Isin,
            },
            ResolutionEvidence::TickerExchangeUnique,
            ResolutionEvidence::TickerGlobalUnique,
            ResolutionEvidence::VendorRule { provider },
            ResolutionEvidence::GleifIsinMapping,
            ResolutionEvidence::GleifRegisteredAs,
            ResolutionEvidence::OpenDataCrossReference {
                via: IdentifierKind::Lei,
            },
            ResolutionEvidence::HumanConfirmed,
        ];
        for ev in &deterministic {
            assert!(ev.is_deterministic(), "{ev:?}");
            assert_eq!(
                promote(ResolutionState::Pending, ev),
                ResolutionState::DeterministicVerified,
                "{ev:?}"
            );
            assert_eq!(
                promote(ResolutionState::DeterministicVerified, ev),
                ResolutionState::DeterministicVerified,
                "{ev:?}"
            );
            let from_rejected = promote(ResolutionState::Rejected, ev);
            if matches!(ev, ResolutionEvidence::HumanConfirmed) {
                assert_eq!(from_rejected, ResolutionState::DeterministicVerified);
            } else {
                assert_eq!(from_rejected, ResolutionState::Rejected, "{ev:?}");
            }
            assert_eq!(
                ResolutionEvidence::from_wire_str(&ev.to_wire_str()).unwrap(),
                *ev
            );
        }

        let non_deterministic = [
            ResolutionEvidence::AmbiguousCandidates { n: 2 },
            ResolutionEvidence::AmbiguousCandidates { n: 500 },
            ResolutionEvidence::FuzzyName { score_milli: 0 },
            ResolutionEvidence::FuzzyName { score_milli: 999 },
            ResolutionEvidence::FuzzyName { score_milli: 1000 },
            ResolutionEvidence::ConflictDetected,
        ];
        for ev in &non_deterministic {
            assert!(!ev.is_deterministic(), "{ev:?}");
            for state in [
                ResolutionState::Pending,
                ResolutionState::DeterministicVerified,
                ResolutionState::Rejected,
            ] {
                let out = promote(state, ev);
                assert_eq!(out, ResolutionState::Pending, "{state:?} + {ev:?}");
                assert_ne!(out, ResolutionState::DeterministicVerified);
            }
            assert_eq!(
                ResolutionEvidence::from_wire_str(&ev.to_wire_str()).unwrap(),
                *ev
            );
        }
    }
}
