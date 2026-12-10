//! SGS catalogue, request windows and revision tail (SPEC-0028 §4.5.1, Amendment A2).

use jiff::civil::Date;
use jiff::{Span, ToSpan};

use crate::error::ProviderError;

/// Publication frequency of an SGS series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Frequency {
    /// One observation per business day.
    Daily,
    /// One observation per calendar month.
    Monthly,
    /// One observation per quarter.
    Quarterly,
    /// One observation per year.
    Annual,
}

/// When a parsed SGS row is flagged `is_preliminary`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreliminaryRule {
    /// Never preliminary.
    Never,
    /// The current, unfinished period (month, quarter or year of the series' frequency)
    /// and any later one, evaluated in `America/Sao_Paulo` at the capture instant.
    CurrentPeriod,
    /// Rows dated **after** the capture day in `America/Sao_Paulo` (forward-filled daily
    /// series such as 432 and 4389, Amendment A2).
    FutureDated,
}

/// One curated SGS series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SgsEntry {
    /// SGS code.
    pub code: u32,
    /// Short description.
    pub name: &'static str,
    /// Frequency.
    pub frequency: Frequency,
    /// Unit as published.
    pub unit: &'static str,
    /// Preliminary-flag rule.
    pub preliminary: PreliminaryRule,
}

const fn e(
    code: u32,
    name: &'static str,
    frequency: Frequency,
    unit: &'static str,
    preliminary: PreliminaryRule,
) -> SgsEntry {
    SgsEntry {
        code,
        name,
        frequency,
        unit,
        preliminary,
    }
}

use Frequency::{Annual, Daily, Monthly};
use PreliminaryRule::{CurrentPeriod, FutureDated, Never};

/// The curated SGS catalogue: 40 series (SPEC-0028 §4.5.1). 13522 and 13621 serve
/// SPEC-0021 (X-21); the last five feed the `NOWC` activity nowcast (parity batch U).
pub const SGS_CATALOG: [SgsEntry; 40] = [
    e(432, "Selic target", Daily, "% p.a.", FutureDated),
    e(11, "Selic daily rate", Daily, "% p.d.", Never),
    e(1178, "Selic annualized (252)", Daily, "% p.a.", Never),
    e(4389, "CDI annualized (252)", Daily, "% p.a.", FutureDated),
    e(433, "IPCA monthly change", Monthly, "% p.m.", CurrentPeriod),
    e(13522, "IPCA 12-month", Monthly, "%", CurrentPeriod),
    e(
        189,
        "IGP-M monthly change",
        Monthly,
        "% p.m.",
        CurrentPeriod,
    ),
    e(1, "USD PTAX (sell)", Daily, "BRL/USD", Never),
    e(21619, "EUR PTAX (sell)", Daily, "BRL/EUR", Never),
    e(13621, "International reserves", Daily, "USD mn", Never),
    e(24363, "IBC-Br", Monthly, "index", CurrentPeriod),
    e(
        24364,
        "IBC-Br seasonally adjusted",
        Monthly,
        "index",
        CurrentPeriod,
    ),
    e(
        4380,
        "Monthly GDP (current prices)",
        Monthly,
        "BRL mn",
        CurrentPeriod,
    ),
    e(7326, "GDP real annual change", Annual, "%", CurrentPeriod),
    e(11428, "IPCA free prices", Monthly, "% p.m.", CurrentPeriod),
    e(
        4449,
        "IPCA administered prices",
        Monthly,
        "% p.m.",
        CurrentPeriod,
    ),
    e(10844, "IPCA services", Monthly, "% p.m.", CurrentPeriod),
    e(
        4466,
        "IPCA core (smoothed trimmed means)",
        Monthly,
        "% p.m.",
        CurrentPeriod,
    ),
    e(188, "INPC monthly change", Monthly, "% p.m.", CurrentPeriod),
    e(
        190,
        "IGP-DI monthly change",
        Monthly,
        "% p.m.",
        CurrentPeriod,
    ),
    e(
        7478,
        "IPCA-15 monthly change",
        Monthly,
        "% p.m.",
        CurrentPeriod,
    ),
    e(
        4189,
        "Selic effective in the month (252)",
        Monthly,
        "% p.a.",
        CurrentPeriod,
    ),
    e(256, "TJLP", Monthly, "% p.a.", CurrentPeriod),
    e(
        20714,
        "Average credit rate, total",
        Monthly,
        "% p.a.",
        CurrentPeriod,
    ),
    e(
        20539,
        "Credit portfolio balance, total",
        Monthly,
        "BRL mn",
        CurrentPeriod,
    ),
    e(
        21082,
        "Credit delinquency, total",
        Monthly,
        "%",
        CurrentPeriod,
    ),
    e(
        24369,
        "Unemployment rate (PNAD Contínua)",
        Monthly,
        "%",
        CurrentPeriod,
    ),
    e(
        22707,
        "Trade balance (BoP), monthly",
        Monthly,
        "USD mn",
        CurrentPeriod,
    ),
    e(
        22701,
        "Current account, monthly",
        Monthly,
        "USD mn",
        CurrentPeriod,
    ),
    e(
        23079,
        "Current account, 12 months",
        Monthly,
        "% GDP",
        CurrentPeriod,
    ),
    e(
        22885,
        "Direct investment in the country, monthly",
        Monthly,
        "USD mn",
        CurrentPeriod,
    ),
    e(
        4513,
        "Public sector net debt",
        Monthly,
        "% GDP",
        CurrentPeriod,
    ),
    e(
        13762,
        "General government gross debt",
        Monthly,
        "% GDP",
        CurrentPeriod,
    ),
    e(
        5793,
        "Primary borrowing requirement, 12 months",
        Monthly,
        "% GDP",
        CurrentPeriod,
    ),
    e(
        5727,
        "Nominal borrowing requirement, 12 months",
        Monthly,
        "% GDP",
        CurrentPeriod,
    ),
    e(
        28503,
        "Industrial production (SA)",
        Monthly,
        "index",
        CurrentPeriod,
    ),
    e(1455, "Retail sales volume", Monthly, "index", CurrentPeriod),
    e(
        28553,
        "Heavy-vehicle toll traffic (ABCR, SA)",
        Monthly,
        "index",
        CurrentPeriod,
    ),
    e(
        28763,
        "Formal employment stock (CAGED)",
        Monthly,
        "jobs",
        CurrentPeriod,
    ),
    e(
        22109,
        "GDP volume index (SA)",
        Frequency::Quarterly,
        "index",
        CurrentPeriod,
    ),
];

