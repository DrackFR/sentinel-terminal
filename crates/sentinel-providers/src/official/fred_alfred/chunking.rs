//! ALFRED vintage chunking and run merging (SPEC-0028 §4.6.4).
//!
//! FRED refuses an `output_type=1` request whose real-time period spans more than 2000
//! vintage dates. The real-time axis is therefore split into windows of at most
//! [`MAX_VINTAGES`] vintage dates ([`alfred_windows`]); each window answers runs clipped
//! to it, and [`merge_runs`] joins the pieces of a run that crossed a window boundary.

use jiff::civil::Date;
use serde::Deserialize;

use crate::error::ProviderError;
use crate::vintage::values_equal;

const PROVIDER: &str = "fred_alfred";

/// Vintage dates per real-time window (FRED allows 2000).
pub const MAX_VINTAGES: usize = 1900;
/// Observations per page.
pub const OBS_LIMIT: u64 = 100_000;
/// Vintage dates per `vintagedates` page.
pub const VD_LIMIT: u64 = 10_000;
/// ALFRED's "still current" `realtime_end`.
pub const OPEN_END: Date = Date::constant(9999, 12, 31);

/// One value of one observation date over an inclusive real-time window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlfredRun {
    /// Observation date.
    pub observation_date: Date,
    /// Value.
    pub value: f64,
    /// First vintage date of the run (inclusive).
    pub realtime_start: Date,
    /// Last vintage date of the run (inclusive); [`OPEN_END`] while current.
    pub realtime_end: Date,
}

/// Groups the vintage dates (sorted and de-duplicated here) by `max` and returns one
/// real-time window per group: `[group_first, next_group_first − 1 day]`, the last one
/// ending at [`OPEN_END`]. Empty input gives no window; `max == 0` is treated as 1.
pub fn alfred_windows(
    vintage_dates: &[Date],
    max: usize,
) -> Result<Vec<(Date, Date)>, ProviderError> {
    let mut dates = vintage_dates.to_vec();
    dates.sort_unstable();
    dates.dedup();
    let firsts: Vec<Date> = dates
        .chunks(max.max(1))
        .filter_map(|c| c.first().copied())
        .collect();
    let mut out = Vec::with_capacity(firsts.len());
    for (i, first) in firsts.iter().enumerate() {
        let end = match firsts.get(i + 1) {
            Some(next) => next
                .yesterday()
                .map_err(|e| ProviderError::parse(PROVIDER, e.to_string()))?,
            None => OPEN_END,
        };
        out.push((*first, end));
    }
    Ok(out)
}

/// Sorts runs by `(observation_date, realtime_start)` and joins two adjacent runs of the
/// same observation date when their values are equal and `run1.end + 1 day == run2.start`.
pub fn merge_runs(mut runs: Vec<AlfredRun>) -> Vec<AlfredRun> {
    runs.sort_by_key(|r| (r.observation_date, r.realtime_start));
    let mut out: Vec<AlfredRun> = Vec::with_capacity(runs.len());
    for run in runs {
        if let Some(last) = out.last_mut() {
            let adjacent = last.realtime_end.tomorrow().ok() == Some(run.realtime_start);
            if last.observation_date == run.observation_date
                && adjacent
                && values_equal(last.value, run.value)
            {
                last.realtime_end = run.realtime_end;
                continue;
            }
        }
        out.push(run);
    }
    out
}

/// Values visible on vintage date `as_of` (inclusive window ends), by observation date.
#[must_use]
pub fn runs_as_of(runs: &[AlfredRun], as_of: Date) -> Vec<(Date, f64)> {
    let mut out: Vec<(Date, f64)> = runs
        .iter()
        .filter(|r| r.realtime_start <= as_of && as_of <= r.realtime_end)
        .map(|r| (r.observation_date, r.value))
        .collect();
    out.sort_by_key(|(d, _)| *d);
    out
}

#[derive(Deserialize)]
struct Page<'a> {
    #[serde(borrow)]
    observations: Vec<Obs<'a>>,
}

#[derive(Deserialize)]
struct Obs<'a> {
    realtime_start: &'a str,
    realtime_end: &'a str,
    date: &'a str,
    value: &'a str,
}

#[derive(Deserialize)]
struct VintagePage {
    count: u64,
    vintage_dates: Vec<String>,
}

fn iso(s: &str) -> Result<Date, ProviderError> {
    s.parse()
        .map_err(|_| ProviderError::parse(PROVIDER, format!("bad date `{s}`")))
}

/// Parses one `series/observations` page (`output_type=1`) into runs; `"."` values are
/// skipped.
pub fn parse_runs(body: &[u8]) -> Result<Vec<AlfredRun>, ProviderError> {
    let page: Page<'_> = sonic_rs::from_slice(body)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("observations json: {e}")))?;
    let mut out = Vec::with_capacity(page.observations.len());
    for obs in page.observations {
        if obs.value == "." {
            continue;
        }
        let value: f64 = obs
            .value
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite())
            .ok_or_else(|| ProviderError::parse(PROVIDER, format!("bad value `{}`", obs.value)))?;
        out.push(AlfredRun {
            observation_date: iso(obs.date)?,
            value,
            realtime_start: iso(obs.realtime_start)?,
            realtime_end: iso(obs.realtime_end)?,
        });
    }
    Ok(out)
}

/// Parses one `series/vintagedates` page: `(count, dates)`.
pub fn parse_vintage_dates(body: &[u8]) -> Result<(u64, Vec<Date>), ProviderError> {
    let page: VintagePage = sonic_rs::from_slice(body)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("vintagedates json: {e}")))?;
    let dates = page
        .vintage_dates
        .iter()
        .map(|s| iso(s))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((page.count, dates))
}
