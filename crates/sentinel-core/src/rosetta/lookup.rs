//! Lookup contracts, resolution results and versioned records (SPEC-0025 §4.1.5–4.1.6).

use jiff::Timestamp;

use crate::datahub::AssetClass;
use crate::entity::{
    Cnpj, CurrencyCode, Cusip, CvmCode, EntityNode, ExchangeMic, Figi, InstrumentNode, Isin, Lei,
    OpenDataId, ResolutionState, SanctionsFlag, SecCik, Sedol,
};
use crate::error::CoreError;
use crate::provider::ProviderId;
use crate::rosetta::alias::{normalize_alias_symbol, AliasNamespace};
use crate::rosetta::evidence::ResolutionEvidence;
use crate::rosetta::exchange::{
    composite_for_exch_code, composite_for_mic, exch_code_level, local_exch_codes_for_mic,
    ExchCodeLevel, ExchangeToken, FigiExchCode,
};
use crate::rosetta::family::FigiFamily;
use crate::rosetta::gleif::{GleifParentLinks, GleifRegistrationStatus};
use crate::rosetta::store::EntityKey;

/// Hint identifying whether a lookup came from a user command or a vendor feed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LookupHint {
    /// User-facing lookup. `exchange: None` means unscoped (no exchange qualifier typed);
    /// `Some(ExchangeToken::Unknown)` means an unrecognized qualifier (returns `NotFound`
    /// with zero vendor calls).
    User { exchange: Option<ExchangeToken> },
    /// Vendor ingestion lookup (Rule D1).
    Vendor(ProviderId),
}

/// Classification of a lookup symbol in the frozen precedence order (§4.1.5):
/// `Figi -> Isin -> Cusip -> Sedol -> Ticker`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolClass {
    Figi,
    Isin,
    Cusip,
    Sedol,
    Ticker,
}

/// Why a remote resolution could not produce a definitive answer.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnavailableReason {
    RateLimited,
    Timeout,
    MissingCredential,
    Upstream,
}

/// Normalized point-in-time identity lookup request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityLookup {
    pub symbol: String,
    pub namespace_hint: LookupHint,
    pub asset_class: Option<AssetClass>,
    pub as_of: Timestamp,
}

impl IdentityLookup {
    /// Normalizes `raw_symbol` (trimmed, upper-case, 1–32 valid alias characters).
    pub fn new(
        raw_symbol: &str,
        namespace_hint: LookupHint,
        asset_class: Option<AssetClass>,
        as_of: Timestamp,
    ) -> Result<Self, CoreError> {
        let symbol = normalize_alias_symbol(raw_symbol)?;
        Ok(Self {
            symbol,
            namespace_hint,
            asset_class,
            as_of,
        })
    }

    /// Classifies `self.symbol` in the frozen order: Figi, Isin, Cusip, Sedol, Ticker.
    #[must_use]
    pub fn classify_symbol(&self) -> SymbolClass {
        if Figi::parse(&self.symbol).is_ok() {
            SymbolClass::Figi
        } else if Isin::parse(&self.symbol).is_ok() {
            SymbolClass::Isin
        } else if Cusip::parse(&self.symbol).is_ok() {
            SymbolClass::Cusip
        } else if Sedol::parse(&self.symbol).is_ok() {
            SymbolClass::Sedol
        } else {
            SymbolClass::Ticker
        }
    }

    /// Returns whether the lookup carries an `ExchangeToken::Unknown` qualifier,
    /// which MUST yield `NotFound` with zero vendor calls (§4.1.4).
    #[must_use]
    pub const fn has_unknown_exchange(&self) -> bool {
        matches!(
            self.namespace_hint,
            LookupHint::User {
                exchange: Some(ExchangeToken::Unknown)
            }
        )
    }

