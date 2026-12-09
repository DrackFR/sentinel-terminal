//! Sanctions screening records and point-in-time evaluation (SPEC-0025 §4.1.8).
//!
//! Only identifier-exact matches create a [`SanctionsFlag`]. "No deterministic hit" never
//! asserts clearance.

use jiff::Timestamp;

use crate::entity::{Lei, OpenDataId, SanctionsFlag, SanctionsStatus};
use crate::error::CoreError;

/// Required attribution line wherever OpenSanctions screening results render (§4.3.4).
pub const OPENSANCTIONS_ATTRIBUTION: &str = "OpenSanctions, CC BY-NC 4.0";

/// Entity subject of a screening record (never a natural person's name/PII).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ScreeningSubject {
    Lei(Lei),
    OpenData(OpenDataId),
}

impl ScreeningSubject {
    pub(crate) fn approx_heap_bytes(&self) -> usize {
        match self {
            Self::Lei(l) => l.as_str().len(),
            Self::OpenData(id) => id.as_str().len(),
        }
    }
}

/// Deterministic screening outcome.
///
/// Only `SanctionsStatus::Sanctioned` and `SanctionsStatus::PoliticallyExposed` are
/// permitted in [`ScreeningOutcome::DeterministicHit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreeningOutcome {
    DeterministicHit {
        status: SanctionsStatus,
        dataset: String,
        source_timestamp: Timestamp,
    },
    NoDeterministicHit {
        fuzzy_candidates: u16,
    },
}

impl ScreeningOutcome {
    /// Constructs a validated deterministic hit (`Sanctioned` or `PoliticallyExposed` only).
    pub fn deterministic_hit(
        status: SanctionsStatus,
        dataset: impl Into<String>,
        source_timestamp: Timestamp,
    ) -> Result<Self, CoreError> {
        if !matches!(
            status,
            SanctionsStatus::Sanctioned | SanctionsStatus::PoliticallyExposed
        ) {
            return Err(CoreError::InvalidAdjustment(
                "screening deterministic hit only permits Sanctioned or PoliticallyExposed".into(),
            ));
        }
        let dataset = dataset.into();
        if dataset.trim().is_empty() {
            return Err(CoreError::InvalidAdjustment(
                "screening hit dataset must not be empty".into(),
            ));
        }
        Ok(Self::DeterministicHit {
            status,
            dataset,
            source_timestamp,
        })
    }

    /// Validates invariants on an existing outcome.
    pub fn validate(&self) -> Result<(), CoreError> {
        if let Self::DeterministicHit {
            status, dataset, ..
        } = self
        {
            if !matches!(
                status,
                SanctionsStatus::Sanctioned | SanctionsStatus::PoliticallyExposed
            ) {
                return Err(CoreError::InvalidAdjustment(
                    "screening deterministic hit only permits Sanctioned or PoliticallyExposed"
                        .into(),
                ));
            }
            if dataset.trim().is_empty() {
                return Err(CoreError::InvalidAdjustment(
                    "screening hit dataset must not be empty".into(),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        match self {
            Self::DeterministicHit { dataset, .. } => dataset.capacity(),
            Self::NoDeterministicHit { .. } => 0,
        }
    }
}

/// Point-in-time screening record (append-only history, no natural-person PII).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreeningRecord {
    pub subject: ScreeningSubject,
    pub outcome: ScreeningOutcome,
    pub dataset_version: String,
    pub known_at: Timestamp,
}

impl ScreeningRecord {
    /// Validates invariants on this record.
    pub fn validate(&self) -> Result<(), CoreError> {
        self.outcome.validate()?;
        if self.dataset_version.trim().is_empty() {
            return Err(CoreError::InvalidAdjustment(
                "screening dataset_version must not be empty".into(),
            ));
        }
        Ok(())
    }

    /// Returns a [`SanctionsFlag`] ONLY for a deterministic hit (`Sanctioned` or
    /// `PoliticallyExposed`). Never constructs a clearance flag.
    #[must_use]
    pub fn effective_flag(&self) -> Option<SanctionsFlag> {
        match &self.outcome {
            ScreeningOutcome::DeterministicHit {
                status,
                dataset,
                source_timestamp,
            } if matches!(
                status,
                SanctionsStatus::Sanctioned | SanctionsStatus::PoliticallyExposed
            ) =>
            {
                Some(SanctionsFlag {
                    status: *status,
                    source: dataset.clone(),
                    source_timestamp: *source_timestamp,
                })
            }
            _ => None,
        }
    }

    pub(crate) fn approx_heap_bytes(&self) -> usize {
        self.subject.approx_heap_bytes()
            + self.outcome.approx_heap_bytes()
            + self.dataset_version.capacity()
    }
}

/// Evaluates the effective [`SanctionsFlag`] at `as_of` from the latest screening record
/// with `known_at <= as_of`.
#[must_use]
pub fn effective_flag_as_of(
    history: &[ScreeningRecord],
    as_of: Timestamp,
) -> Option<SanctionsFlag> {
    history
        .iter()
        .filter(|r| r.known_at <= as_of)
        .max_by_key(|r| r.known_at)
        .and_then(ScreeningRecord::effective_flag)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn effective_flag_is_point_in_time_and_deterministic_only() {
        let lei = Lei::parse("5493001KJTIIGC8Y1R12").unwrap();
        let t1 = ts("2025-01-01T00:00:00Z");
        let t2 = ts("2025-02-01T00:00:00Z");
        let t3 = ts("2025-03-01T00:00:00Z");
        let history = vec![
            ScreeningRecord {
                subject: ScreeningSubject::Lei(lei.clone()),
                outcome: ScreeningOutcome::NoDeterministicHit {
                    fuzzy_candidates: 3,
                },
                dataset_version: "synthetic_v1".into(),
                known_at: t1,
            },
            ScreeningRecord {
                subject: ScreeningSubject::Lei(lei.clone()),
                outcome: ScreeningOutcome::deterministic_hit(
                    SanctionsStatus::Sanctioned,
                    "synthetic_list",
                    t2,
                )
                .unwrap(),
                dataset_version: "synthetic_v2".into(),
                known_at: t2,
            },
            ScreeningRecord {
                subject: ScreeningSubject::Lei(lei),
                outcome: ScreeningOutcome::deterministic_hit(
                    SanctionsStatus::PoliticallyExposed,
                    "synthetic_pep",
                    t3,
                )
                .unwrap(),
                dataset_version: "synthetic_v3".into(),
                known_at: t3,
            },
        ];

        assert!(effective_flag_as_of(&history, ts("2024-12-31T00:00:00Z")).is_none());
        assert!(effective_flag_as_of(&history, t1).is_none());
        let at_t2 = effective_flag_as_of(&history, t2).unwrap();
        assert_eq!(at_t2.status, SanctionsStatus::Sanctioned);
        assert_eq!(at_t2.source, "synthetic_list");
        let at_t3 = effective_flag_as_of(&history, t3).unwrap();
        assert_eq!(at_t3.status, SanctionsStatus::PoliticallyExposed);
        assert_eq!(OPENSANCTIONS_ATTRIBUTION, "OpenSanctions, CC BY-NC 4.0");
    }
}
