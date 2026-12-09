//! GLEIF Level 1 status and Level 2 parent-relationship semantics (SPEC-0025 §4.1.7).
//!
//! Absence of a reported parent (`NoReportedParent`) never proves corporate independence.

use jiff::Timestamp;

use crate::entity::ParentRelationship;

/// GLEIF Level 1 registration status (`registration.status`).
/// A `Lapsed` LEI remains a valid identifier and is never deleted.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GleifRegistrationStatus {
    Issued,
    Lapsed,
    Retired,
    PendingTransfer,
    PendingArchival,
    Duplicate,
    Merged,
    Annulled,
    Other(String),
}

impl GleifRegistrationStatus {
    /// Parses a GLEIF `registration.status` string.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_uppercase().as_str() {
            "ISSUED" => Self::Issued,
            "LAPSED" => Self::Lapsed,
            "RETIRED" => Self::Retired,
            "PENDING_TRANSFER" => Self::PendingTransfer,
            "PENDING_ARCHIVAL" => Self::PendingArchival,
            "DUPLICATE" => Self::Duplicate,
            "MERGED" => Self::Merged,
            "ANNULLED" => Self::Annulled,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Canonical wire/storage representation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Issued => "ISSUED",
            Self::Lapsed => "LAPSED",
            Self::Retired => "RETIRED",
            Self::PendingTransfer => "PENDING_TRANSFER",
            Self::PendingArchival => "PENDING_ARCHIVAL",
            Self::Duplicate => "DUPLICATE",
            Self::Merged => "MERGED",
            Self::Annulled => "ANNULLED",
            Self::Other(s) => s.as_str(),
        }
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        match self {
            Self::Other(s) => s.capacity(),
            _ => 0,
        }
    }
}

/// GLEIF Level 2 reporting exception explaining why no parent is reported.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ParentReportingException {
    NaturalPersons,
    NonConsolidating,
    NoKnownPerson,
    NonPublic,
    BindingLegalCommitments,
    LegalObstacles,
    DisclosureDetrimental,
    DetrimentNotExcluded,
    ConsentNotObtained,
    Other(String),
}

impl ParentReportingException {
    /// Parses a GLEIF `exceptionReason` code.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_uppercase().as_str() {
            "NATURAL_PERSONS" => Self::NaturalPersons,
            "NON_CONSOLIDATING" => Self::NonConsolidating,
            "NO_KNOWN_PERSON" => Self::NoKnownPerson,
            "NON_PUBLIC" => Self::NonPublic,
            "BINDING_LEGAL_COMMITMENTS" => Self::BindingLegalCommitments,
            "LEGAL_OBSTACLES" => Self::LegalObstacles,
            "DISCLOSURE_DETRIMENTAL" => Self::DisclosureDetrimental,
            "DETRIMENT_NOT_EXCLUDED" => Self::DetrimentNotExcluded,
            "CONSENT_NOT_OBTAINED" => Self::ConsentNotObtained,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Canonical wire/storage representation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::NaturalPersons => "NATURAL_PERSONS",
            Self::NonConsolidating => "NON_CONSOLIDATING",
            Self::NoKnownPerson => "NO_KNOWN_PERSON",
            Self::NonPublic => "NON_PUBLIC",
            Self::BindingLegalCommitments => "BINDING_LEGAL_COMMITMENTS",
            Self::LegalObstacles => "LEGAL_OBSTACLES",
            Self::DisclosureDetrimental => "DISCLOSURE_DETRIMENTAL",
            Self::DetrimentNotExcluded => "DETRIMENT_NOT_EXCLUDED",
            Self::ConsentNotObtained => "CONSENT_NOT_OBTAINED",
            Self::Other(s) => s.as_str(),
        }
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        match self {
            Self::Other(s) => s.capacity(),
            _ => 0,
        }
    }
}

/// One level (direct or ultimate) of a GLEIF Level 2 parent link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GleifParentLink {
    pub relationship: ParentRelationship,
    pub reporting_exception: Option<ParentReportingException>,
    pub known_at: Timestamp,
}

impl Default for GleifParentLink {
    fn default() -> Self {
        Self {
            relationship: ParentRelationship::NoReportedParent,
            reporting_exception: None,
            known_at: Timestamp::UNIX_EPOCH,
        }
    }
}

impl GleifParentLink {
    pub(crate) fn approx_heap_bytes(&self) -> usize {
        let rel = match &self.relationship {
            ParentRelationship::KnownParent { parent_lei, .. } => parent_lei.as_str().len(),
            ParentRelationship::NoReportedParent => 0,
        };
        rel + self
            .reporting_exception
            .as_ref()
            .map_or(0, ParentReportingException::approx_heap_bytes)
    }
}

/// Direct and ultimate parent links of an entity.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GleifParentLinks {
    pub direct: GleifParentLink,
    pub ultimate: GleifParentLink,
}

/// What Rosetta can conclude about corporate independence.
/// `Unknown` is the ONLY variant: Rosetta can never prove independence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IndependenceKnowledge {
    Unknown,
}

impl GleifParentLinks {
    /// Always [`IndependenceKnowledge::Unknown`]: absence of a reported parent or presence
    /// of a reporting exception never proves corporate independence.
    #[must_use]
    pub const fn independence(&self) -> IndependenceKnowledge {
        IndependenceKnowledge::Unknown
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        self.direct.approx_heap_bytes() + self.ultimate.approx_heap_bytes()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::entity::{Lei, ParentRelationType};

    #[test]
    fn default_parent_links_and_independence_semantics() {
        let def = GleifParentLinks::default();
        assert_eq!(
            def.direct.relationship,
            ParentRelationship::NoReportedParent
        );
        assert_eq!(
            def.ultimate.relationship,
            ParentRelationship::NoReportedParent
        );
        assert!(def.direct.reporting_exception.is_none());
        assert!(def.ultimate.reporting_exception.is_none());
        assert_eq!(def.independence(), IndependenceKnowledge::Unknown);
        assert!(!def.direct.relationship.proves_independence());
        assert!(!def.ultimate.relationship.proves_independence());

        let with_exc = GleifParentLinks {
            direct: GleifParentLink {
                relationship: ParentRelationship::KnownParent {
                    parent_lei: Lei::parse("5493001KJTIIGC8Y1R12").unwrap(),
                    relationship_type: ParentRelationType::DirectConsolidation,
                },
                reporting_exception: None,
                known_at: Timestamp::UNIX_EPOCH,
            },
            ultimate: GleifParentLink {
                relationship: ParentRelationship::NoReportedParent,
                reporting_exception: Some(ParentReportingException::NaturalPersons),
                known_at: Timestamp::UNIX_EPOCH,
            },
        };
        assert_eq!(with_exc.independence(), IndependenceKnowledge::Unknown);
    }
}