    /// Derives the concrete alias namespaces to consult for scoped lookups.
    ///
    /// For unscoped user lookups (`exchange: None`), returns an empty vector because the
    /// index consults its secondary identifier-scope or ticker-namespace index across all
    /// scopes instead.
    #[must_use]
    pub fn candidate_namespaces(&self) -> Vec<AliasNamespace> {
        let class = self.classify_symbol();
        match &self.namespace_hint {
            LookupHint::Vendor(provider) => match class {
                SymbolClass::Figi => vec![
                    AliasNamespace::FigiAlias,
                    AliasNamespace::Vendor(provider.clone()),
                ],
                _ => vec![AliasNamespace::Vendor(provider.clone())],
            },
            LookupHint::User { exchange } => match class {
                SymbolClass::Figi => vec![AliasNamespace::FigiAlias],
                SymbolClass::Isin | SymbolClass::Cusip | SymbolClass::Sedol => {
                    let scope = match exchange {
                        Some(ExchangeToken::Mic(mic)) => composite_for_mic(mic),
                        Some(ExchangeToken::FigiExch(code)) => composite_for_exch_code(code),
                        Some(ExchangeToken::Unknown) | None => None,
                    };
                    let scoped: Option<fn(FigiExchCode) -> AliasNamespace> = match class {
                        SymbolClass::Isin => Some(AliasNamespace::Isin),
                        SymbolClass::Cusip => Some(AliasNamespace::Cusip),
                        SymbolClass::Sedol => Some(AliasNamespace::Sedol),
                        SymbolClass::Figi | SymbolClass::Ticker => None,
                    };
                    match (scope, scoped) {
                        (Some(scope), Some(make)) => vec![make(scope)],
                        _ => Vec::new(),
                    }
                }
                SymbolClass::Ticker => match exchange {
                    Some(ExchangeToken::Unknown) | None => Vec::new(),
                    Some(ExchangeToken::Mic(mic)) => {
                        let mut out = Vec::with_capacity(5);
                        out.push(AliasNamespace::ExchangeTicker(mic.clone()));
                        if let Some(comp) = composite_for_mic(mic) {
                            out.push(AliasNamespace::FigiExchCode(comp));
                        }
                        for local in local_exch_codes_for_mic(mic) {
                            let ns = AliasNamespace::FigiExchCode(local);
                            if !out.contains(&ns) {
                                out.push(ns);
                            }
                        }
                        out
                    }
                    Some(ExchangeToken::FigiExch(code)) => {
                        let mut out = Vec::with_capacity(3);
                        out.push(AliasNamespace::FigiExchCode(code.clone()));
                        if let Some(ExchCodeLevel::Local { mic, composite }) = exch_code_level(code)
                        {
                            out.push(AliasNamespace::ExchangeTicker(mic));
                            let comp_ns = AliasNamespace::FigiExchCode(composite);
                            if !out.contains(&comp_ns) {
                                out.push(comp_ns);
                            }
                        }
                        out
                    }
                },
            },
        }
    }
}

/// Deterministic resolved identity.
///
/// Constructor-enforced invariant: `evidence.is_deterministic() == true` and `family`
/// satisfies CFR. `asset_class` is `None` when unknown and never guessed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedIdentity {
    pub family: FigiFamily,
    pub symbol_display: String,
    pub exchange: Option<ExchangeMic>,
    pub asset_class: Option<AssetClass>,
    pub issuer_lei: Option<Lei>,
    pub issuer_open_data_id: Option<OpenDataId>,
    pub evidence: ResolutionEvidence,
    pub known_at: Timestamp,
}

impl ResolvedIdentity {
    /// Constructs a [`ResolvedIdentity`], enforcing CFR and deterministic evidence.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        family: FigiFamily,
        symbol_display: String,
        exchange: Option<ExchangeMic>,
        asset_class: Option<AssetClass>,
        issuer_lei: Option<Lei>,
        issuer_open_data_id: Option<OpenDataId>,
        evidence: ResolutionEvidence,
        known_at: Timestamp,
    ) -> Result<Self, CoreError> {
        family.validate()?;
        if !evidence.is_deterministic() {
            return Err(CoreError::InvalidAdjustment(
                "ResolvedIdentity requires deterministic evidence".into(),
            ));
        }
        Ok(Self {
            family,
            symbol_display,
            exchange,
            asset_class,
            issuer_lei,
            issuer_open_data_id,
            evidence,
            known_at,
        })
    }
}

