//! Observation, capture and metadata types (SPEC-0033 §4.3.3, §4.3.4).

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{FreshnessBadge, MacroObservation};

use super::address::GlobalAddress;
use super::licence::SeriesLicence;
use super::period::{next_period_start, utc_midnight, Frequency};

/// Evidence class of an emitted `known_at` (§4.4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KnownAtBasis {
    /// A same-response instant stamp (Eurostat `updated` with or without offset).
    SourceStampInstant,
    /// A same-response date-only stamp (WB `lastupdated`, Eurostat date-only `updated`).
    SourceStampDate,
    /// DBnomics `indexed_at`.
    DatasetIndexed,
    /// First capture (`captured_at`).
    Capture,
}

impl KnownAtBasis {
    /// SPEC-0028 segment basis (§4.4.6): `"official"` for the three stamp kinds,
    /// `"fetch"` for `Capture`.
    #[must_use]
    pub const fn segment_basis(&self) -> &'static str {
        match self {
            Self::Capture => "fetch",
            _ => "official",
        }
    }
}

/// Source flags of one observation (§4.3.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObsFlags {
    /// Verbatim source flag text, e.g. `"ep"`, `"F"`, `"A"`.
    pub raw: String,
    /// Provisional or estimated/flash.
    pub preliminary: bool,
    /// Forecast: from a source flag or from the period rule.
    pub projection: bool,
    /// True when the period rule (not a source flag) set `projection`.
    pub projection_by_period: bool,
    /// Series break.
    pub series_break: bool,
    /// Low reliability.
    pub low_reliability: bool,
}

/// One emitted observation.
#[derive(Debug, Clone, PartialEq)]
pub struct IntlObservation {
    /// Core observation, unchanged type.
    pub obs: MacroObservation,
    /// Native period label, verbatim.
    pub period_label: String,
    /// Frequency.
    pub frequency: Frequency,
    /// Flags.
    pub flags: ObsFlags,
    /// Evidence of `known_at`.
    pub basis: KnownAtBasis,
}

/// Inclusive window on `observation_date`. `None` bounds mean full history.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ObsWindow {
    /// First observation date (inclusive).
    pub start: Option<Date>,
    /// Last observation date (inclusive).
    pub end: Option<Date>,
}

impl ObsWindow {
    /// Full history.
    pub const ALL: Self = Self {
        start: None,
        end: None,
    };

    /// Whether `d` lies inside the window.
    #[must_use]
    pub fn contains(&self, d: Date) -> bool {
        self.start.is_none_or(|s| d >= s) && self.end.is_none_or(|e| d <= e)
    }
}

/// A publication stamp read from the response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStamp {
    /// Verbatim stamp text.
    pub raw: String,
    /// Upper bound of the publication of every value in the response.
    pub upper_bound: Timestamp,
    /// Stamp kind.
    pub kind: KnownAtBasis,
}

/// Per-capture counters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptureDiagnostics {
    /// Observation rows read (attribute-only rows excluded).
    pub rows_in: u32,
    /// Observations emitted.
    pub emitted: u32,
    /// Rows skipped as missing.
    pub missing: u32,
    /// Rows skipped as non-finite.
    pub nonfinite: u32,
    /// Rows skipped as confidential.
    pub confidential: u32,
    /// Rows outside the `ObsWindow`.
    pub out_of_window: u32,
    /// 1 when the stamp lay after `captured_at`.
    pub stamp_after_capture: u32,
    /// Rows demoted to `Capture` by the prior guard.
    pub prior_guard_fallbacks: u32,
    /// WB: pages of one capture disagreed on `lastupdated`.
    pub page_stamp_mismatch: u32,
    /// SDMX-CSV attribute-only rows merged into metadata.
    pub attribute_rows: u32,
    /// Rows flagged by the period rule.
    pub projection_by_period: u32,
    /// 1 when an expected stamp was absent or unparseable.
    pub stamp_unusable: u32,
}

/// D5 freshness hint (§4.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreshnessHint {
    /// Latest emittable `observation_date` the source served, taken before the window
    /// filter (independent of the request window).
    pub latest_observation: Option<Date>,
    /// The series lags its frequency's maximum release lag (or is empty).
    pub lagging: bool,
}

