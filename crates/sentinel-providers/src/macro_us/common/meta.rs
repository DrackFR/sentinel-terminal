//! Series metadata, redistribution classification, attribution strings and diagnostics
//! (SPEC-0034 §4.5.3, §4.5.4, Rule D5).

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{ProviderId, SeriesId};

use super::attribution::RevisionClass;
use super::ids::{CftcReport, CftcVariant};
use super::period::UsFrequency;
use super::release::ReleaseProgramId;
use crate::global::time::new_york_tz;

/// Verbatim BLS API Terms of Service disclaimer (§4.5.4).
pub const BLS_NOTICE: &str = "BLS.gov cannot vouch for the data or analyses derived from these data after the data have been retrieved from BLS.gov.";

/// Verbatim BEA Data API non-endorsement notice (§4.5.4).
pub const BEA_NOTICE: &str = "This product uses the Bureau of Economic Analysis (BEA) Data API but is not endorsed or certified by BEA.";

/// Per-series redistribution class (Rule S6, §4.5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RedistributionClass {
    /// US public domain requiring source attribution.
    PublicDomainAttribution,
    /// Unrestricted export allowed (FiscalData).
    Allowed,
    /// Third-party rights apply (display-only; never exported in bulk).
    ThirdPartyRestricted,
    /// Provenance could not be confirmed; export denied as for restricted.
    Unverified,
}

/// Seasonal adjustment indicator (§4.5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Seasonal {
    /// Seasonally adjusted.
    Adjusted,
    /// Not seasonally adjusted.
    NotAdjusted,
    /// Not reported by the source endpoint.
    Unknown,
}

/// Structured provenance and caveat notes attached to [`UsSeriesMeta`] (§4.5.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaNote {
    /// BEA `NIUnderlyingDetail` series carry lower quality than published aggregates.
    UnderlyingDetailLowerQuality,
    /// BEA `METRIC_NAME` metadata string.
    BeaMetricName(String),
    /// BEA `NoteRef` / `Notes` provenance text.
    BeaSourceNote(String),
    /// FiscalData Average Interest Rates totals exclude TIPS and FRN.
    TotalsExcludeTipsFrn,
    /// FiscalData MTS deficit/surplus sign convention: positive = deficit.
    DeficitPositive,
    /// FiscalData Debt to the Penny had mixed frequency before 2005-04-04.
    DtpMixedFrequencyBefore2005,
    /// FiscalData DTS excludes pre-2008 TT&L balances.
    DtsTtlExcludedBefore2008,
    /// CFTC combined report (`fc`) uses exchange delta-adjusted options.
    OptionsDeltaAdjusted,
    /// CFTC contract market name history (`first_as_of`, `name`).
    CftcContractName {
        /// First as-of date on which this name appeared in the capture.
        first_as_of: Date,
        /// `market_and_exchange_names` text.
        name: String,
    },
    /// CFTC report row with an as-of weekday other than Tuesday.
    CftcNonTuesdayAsOf(Date),
    /// EIA attribution month fell back to `accessed_at` UTC (§4.5.4).
    AttributionMonthIsAccessMonth,
    /// EIA resolved v2 route provenance.
    EiaRoute(String),
    /// EIA echoed `request.command` provenance.
    EiaCommand(String),
}

/// Series-level provenance and licence metadata (§4.5.3, Rule D5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsSeriesMeta {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// Provider id.
    pub provider: ProviderId,
    /// Human label from the source, else the native id.
    pub label: String,
    /// Native unit string; values are never rescaled.
    pub unit: Option<String>,
    /// BEA `UNIT_MULT` (`value = DataValue * 10^UNIT_MULT`); stored values are `DataValue`.
    pub unit_mult: Option<i8>,
    /// Series frequency.
    pub frequency: UsFrequency,
    /// Seasonal adjustment state.
    pub seasonal: Seasonal,
    /// Release calendar programs governing this series.
    pub programs: Vec<ReleaseProgramId>,
    /// Revision model (`Revisable` or `FrozenPerPublication`).
    pub revision_class: RevisionClass,
    /// Per-series redistribution class.
    pub redistribution: RedistributionClass,
    /// Rendered attribution string (§4.5.4).
    pub attribution: String,
    /// Mandatory legal notice (BEA non-endorsement; BLS disclaimer).
    pub notice: Option<&'static str>,
    /// `true` for Sentinel-derived series (CFTC `net`, `net_pct_oi`).
    pub derived: bool,
    /// Caveat and provenance notes.
    pub notes: Vec<MetaNote>,
    /// Loggable URL (`scheme://host/path`, never a query string).
    pub source_endpoint: String,
}