/// Result of an identity lookup. Only `Resolved` carries a canonical identity.
#[non_exhaustive]
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityResolution {
    Resolved(ResolvedIdentity),
    Ambiguous { candidates: u16 },
    NotFound,
    Unavailable { reason: UnavailableReason },
}

/// One immutable bitemporal version of an instrument record (§4.1.6).
///
/// Unlike frozen [`InstrumentNode`], `issuer_open_data_id` and `asset_class` are optional
/// so Rosetta never fabricates an OpenDataId or guesses an unmapped asset class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentRecord {
    pub family: FigiFamily,
    pub name: Option<String>,
    pub security_type: Option<String>,
    pub security_type2: Option<String>,
    pub isin: Option<Isin>,
    pub cusip: Option<Cusip>,
    pub sedol: Option<Sedol>,
    pub exchange: Option<ExchangeMic>,
    pub currency: Option<CurrencyCode>,
    pub asset_class: Option<AssetClass>,
    pub issuer_lei: Option<Lei>,
    pub issuer_open_data_id: Option<OpenDataId>,
    pub state: ResolutionState,
    pub source: ProviderId,
    pub known_at: Timestamp,
    pub superseded_known_at: Option<Timestamp>,
}

impl InstrumentRecord {
    /// Validates CFR and knowledge-time invariants.
    pub fn validate(&self) -> Result<(), CoreError> {
        self.family.validate()?;
        if let Some(sk) = self.superseded_known_at {
            if sk <= self.known_at {
                return Err(CoreError::InvalidAdjustment(
                    "instrument superseded_known_at must be strictly greater than known_at".into(),
                ));
            }
        }
        Ok(())
    }

    /// Knowledge-axis visibility check (`known_at <= as_of < superseded_known_at`).
    #[must_use]
    pub fn is_visible_as_of(&self, as_of: Timestamp) -> bool {
        self.known_at <= as_of && self.superseded_known_at.is_none_or(|s| s > as_of)
    }

    /// Converts to the frozen [`InstrumentNode`] ONLY when both `issuer_open_data_id`
    /// and `asset_class` are known. Never fabricates an `OpenDataId` or guesses a class.
    #[must_use]
    pub fn to_node(&self) -> Option<InstrumentNode> {
        let issuer = self.issuer_open_data_id.clone()?;
        let asset_class = self.asset_class?;
        Some(InstrumentNode {
            figi: self.family.canonical.clone(),
            issuer,
            isin: self.isin.clone(),
            cusip: self.cusip.clone(),
            sedol: self.sedol.clone(),
            exchange: self.exchange.clone(),
            currency: self.currency.clone(),
            asset_class,
            state: self.state,
        })
    }

    /// Compares domain payload ignoring bitemporal version bounds (`known_at`, `superseded_known_at`).
    #[must_use]
    pub fn same_payload(&self, other: &Self) -> bool {
        self.family == other.family
            && self.name == other.name
            && self.security_type == other.security_type
            && self.security_type2 == other.security_type2
            && self.isin == other.isin
            && self.cusip == other.cusip
            && self.sedol == other.sedol
            && self.exchange == other.exchange
            && self.currency == other.currency
            && self.asset_class == other.asset_class
            && self.issuer_lei == other.issuer_lei
            && self.issuer_open_data_id == other.issuer_open_data_id
            && self.state == other.state
            && self.source == other.source
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        self.family.approx_heap_bytes()
            + self.name.as_ref().map_or(0, String::capacity)
            + self.security_type.as_ref().map_or(0, String::capacity)
            + self.security_type2.as_ref().map_or(0, String::capacity)
            + self.isin.as_ref().map_or(0, |v| v.as_str().len())
            + self.cusip.as_ref().map_or(0, |v| v.as_str().len())
            + self.sedol.as_ref().map_or(0, |v| v.as_str().len())
            + self.exchange.as_ref().map_or(0, |v| v.as_str().len())
            + self.currency.as_ref().map_or(0, |v| v.as_str().len())
            + self.issuer_lei.as_ref().map_or(0, |v| v.as_str().len())
            + self
                .issuer_open_data_id
                .as_ref()
                .map_or(0, |v| v.as_str().len())
            + self.source.as_str().len()
    }
}

