//! Canonical bitemporal macroeconomic model (Rule D3).
//!
//! Every observation carries `(observation_date, known_at, vintage_id)`; revisions
//! create **new** records and prior vintages are never overwritten. Every historical
//! query carries a mandatory `as_of_date` (no silent look-ahead bias).

use std::fmt;

use chrono::{DateTime, NaiveDate, Utc};

use crate::error::CoreError;
use crate::provider::ProviderId;

/// Validates an opaque canonical key: non-empty, bounded, no whitespace/control chars.
pub(crate) fn validate_key(
    kind: &'static str,
    value: &str,
    max_len: usize,
) -> Result<(), CoreError> {
    if value.is_empty() {
        return Err(CoreError::identifier(kind, "must not be empty"));
    }
    if value.len() > max_len {
        return Err(CoreError::identifier(
            kind,
            format!("longer than {max_len} bytes"),
        ));
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(CoreError::identifier(
            kind,
            "must not contain whitespace or control characters",
        ));
    }
    Ok(())
}

/// Validated non-empty canonical series key (e.g. `FRED:CPIAUCSL`, `BCB:SGS:432`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SeriesId(String);

impl SeriesId {
    /// Validates and wraps a canonical series key.
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
        let value = value.into();
        validate_key("SeriesId", &value, 128)?;
        Ok(Self(value))
    }

    /// Borrowed string form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SeriesId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Immutable vintage identifier (a release date or a content hash).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VintageId(String);

impl VintageId {
    /// Validates and wraps a vintage identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
        let value = value.into();
        validate_key("VintageId", &value, 128)?;
        Ok(Self(value))
    }

    /// Borrowed string form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VintageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One bitemporal macroeconomic observation (one vintage of one reference period).
#[derive(Debug, Clone, PartialEq)]
pub struct MacroObservation {
    /// Canonical series key.
    pub series_id: SeriesId,
    /// Economic reference period.
    pub observation_date: NaiveDate,
    /// Public release timestamp (`realtime_start`).
    pub known_at: DateTime<Utc>,
    /// End of the real-time validity window (exclusive); `None` while still current.
    pub realtime_end: Option<DateTime<Utc>>,
    /// Immutable vintage identifier.
    pub vintage_id: VintageId,
    /// Observed value.
    pub value: f64,
    /// Flags in-progress BCB SGS / flash releases.
    pub is_preliminary: bool,
    /// Provider that published this vintage.
    pub source_provider: ProviderId,
    /// Mandatory for retroactively republished files (e.g. RTN).
    pub snapshot_sha256: Option<[u8; 32]>,
}

impl MacroObservation {
    /// Pure look-ahead guard: `known_at <= as_of` and `as_of < realtime_end`.
    #[must_use]
    pub fn is_visible_as_of(&self, as_of: DateTime<Utc>) -> bool {
        self.known_at <= as_of && self.realtime_end.is_none_or(|end| as_of < end)
    }
}

/// Point-in-time query; `as_of_date` is non-optional to prevent silent look-ahead bias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointInTimeQuery {
    /// Series to read.
    pub series_id: SeriesId,
    /// Knowledge cutoff: only vintages with `known_at <= as_of_date` are visible.
    pub as_of_date: DateTime<Utc>,
    /// Inclusive lower bound on `observation_date`.
    pub start_observation: Option<NaiveDate>,
    /// Inclusive upper bound on `observation_date`.
    pub end_observation: Option<NaiveDate>,
    /// Whether preliminary releases are eligible.
    pub include_preliminary: bool,
}

impl PointInTimeQuery {
    fn matches(&self, obs: &MacroObservation) -> bool {
        obs.series_id == self.series_id
            && obs.is_visible_as_of(self.as_of_date)
            && (self.include_preliminary || !obs.is_preliminary)
            && self
                .start_observation
                .is_none_or(|s| obs.observation_date >= s)
            && self
                .end_observation
                .is_none_or(|e| obs.observation_date <= e)
    }
}