impl FreshnessHint {
    /// `lagging` when `captured_at − end_of_period(latest)` exceeds the frequency's
    /// maximum lag, or when no observation exists.
    #[must_use]
    pub fn compute(frequency: Frequency, latest: Option<Date>, captured_at: Timestamp) -> Self {
        let lagging = match latest {
            None => true,
            Some(d) => match next_period_start(frequency, d).and_then(utc_midnight) {
                Ok(end) => {
                    let lag_secs = captured_at.as_second() - end.as_second();
                    lag_secs > frequency.max_lag_days() * 86_400
                }
                Err(_) => true,
            },
        };
        Self {
            latest_observation: latest,
            lagging,
        }
    }

    /// `lagging` ⇒ `Stale`, else `DelayedEod`.
    #[must_use]
    pub fn badge(&self) -> FreshnessBadge {
        if self.lagging {
            FreshnessBadge::Stale
        } else {
            FreshnessBadge::DelayedEod
        }
    }
}

/// Descriptive metadata of one series (§4.3.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesMeta {
    /// Title.
    pub title: Option<String>,
    /// Unit code or label as published.
    pub unit: Option<String>,
    /// SDMX `UNIT_MULT`, never applied.
    pub unit_mult: Option<i8>,
    /// Decimals.
    pub decimals: Option<u8>,
    /// Frequency.
    pub frequency: Frequency,
    /// Structure reference, e.g. `OECD.SDD.STES:DSD_STES@DF_CLI(4.1)`.
    pub structure: Option<String>,
    /// `(dimension id, code)` in key order, plus provenance pairs.
    pub dimensions: Vec<(String, String)>,
    /// Provenance link (never a secret).
    pub source_url: String,
    /// DBnomics provider code / WB source / BIS `SOURCE_REF`.
    pub upstream: Option<String>,
    /// Stable notes, closed list: `"mixed_history_projection"`.
    pub notes: Vec<&'static str>,
    /// Per-series licence.
    pub licence: SeriesLicence,
}

/// One capture of one series.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesCapture {
    /// The address that was fetched.
    pub address: GlobalAddress,
    /// Metadata.
    pub meta: SeriesMeta,
    /// Observations, ascending `observation_date`.
    pub observations: Vec<IntlObservation>,
    /// Instant after the last response of the capture.
    pub captured_at: Timestamp,
    /// Publication stamp, when the source gave a usable one.
    pub stamp: Option<SourceStamp>,
    /// Counters.
    pub diagnostics: CaptureDiagnostics,
    /// Freshness.
    pub freshness: FreshnessHint,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn freshness_thresholds_for_monthly() {
        // Last period 2026-07 ends 2026-08-01T00:00Z.
        let end: Timestamp = "2026-08-01T00:00:00Z".parse().unwrap();
        let latest = Some("2026-07-01".parse::<Date>().unwrap());
        let at = |days: i64| {
            end.checked_add(jiff::SignedDuration::from_hours(24 * days))
                .unwrap()
        };
        let h = FreshnessHint::compute(Frequency::M, latest, at(121));
        assert!(h.lagging);
        assert_eq!(h.badge(), FreshnessBadge::Stale);
        let h = FreshnessHint::compute(Frequency::M, latest, at(119));
        assert!(!h.lagging);
        assert_eq!(h.badge(), FreshnessBadge::DelayedEod);
        assert!(FreshnessHint::compute(Frequency::M, None, at(0)).lagging);
    }

    #[test]
    fn segment_basis_mapping() {
        assert_eq!(KnownAtBasis::SourceStampInstant.segment_basis(), "official");
        assert_eq!(KnownAtBasis::SourceStampDate.segment_basis(), "official");
        assert_eq!(KnownAtBasis::DatasetIndexed.segment_basis(), "official");
        assert_eq!(KnownAtBasis::Capture.segment_basis(), "fetch");
    }

    #[test]
    fn memory_ceilings() {
        assert!(std::mem::size_of::<IntlObservation>() <= 256);
        assert!(std::mem::size_of::<ObsFlags>() <= 64);
    }
}
