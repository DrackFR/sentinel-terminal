//! Live issuer fundamentals (vertical slice 2: EDGAR for US issuers, CVM for B3 issuers).
//!
//! Pure and deterministic. This module owns the domain rules of the slice; storage only
//! persists and filters the three datasets whose Arrow schemas live in [`arrow`]:
//!
//! - [`lines`]: the two frozen line maps (US-GAAP tag priority lists, CVM account code
//!   **and** normalized description).
//! - [`period`]: fiscal labels, Q4 and year-to-date differencing, trailing twelve months.
//! - [`version`]: publication classification (SPEC-0029 §4.3.3 cases 1-3) and the
//!   frozen `known_at_basis` literals (SPEC-0029 §4.2).
//! - [`statement`]: the `fa.statements` table, [`snapshot`]: the `ref.snapshot` fields.
//!
//! **Point in time (Rule D3).** Storage filters `known_at <= as_of` in SQL before any
//! "latest" selection. Every core function here that takes `as_of` also refuses an input
//! row known after it ([`FundamentalsError::FutureRowInInput`]), so a reader bug cannot
//! leak through core. A derived cell takes `known_at = max(inputs)`.
//!
//! **Identity (Rule D1).** Issuer rows are keyed by official registry identifiers only
//! ([`IssuerId`]: SEC CIK or CNPJ), never by a ticker.

pub mod analytics;
pub mod arrow;
pub mod lines;
pub mod period;
pub mod snapshot;
pub mod sqq;
pub mod statement;
pub mod version;

use thiserror::Error;

use crate::{Cnpj, CoreError, SecCik};

pub use analytics::{
    build_kpis, build_metrics, filings_schema, kpi_schema, list_filings, MetricSet, UNIT_MULTIPLE,
    UNIT_PCT, UNIT_PRICE,
};
pub use arrow::{
    company_profiles_schema, fa_statement_schema, fundamental_facts_schema, issuer_links_schema,
    ref_snapshot_schema, stored_schema, Fact, COMPANY_PROFILES_DATASET, FACTS_DATASET, INGESTED_AT,
    ISSUER_LINKS_DATASET, ROW_SHA256,
};
pub use lines::{Line, Market, Statement};
pub use period::{Freq, PeriodKey};
pub use snapshot::snapshot_fields;
pub use statement::build_statement;
pub use version::{
    classify, filing_key_cvm, filing_key_edgar, Classification, FundamentalsKnownAtBasis,
    IncomingPublication, KnownAtRule, PublicationStamp, StoredPublication,
};

/// `issuer_scheme` literal of a SEC Central Index Key.
pub const SCHEME_SEC_CIK: &str = "sec_cik";
/// `issuer_scheme` literal of a Brazilian CNPJ.
pub const SCHEME_CNPJ: &str = "cnpj";

/// Official registry identifier of an issuer (Rule D1, SPEC-0029 §4.1 extended with
/// `sec_cik`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum IssuerId {
    /// SEC Central Index Key, 10 zero-padded digits.
    SecCik(SecCik),
    /// Brazilian CNPJ, 14 upper-case characters without a mask.
    Cnpj(Cnpj),
}

impl IssuerId {
    /// The frozen `issuer_scheme` literal.
    #[must_use]
    pub fn scheme(&self) -> &'static str {
        match self {
            Self::SecCik(_) => SCHEME_SEC_CIK,
            Self::Cnpj(_) => SCHEME_CNPJ,
        }
    }

    /// The canonical `issuer_id` value.
    #[must_use]
    pub fn value(&self) -> &str {
        match self {
            Self::SecCik(cik) => cik.as_str(),
            Self::Cnpj(cnpj) => cnpj.as_str(),
        }
    }

    /// Parses a stored `(issuer_scheme, issuer_id)` pair. The value must already be
    /// canonical: a CIK with fewer than 10 digits or a masked CNPJ is refused, so a
    /// directory or SQL key built from it is unique.
    pub fn parse(scheme: &str, value: &str) -> Result<Self, FundamentalsError> {
        let issuer = match scheme {
            SCHEME_SEC_CIK => Self::SecCik(SecCik::parse(value)?),
            SCHEME_CNPJ => Self::Cnpj(Cnpj::parse(value)?),
            _ => return Err(FundamentalsError::InvalidInput("unknown issuer scheme")),
        };
        if issuer.value() != value {
            return Err(FundamentalsError::InvalidInput(
                "issuer id is not in canonical form",
            ));
        }
        Ok(issuer)
    }
}

/// Error of the fundamentals domain functions.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum FundamentalsError {
    /// An input row has `known_at > as_of` (Rule D3): a reader returned a future row.
    #[error("input row known after as_of")]
    FutureRowInInput,
    /// The issuer files a statement layout this slice does not map (banks, insurers,
    /// IFRS/20-F filers, non-USD US filers).
    #[error("statement layout not supported for this issuer")]
    UnsupportedLayout,
    /// Two different contents of one filing key share a 12-hex suffix (SPEC-0029
    /// §4.3.3 case 3). The capture fails closed.
    #[error("vintage id collision on a silent-revision suffix")]
    VintageIdCollision,
    /// Malformed input (missing column, wrong type, mismatched issuer, bad value).
    #[error("invalid fundamentals input: {0}")]
    InvalidInput(&'static str),
    /// Arrow failed to build an output batch.
    #[error("arrow error: {0}")]
    Arrow(String),
    /// A core identifier or timestamp failed validation.
    #[error(transparent)]
    Core(#[from] CoreError),
}

impl From<arrow_schema::ArrowError> for FundamentalsError {
    fn from(error: arrow_schema::ArrowError) -> Self {
        Self::Arrow(error.to_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn issuer_ids_are_canonical_registry_ids() {
        let cik = IssuerId::parse("sec_cik", "0000320193").unwrap();
        assert_eq!((cik.scheme(), cik.value()), ("sec_cik", "0000320193"));
        // A short CIK is valid for SecCik but not canonical as a stored key.
        assert!(IssuerId::parse("sec_cik", "320193").is_err());
        let cnpj = IssuerId::parse("cnpj", "33000167000101").unwrap();
        assert_eq!((cnpj.scheme(), cnpj.value()), ("cnpj", "33000167000101"));
        assert!(IssuerId::parse("cnpj", "33.000.167/0001-01").is_err());
        assert!(IssuerId::parse("ticker", "AAPL").is_err());
    }
}