/// Selects, per `observation_date`, the latest visible vintage (greatest `known_at`;
/// ties resolve to the later slice position). The input is never mutated, so prior
/// vintages stay intact. The result is ordered by ascending `observation_date`.
#[must_use]
pub fn select_pit_series<'a>(
    observations: &'a [MacroObservation],
    query: &PointInTimeQuery,
) -> Vec<&'a MacroObservation> {
    let mut visible: Vec<&MacroObservation> = observations
        .iter()
        .filter(|obs| query.matches(obs))
        .collect();
    // Stable sort: equal (date, known_at) keep slice order so the later one wins below.
    visible.sort_by(|a, b| {
        a.observation_date
            .cmp(&b.observation_date)
            .then(a.known_at.cmp(&b.known_at))
    });
    let mut out: Vec<&MacroObservation> = Vec::with_capacity(visible.len());
    for obs in visible {
        match out.last_mut() {
            Some(last) if last.observation_date == obs.observation_date => *last = obs,
            _ => out.push(obs),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn ts(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 12, 0, 0)
            .single()
            .unwrap_or_default()
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap_or_default()
    }

    fn obs(od: NaiveDate, known: DateTime<Utc>, vintage: &str, value: f64) -> MacroObservation {
        MacroObservation {
            series_id: SeriesId::new("FRED:CPIAUCSL").unwrap_or_else(|_| unreachable!()),
            observation_date: od,
            known_at: known,
            realtime_end: None,
            vintage_id: VintageId::new(vintage).unwrap_or_else(|_| unreachable!()),
            value,
            is_preliminary: false,
            source_provider: ProviderId::new("fred").unwrap_or_else(|_| unreachable!()),
            snapshot_sha256: None,
        }
    }

    fn query(as_of: DateTime<Utc>) -> PointInTimeQuery {
        PointInTimeQuery {
            series_id: SeriesId::new("FRED:CPIAUCSL").unwrap_or_else(|_| unreachable!()),
            as_of_date: as_of,
            start_observation: None,
            end_observation: None,
            include_preliminary: true,
        }
    }

    #[test]
    fn series_and_vintage_ids_are_validated() {
        assert!(SeriesId::new("").is_err());
        assert!(SeriesId::new("has space").is_err());
        assert!(VintageId::new("").is_err());
        assert_eq!(
            SeriesId::new("BCB:SGS:432").map(|s| s.to_string()),
            Ok("BCB:SGS:432".into())
        );
    }

    #[test]
    fn visibility_excludes_future_known_at() {
        let o = obs(day(2024, 1, 1), ts(2024, 2, 10), "v1", 1.0);
        assert!(!o.is_visible_as_of(ts(2024, 2, 9)));
        assert!(
            o.is_visible_as_of(ts(2024, 2, 10)),
            "known_at == as_of is visible"
        );
        assert!(o.is_visible_as_of(ts(2024, 3, 1)));
    }

    #[test]
    fn visibility_respects_realtime_end_exclusive() {
        let mut o = obs(day(2024, 1, 1), ts(2024, 2, 10), "v1", 1.0);
        o.realtime_end = Some(ts(2024, 3, 10));
        assert!(o.is_visible_as_of(ts(2024, 3, 9)));
        assert!(
            !o.is_visible_as_of(ts(2024, 3, 10)),
            "as_of == realtime_end is not visible"
        );
        assert!(!o.is_visible_as_of(ts(2024, 4, 1)));
    }

    #[test]
    fn select_keeps_latest_visible_vintage_per_observation_date() {
        let jan = day(2024, 1, 1);
        let data = vec![
            obs(jan, ts(2024, 2, 10), "v1", 100.0),
            obs(jan, ts(2024, 3, 10), "v2", 101.0),
            obs(jan, ts(2024, 4, 10), "v3", 102.0),
            obs(day(2024, 2, 1), ts(2024, 3, 12), "v1", 200.0),
        ];
        let at = |d| {
            select_pit_series(&data, &query(d))
                .iter()
                .map(|o| o.value)
                .collect::<Vec<_>>()
        };
        assert_eq!(at(ts(2024, 2, 1)), Vec::<f64>::new());
        assert_eq!(at(ts(2024, 2, 15)), vec![100.0]);
        assert_eq!(at(ts(2024, 3, 11)), vec![101.0]);
        assert_eq!(at(ts(2024, 3, 13)), vec![101.0, 200.0]);
        assert_eq!(at(ts(2025, 1, 1)), vec![102.0, 200.0]);
        // No overwrite: every vintage is still present in the source slice.
        assert_eq!(data.len(), 4);
        assert_eq!(data[0].value, 100.0);
    }

    #[test]
    fn select_excludes_expired_vintages_and_future_ones() {
        let jan = day(2024, 1, 1);
        let mut v1 = obs(jan, ts(2024, 2, 10), "v1", 1.0);
        v1.realtime_end = Some(ts(2024, 3, 10));
        let v2 = obs(jan, ts(2024, 3, 10), "v2", 2.0);
        let data = vec![v1, v2];
        let at = |d| {
            select_pit_series(&data, &query(d))
                .iter()
                .map(|o| o.value)
                .collect::<Vec<_>>()
        };
        assert_eq!(at(ts(2024, 3, 9)), vec![1.0]);
        assert_eq!(at(ts(2024, 3, 10)), vec![2.0]);
    }

    #[test]
    fn select_filters_series_preliminary_and_bounds() {
        let mut prelim = obs(day(2024, 2, 1), ts(2024, 3, 1), "p", 5.0);
        prelim.is_preliminary = true;
        let mut other = obs(day(2024, 1, 1), ts(2024, 2, 1), "o", 9.0);
        other.series_id = SeriesId::new("FRED:OTHER").unwrap_or_else(|_| unreachable!());
        let data = vec![
            obs(day(2024, 1, 1), ts(2024, 2, 1), "a", 1.0),
            prelim,
            other,
            obs(day(2024, 3, 1), ts(2024, 4, 1), "c", 3.0),
        ];
        let mut q = query(ts(2025, 1, 1));
        assert_eq!(select_pit_series(&data, &q).len(), 3);
        q.include_preliminary = false;
        assert_eq!(select_pit_series(&data, &q).len(), 2);
        q.start_observation = Some(day(2024, 2, 1));
        q.end_observation = Some(day(2024, 3, 1));
        let sel = select_pit_series(&data, &q);
        assert_eq!(sel.len(), 1);
        assert_eq!(sel[0].value, 3.0);
    }

    #[test]
    fn preliminary_excluded_falls_back_to_prior_final_vintage() {
        let jan = day(2024, 1, 1);
        let mut prelim = obs(jan, ts(2024, 3, 1), "p", 5.0);
        prelim.is_preliminary = true;
        let data = vec![obs(jan, ts(2024, 2, 1), "f", 4.0), prelim];
        let mut q = query(ts(2025, 1, 1));
        assert_eq!(select_pit_series(&data, &q)[0].value, 5.0);
        q.include_preliminary = false;
        assert_eq!(select_pit_series(&data, &q)[0].value, 4.0);
    }
}
