//! `SQQ` (SQuant Query) host ops (SQuant batch SQ-2, SPEC-0015 M2/M3 lean).
//!
//! The desktop sends SQQ text; the host compiles it (`sentinel-squant`), refreshes the
//! stored data it needs through its own provider paths, runs the plan read-only over the
//! analytical store with the query's `as_of` ceiling (Rule D3) and answers with an Arrow
//! IPC stream (Rule S3). The stream travels base64-encoded inside the JSON reply because
//! `SHP1` frames are JSON; the reply is capped at [`MAX_SQQ_ARROW_BYTES`].
//!
//! All four ops are Desktop only.

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// `squant.query.run`: compile, ingest on demand and run one query.
pub const OP_SQUANT_QUERY_RUN: &str = "squant.query.run";
/// `squant.query.validate`: compile only; errors with spans.
pub const OP_SQUANT_QUERY_VALIDATE: &str = "squant.query.validate";
/// `squant.catalog.fields`: the field catalog (`squant.fields.v1`) plus data availability.
pub const OP_SQUANT_CATALOG_FIELDS: &str = "squant.catalog.fields";
/// `squant.catalog.functions`: the function registry (`squant.functions.v1`).
pub const OP_SQUANT_CATALOG_FUNCTIONS: &str = "squant.catalog.functions";

/// Largest SQQ text (the compiler's own cap is 64 KiB; this is the wire cap).
pub const MAX_SQQ_TEXT_BYTES: usize = 64 * 1024;
/// Largest Arrow IPC result (before base64) carried in one reply.
pub const MAX_SQQ_ARROW_BYTES: usize = 2_900_000;
/// Listing hints per request.
pub const MAX_SQQ_LISTINGS: usize = 64;

/// A listing hint: lets the host refresh a FIGI's bars and fundamentals through the
/// same provider paths the desktop panels use (`provider.trigger_sync`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SqqListingDto {
    pub figi: String,
    pub ticker: String,
    pub exchange: String,
}

/// `squant.query.run` / `squant.query.validate` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SqqQueryReq {
    /// SQQ text.
    pub text: String,
    /// RFC 3339 UTC instant; overrides nothing: it must equal the text's `as_of` when both
    /// are given (`E302`), and supplies it when the text has none.
    #[serde(default)]
    pub as_of: Option<String>,
    /// Refresh missing stored data through the provider paths before running (run only).
    #[serde(default = "default_true")]
    pub ingest: bool,
    /// Optional listing hints for the FIGIs of the query.
    #[serde(default)]
    pub listings: Vec<SqqListingDto>,
}

fn default_true() -> bool {
    true
}

impl SqqQueryReq {
    /// Bounds checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.text.trim().is_empty() || self.text.len() > MAX_SQQ_TEXT_BYTES {
            return Err(CoreError::InvalidPayload(
                "squant.query: text must be 1..64 KiB".into(),
            ));
        }
        if self.as_of.as_ref().is_some_and(|a| a.len() > 64) {
            return Err(CoreError::InvalidPayload("squant.query: bad as_of".into()));
        }
        if self.listings.len() > MAX_SQQ_LISTINGS
            || self
                .listings
                .iter()
                .any(|l| l.figi.len() > 16 || l.ticker.len() > 32 || l.exchange.len() > 8)
        {
            return Err(CoreError::InvalidPayload(
                "squant.query: bad listings".into(),
            ));
        }
        Ok(())
    }
}

/// One compile or "no data source" error, with its span in the query text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqqErrorDto {
    /// `E101`…, or `NO_DATA_SOURCE`, `EXECUTION`, `RESULT_TOO_LARGE`.
    pub code: String,
    /// Variant name (`UnknownField`, …).
    pub name: String,
    pub message: String,
    #[serde(default)]
    pub hint: Option<String>,
    /// Byte offsets `[start, end)` in the text (0, 0 when the error has no position).
    pub start: u32,
    pub end: u32,
    /// 1-based line and column of `start`.
    pub line: u32,
    pub col: u32,
}

/// One output column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqqColumnDto {
    pub name: String,
    /// Arrow type (`Float64`, `Utf8`, `Date32`, …).
    pub data_type: String,
}

/// `squant.query.validate` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqqValidateResp {
    pub ok: bool,
    pub errors: Vec<SqqErrorDto>,
    /// Canonical SQQ text of a valid query.
    #[serde(default)]
    pub canonical: Option<String>,
    /// `explain` text (SQL, PIT predicates, datasets) of a valid query.
    #[serde(default)]
    pub explain: Option<String>,
    pub columns: Vec<SqqColumnDto>,
    /// Datasets the query reads.
    pub datasets: Vec<String>,
}

/// What the on-demand refresh did for one FIGI or series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqqIngestNoteDto {
    /// FIGI or macro region.
    pub key: String,
    /// `ohlcv`, `fundamentals` or `macro`.
    pub dataset: String,
    /// `fresh`, `refreshed`, `pending` (still running at the deadline), `skipped` (no
    /// listing known) or a host refusal code.
    pub state: String,
}

/// `squant.query.run` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqqRunResp {
    pub ok: bool,
    pub errors: Vec<SqqErrorDto>,
    /// Hex `query_hash`.
    #[serde(default)]
    pub query_hash: Option<String>,
    /// The effective `as_of` (RFC 3339 UTC).
    #[serde(default)]
    pub as_of: Option<String>,
    pub columns: Vec<SqqColumnDto>,
    pub rows: u64,
    /// Arrow IPC stream, base64 (standard alphabet, padded). Empty on error.
    pub arrow_ipc_b64: String,
    pub datasets: Vec<String>,
    /// Greatest knowledge instant among the admitted rows (RFC 3339 UTC), when known.
    #[serde(default)]
    pub max_known_at: Option<String>,
    pub ingest: Vec<SqqIngestNoteDto>,
    #[serde(default)]
    pub explain: Option<String>,
    pub elapsed_ms: u64,
}

/// Availability of one dataset in this store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqqDatasetDto {
    pub name: String,
    /// `stored` (data present), `on_demand` (filled by the host's providers when a query
    /// needs it) or `no_source` (no writer in Sentinel yet).
    pub state: String,
}

/// `squant.catalog.fields` / `squant.catalog.functions` answer: the catalog JSON as
/// emitted by `sentinel-squant` (`squant.fields.v1` / `squant.functions.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqqCatalogResp {
    pub version: String,
    pub catalog_json: String,
    pub datasets: Vec<SqqDatasetDto>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn request_bounds() {
        let ok = SqqQueryReq {
            text: "universe ids(\"FIGI:BBG000B9XRY4\") | select c = px.close | as_of 2024-01-02"
                .into(),
            as_of: None,
            ingest: true,
            listings: vec![],
        };
        assert!(ok.validate().is_ok());
        let empty = SqqQueryReq {
            text: "  ".into(),
            ..ok.clone()
        };
        assert!(empty.validate().is_err());
        let huge = SqqQueryReq {
            text: "x".repeat(MAX_SQQ_TEXT_BYTES + 1),
            ..ok.clone()
        };
        assert!(huge.validate().is_err());
        assert!(default_true());
    }
}