/// One immutable bitemporal version of a legal-entity profile (§4.1.6).
///
/// Unlike frozen [`EntityNode`], `open_data_id` is optional; at least one of
/// `open_data_id` or `lei` must be present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityProfile {
    pub entity_key: EntityKey,
    pub open_data_id: Option<OpenDataId>,
    pub lei: Option<Lei>,
    pub cnpj: Option<Cnpj>,
    pub cvm_code: Option<CvmCode>,
    pub sec_cik: Option<SecCik>,
    pub legal_name: String,
    pub jurisdiction: Option<String>,
    pub registration_status: Option<GleifRegistrationStatus>,
    pub parents: GleifParentLinks,
    pub sanctions: Option<SanctionsFlag>,
    pub state: ResolutionState,
    pub known_at: Timestamp,
    pub superseded_known_at: Option<Timestamp>,
}

impl EntityProfile {
    /// Validates identity and knowledge-time invariants.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.open_data_id.is_none() && self.lei.is_none() {
            return Err(CoreError::identifier(
                "EntityProfile",
                "at least one of open_data_id or lei must be present",
            ));
        }
        if let Some(sk) = self.superseded_known_at {
            if sk <= self.known_at {
                return Err(CoreError::InvalidAdjustment(
                    "entity superseded_known_at must be strictly greater than known_at".into(),
                ));
            }
        }
        Ok(())
    }

    /// Knowledge-axis visibility check (`known_at <= as_of < superseded_known_at`).
    #[must_use]
    pub fn is_visible_as_of(&self, as_of: Timestamp) -> bool {
        self.known_at <= as_of && self.superseded_known_at.is_none_or(|s| s > as_of)
    }

    /// Converts to frozen [`EntityNode`] ONLY when `open_data_id` is present.
    /// Sets `EntityNode.parent` to `parents.direct.relationship` (§4.1.6).
    #[must_use]
    pub fn to_node(&self) -> Option<EntityNode> {
        let open_data_id = self.open_data_id.clone()?;
        Some(EntityNode {
            open_data_id,
            lei: self.lei.clone(),
            cnpj: self.cnpj.clone(),
            cvm_code: self.cvm_code.clone(),
            sec_cik: self.sec_cik.clone(),
            legal_name: self.legal_name.clone(),
            parent: self.parents.direct.relationship.clone(),
            sanctions: self.sanctions.clone(),
            state: self.state,
        })
    }

    /// Compares domain payload ignoring bitemporal version bounds and operational fields.
    ///
    /// The GLEIF Level 2 `parents` are payload: a change of the direct or ultimate
    /// relationship or reporting exception is a payload change. The links' own `known_at`
    /// is ignored (it records when a link was learned, not what it says).
    #[must_use]
    pub fn same_payload(&self, other: &Self) -> bool {
        self.parents.same_links(&other.parents)
            && self.entity_key == other.entity_key
            && self.open_data_id == other.open_data_id
            && self.lei == other.lei
            && self.cnpj == other.cnpj
            && self.cvm_code == other.cvm_code
            && self.sec_cik == other.sec_cik
            && self.legal_name == other.legal_name
            && self.jurisdiction == other.jurisdiction
            && self.registration_status == other.registration_status
            && self.state == other.state
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        self.open_data_id.as_ref().map_or(0, |v| v.as_str().len())
            + self.lei.as_ref().map_or(0, |v| v.as_str().len())
            + self.cnpj.as_ref().map_or(0, |v| v.as_str().len())
            + self.cvm_code.as_ref().map_or(0, |v| v.as_str().len())
            + self.sec_cik.as_ref().map_or(0, |v| v.as_str().len())
            + self.legal_name.capacity()
            + self.jurisdiction.as_ref().map_or(0, String::capacity)
            + self
                .registration_status
                .as_ref()
                .map_or(0, GleifRegistrationStatus::approx_heap_bytes)
            + self.parents.approx_heap_bytes()
            + self.sanctions.as_ref().map_or(0, |s| s.source.capacity())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::entity::{ParentRelationType, ParentRelationship};
    use crate::rosetta::gleif::GleifParentLink;

    #[test]
    fn symbol_classification_follows_frozen_precedence() {
        let now = Timestamp::UNIX_EPOCH;
        let classify = |s: &str| {
            IdentityLookup::new(s, LookupHint::User { exchange: None }, None, now)
                .unwrap()
                .classify_symbol()
        };
        assert_eq!(classify("BBG000B9XRY4"), SymbolClass::Figi);
        assert_eq!(classify("US0378331005"), SymbolClass::Isin);
        assert_eq!(classify("037833100"), SymbolClass::Cusip);
        assert_eq!(classify("0263494"), SymbolClass::Sedol);
        assert_eq!(classify("PETR4"), SymbolClass::Ticker);
    }

    #[test]
    fn to_node_returns_none_without_open_data_id_and_carries_direct_parent() {
        let figi = Figi::parse("BBG000B9XRY4").unwrap();
        let rec = InstrumentRecord {
            family: FigiFamily::canonical_only(figi),
            name: Some("Apple".into()),
            security_type: Some("Common Stock".into()),
            security_type2: Some("Common Stock".into()),
            isin: None,
            cusip: None,
            sedol: None,
            exchange: None,
            currency: None,
            asset_class: Some(AssetClass::Eq),
            issuer_lei: Some(Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap()),
            issuer_open_data_id: None,
            state: ResolutionState::DeterministicVerified,
            source: ProviderId::new("openfigi").unwrap(),
            known_at: Timestamp::UNIX_EPOCH,
            superseded_known_at: None,
        };
        assert!(rec.to_node().is_none());

        let direct_lei = Lei::parse("5493001KJTIIGC8Y1R12").unwrap();
        let mut profile = EntityProfile {
            entity_key: EntityKey(1),
            open_data_id: None,
            lei: Some(Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap()),
            cnpj: None,
            cvm_code: None,
            sec_cik: None,
            legal_name: "Example Corp".into(),
            jurisdiction: Some("US".into()),
            registration_status: Some(GleifRegistrationStatus::Issued),
            parents: GleifParentLinks {
                direct: GleifParentLink {
                    relationship: ParentRelationship::KnownParent {
                        parent_lei: direct_lei.clone(),
                        relationship_type: ParentRelationType::DirectConsolidation,
                    },
                    reporting_exception: None,
                    known_at: Timestamp::UNIX_EPOCH,
                },
                ultimate: GleifParentLink::default(),
            },
            sanctions: None,
            state: ResolutionState::DeterministicVerified,
            known_at: Timestamp::UNIX_EPOCH,
            superseded_known_at: None,
        };
        assert!(profile.to_node().is_none());
        profile.open_data_id = Some(OpenDataId::parse("synthetic-od-0001").unwrap());
        let node = profile.to_node().unwrap();
        assert_eq!(
            node.parent,
            ParentRelationship::KnownParent {
                parent_lei: direct_lei,
                relationship_type: ParentRelationType::DirectConsolidation,
            }
        );
    }

    #[test]
    fn resolved_identity_rejects_non_deterministic_evidence() {
        let figi = Figi::parse("BBG000B9XRY4").unwrap();
        assert!(ResolvedIdentity::new(
            FigiFamily::canonical_only(figi),
            "AAPL".into(),
            None,
            None,
            None,
            None,
            ResolutionEvidence::FuzzyName { score_milli: 999 },
            Timestamp::UNIX_EPOCH,
        )
        .is_err());
    }
}