/// Catalogue entry of an SGS code.
#[must_use]
pub fn sgs_entry(code: u32) -> Option<&'static SgsEntry> {
    SGS_CATALOG.iter().find(|e| e.code == code)
}

/// Whether a row dated `observation` is preliminary under `entry` when the capture's
/// civil date in `America/Sao_Paulo` is `sp_today`.
#[must_use]
pub fn is_preliminary(entry: &SgsEntry, observation: Date, sp_today: Date) -> bool {
    match entry.preliminary {
        PreliminaryRule::Never => false,
        PreliminaryRule::FutureDated => observation > sp_today,
        PreliminaryRule::CurrentPeriod => {
            let (o, t) = (observation, sp_today);
            match entry.frequency {
                Frequency::Daily => o >= t,
                Frequency::Monthly => (o.year(), o.month()) >= (t.year(), t.month()),
                Frequency::Quarterly => {
                    (o.year(), (o.month() - 1) / 3) >= (t.year(), (t.month() - 1) / 3)
                }
                Frequency::Annual => o.year() >= t.year(),
            }
        }
    }
}

/// Years per SGS request window for daily series.
pub const WINDOW_YEARS: i16 = 10;
/// Days re-fetched before the last stored observation (late prints and revisions).
pub const REVISION_TAIL_DAYS: i32 = 100;

/// Request windows `[s, s + 10 years − 1 day]`, each next window starting the day after,
/// the last one clipped to `end`. Empty when `start > end`.
pub fn sgs_windows(start: Date, end: Date) -> Result<Vec<(Date, Date)>, ProviderError> {
    let mut out = Vec::new();
    let mut s = start;
    while s <= end {
        let w_end = s
            .checked_add(i64::from(WINDOW_YEARS).years())
            .and_then(|d| d.checked_sub(Span::new().days(1)))
            .map_err(|e| ProviderError::Unsupported(e.to_string()))?
            .min(end);
        out.push((s, w_end));
        s = w_end
            .tomorrow()
            .map_err(|e| ProviderError::Unsupported(e.to_string()))?;
    }
    Ok(out)
}

/// First date of an incremental refresh: `last_stored − 100 days`.
pub fn refresh_start(last_stored: Date) -> Result<Date, ProviderError> {
    last_stored
        .checked_sub(Span::new().days(REVISION_TAIL_DAYS))
        .map_err(|e| ProviderError::Unsupported(e.to_string()))
}