/// Counters emitted by parsing and folding (§4.5.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsDiagnostics {
    /// Total vendor rows inspected.
    pub rows_in: u32,
    /// Count of missing values per vendor marker string.
    pub missing: BTreeMap<String, u32>,
    /// Count of identical duplicate rows collapsed.
    pub duplicates_collapsed: u32,
    /// Count of frozen-publication conflicts (rule F(c)).
    pub frozen_violations: u32,
    /// Count of older multi-publication rows dropped from fold (§4.4.5).
    pub superseded_rows: u32,
    /// Count of rule C same-instant conflicts (§4.4.2).
    pub same_instant_conflicts: u32,
    /// Sum of `ReleaseSelection::row_errors` (§4.3.3).
    pub release_row_errors: u32,
    /// Count of non-fatal vendor messages/warnings/unrequested AAVG rows.
    pub non_fatal_messages: u32,
    /// Count of `New` segments per attribution evidence kind.
    pub evidence: BTreeMap<&'static str, u32>,
}

/// Formats `ts` as `YYYY-MM-DD` UTC.
#[must_use]
pub fn format_utc_date(ts: Timestamp) -> String {
    ts.strftime("%Y-%m-%d").to_string()
}

/// Formats `(year, month)` as English three-letter month + year (e.g. `"Dec 2026"`).
#[must_use]
pub fn format_english_month_year(year: i16, month: i8) -> String {
    let mon = match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "???",
    };
    format!("{mon} {year:04}")
}

/// Formats `ts` as `{Mon} {YYYY}` in `America/New_York` (falls back to UTC only if tzdb fails).
#[must_use]
pub fn format_ny_month_year(ts: Timestamp) -> String {
    match new_york_tz() {
        Ok(tz) => {
            let dt = tz.to_datetime(ts);
            format_english_month_year(dt.year(), dt.month())
        }
        Err(_) => format_utc_month_year(ts),
    }
}

/// Formats `ts` as `{Mon} {YYYY}` in UTC.
#[must_use]
pub fn format_utc_month_year(ts: Timestamp) -> String {
    let dt = jiff::tz::TimeZone::UTC.to_datetime(ts);
    format_english_month_year(dt.year(), dt.month())
}

/// Renders the normative BLS attribution string (§4.5.4).
#[must_use]
pub fn bls_attribution(accessed_at: Timestamp) -> String {
    format!(
        "Source: U.S. Bureau of Labor Statistics (accessed {}).",
        format_utc_date(accessed_at)
    )
}

/// Renders the normative BEA attribution string (§4.5.4).
#[must_use]
pub fn bea_attribution() -> String {
    "Source: U.S. Bureau of Economic Analysis.".to_owned()
}

/// Renders the normative EIA attribution string (§4.5.4).
#[must_use]
pub fn eia_attribution(month_year: &str) -> String {
    format!("Source: U.S. Energy Information Administration ({month_year}).")
}

/// Renders the normative FiscalData attribution string (§4.5.4).
#[must_use]
pub fn fiscal_attribution(dataset_title: &str) -> String {
    format!(
        "Source: U.S. Department of the Treasury, Bureau of the Fiscal Service, Fiscal Data ({dataset_title})."
    )
}

/// Renders the normative CFTC attribution string (§4.5.4).
#[must_use]
pub fn cftc_attribution(report: CftcReport, variant: CftcVariant, derived: bool) -> String {
    let base = format!(
        "Source: CFTC Commitments of Traders ({}, {}).",
        report.display_name(),
        variant.display_name()
    );
    if derived {
        format!("{base} Derived by Sentinel.")
    } else {
        base
    }
}
