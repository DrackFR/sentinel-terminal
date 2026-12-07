//! AI-extracted KPI with mandatory provenance (Rule D5).

use crate::entity::OpenDataId;
use crate::error::CoreError;

/// Review state of an extracted KPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KpiReviewStatus {
    /// Produced by the extractor, not reviewed by a human.
    #[default]
    AutoExtracted,
    /// Confirmed by a human reviewer.
    HumanVerified,
}

/// KPI extracted from a document, carrying its full audit trail.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedKpi {
    pub entity: OpenDataId,
    pub metric: String,
    pub value: f64,
    pub unit: String,
    /// SHA-256 of the source file.
    pub source_file_hash: [u8; 32],
    /// Verbatim quote the value was read from.
    pub literal_quote: String,
    /// 1-based page number.
    pub page_number: u32,
    pub document_uri: String,
    pub review_status: KpiReviewStatus,
}

impl ExtractedKpi {
    /// Creates an [`KpiReviewStatus::AutoExtracted`] KPI; provenance fields are mandatory.
    #[allow(clippy::too_many_arguments)] // every provenance field is mandatory (Rule D5)
    pub fn auto_extracted(
        entity: OpenDataId,
        metric: impl Into<String>,
        value: f64,
        unit: impl Into<String>,
        source_file_hash: [u8; 32],
        literal_quote: impl Into<String>,
        page_number: u32,
        document_uri: impl Into<String>,
    ) -> Result<Self, CoreError> {
        let kpi = Self {
            entity,
            metric: metric.into(),
            value,
            unit: unit.into(),
            source_file_hash,
            literal_quote: literal_quote.into(),
            page_number,
            document_uri: document_uri.into(),
            review_status: KpiReviewStatus::AutoExtracted,
        };
        if kpi.literal_quote.trim().is_empty() {
            return Err(CoreError::identifier(
                "ExtractedKpi",
                "literal_quote is mandatory",
            ));
        }
        if kpi.document_uri.trim().is_empty() || kpi.metric.trim().is_empty() {
            return Err(CoreError::identifier(
                "ExtractedKpi",
                "metric and document_uri are mandatory",
            ));
        }
        if kpi.page_number == 0 {
            return Err(CoreError::identifier(
                "ExtractedKpi",
                "page_number is 1-based",
            ));
        }
        if kpi.source_file_hash == [0u8; 32] {
            return Err(CoreError::identifier(
                "ExtractedKpi",
                "source_file_hash is mandatory",
            ));
        }
        Ok(kpi)
    }

    /// Marks the KPI as confirmed by a human reviewer.
    pub fn mark_human_verified(&mut self) {
        self.review_status = KpiReviewStatus::HumanVerified;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn make(quote: &str, page: u32, hash: [u8; 32]) -> Result<ExtractedKpi, CoreError> {
        ExtractedKpi::auto_extracted(
            OpenDataId::parse("od:1").unwrap(),
            "net_debt",
            1.5e9,
            "BRL",
            hash,
            quote,
            page,
            "file:///r.pdf",
        )
    }

    #[test]
    fn provenance_is_mandatory_and_defaults_to_auto() {
        let mut kpi = make("Net debt was R$1.5bn", 12, [7; 32]).unwrap();
        assert_eq!(kpi.review_status, KpiReviewStatus::AutoExtracted);
        kpi.mark_human_verified();
        assert_eq!(kpi.review_status, KpiReviewStatus::HumanVerified);
        assert!(make("  ", 12, [7; 32]).is_err());
        assert!(make("q", 0, [7; 32]).is_err());
        assert!(make("q", 1, [0; 32]).is_err());
    }
}
