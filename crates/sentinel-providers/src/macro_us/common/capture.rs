//! Capture and fetch-output structs (SPEC-0034 §4.4.1, §4.5.3).

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{MacroObservation, SeriesId};

use super::meta::{UsDiagnostics, UsSeriesMeta};

/// One parsed observation row prior to bitemporal folding (§4.4.1).
#[derive(Debug, Clone, PartialEq)]
pub struct UsRow {
    /// Economic reference period (first calendar day of period, §4.5.1).
    pub observation_date: Date,
    /// Native period string verbatim (§4.5.1).
    pub period_label: String,
    /// Observed value; `None` denotes a missing marker (never zero).
    pub value: Option<f64>,
    /// Preliminary flag (e.g. BLS footnote `P`).
    pub is_preliminary: bool,
    /// Publication key for `FrozenPerPublication` series (MTS report date, CFTC as-of date).
    pub pub_key: Option<Date>,
}

/// One capture of a single canonical series (§4.4.1).
#[derive(Debug, Clone, PartialEq)]
pub struct UsCapture {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// Completion instant of the last HTTP call of the capture.
    pub captured_at: Timestamp,
    /// Parsed rows of the capture.
    pub rows: Vec<UsRow>,
}

/// Full output returned by `fetch_many` on each connector (§4.5.3).
#[derive(Debug, Clone)]
pub struct UsFetchOutput {
    /// Canonical observations visible at `as_of`.
    pub observations: Vec<MacroObservation>,
    /// Capture retained for the host's incremental fold against stored open segments.
    pub capture: UsCapture,
    /// Per-series metadata (one per requested series).
    pub meta: Vec<UsSeriesMeta>,
    /// Parsing and folding diagnostics.
    pub diagnostics: UsDiagnostics,
    /// Capture completion instant (`C`).
    pub accessed_at: Timestamp,
}
