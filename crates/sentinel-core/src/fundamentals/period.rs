//! Fiscal periods, labels, Q4 and year-to-date differencing, trailing twelve months.
//!
//! Periods are recognised from dates only, never from the filing-level `fy`/`fp` of a
//! fact (a 10-K also reports the prior years). A span of 80-100 days is a quarter,
//! 170-190 days a six-month YTD, 260-290 days a nine-month YTD and 350-380 days a fiscal
//! year, so 52/53-week years (Apple ends on the last Saturday of September) classify
//! like calendar quarters. The fiscal year-end month comes from the latest fiscal-year
//! fact; an end date in the first 7 days of a month counts as the previous month.
//!
//! A derived cell (Q4 = FY − 9M YTD, Qn = YTD(n) − YTD(n−1), a TTM sum, a derived line)
//! takes `known_at = max(inputs)` (Rule D3) and records its formula.

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::Timestamp;

use super::lines::Market;
use super::Fact;

/// Annual or quarterly columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Freq {
    Annual,
    Quarterly,
}

/// A fiscal period: a fiscal year (`quarter = None`) or one of its quarters (1-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PeriodKey {
    pub fiscal_year: i32,
    pub quarter: Option<u8>,
}

impl PeriodKey {
    #[must_use]
    pub fn year(fiscal_year: i32) -> Self {
        Self {
            fiscal_year,
            quarter: None,
        }
    }

    #[must_use]
    pub fn quarter(fiscal_year: i32, quarter: u8) -> Self {
        Self {
            fiscal_year,
            quarter: Some(quarter),
        }
    }

    /// `FY` or `Q1`..`Q4`.
    #[must_use]
    pub fn fiscal_period(self) -> &'static str {
        match self.quarter {
            None => "FY",
            Some(1) => "Q1",
            Some(2) => "Q2",
            Some(3) => "Q3",
            Some(_) => "Q4",
        }
    }

    /// `FY2025` / `Q1 FY2026` (US) and `2024` / `3T24` (BR).
    #[must_use]
    pub fn label(self, market: Market) -> String {
        match (market, self.quarter) {
            (Market::Us, None) => format!("FY{}", self.fiscal_year),
            (Market::Us, Some(q)) => format!("Q{q} FY{}", self.fiscal_year),
            (Market::Br, None) => self.fiscal_year.to_string(),
            (Market::Br, Some(q)) => format!("{q}T{:02}", self.fiscal_year.rem_euclid(100)),
        }
    }

    /// The quarter after this one (`None` for a fiscal-year key).
    #[must_use]
    pub fn next_quarter(self) -> Option<Self> {
        match self.quarter? {
            4 => Some(Self::quarter(self.fiscal_year.checked_add(1)?, 1)),
            q => Some(Self::quarter(self.fiscal_year, q + 1)),
        }
    }
}

/// Label of the year-to-date span that ends at quarter `q` of `fiscal_year`.
fn ytd_label(market: Market, fiscal_year: i32, q: u8) -> String {
    match q {
        1 => PeriodKey::quarter(fiscal_year, 1).label(market),
        4 => PeriodKey::year(fiscal_year).label(market),
        _ => format!(
            "{}M {}",
            u32::from(q) * 3,
            PeriodKey::year(fiscal_year).label(market)
        ),
    }
}

/// Duration class of a flow fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Quarter,
    SixMonths,
    NineMonths,
    Year,
}

impl SpanKind {
    /// The duration class of `[start, end]` (inclusive end), if any.
    #[must_use]
    pub fn of(start: Date, end: Date) -> Option<Self> {
        let days = start.until(end).ok()?.get_days() + 1;
        match days {
            80..=100 => Some(Self::Quarter),
            170..=190 => Some(Self::SixMonths),
            260..=290 => Some(Self::NineMonths),
            350..=380 => Some(Self::Year),
            _ => None,
        }
    }
}

/// The issuer's fiscal calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FiscalCalendar {
    /// 1-12.
    pub year_end_month: i8,
}

/// `(year, month)` of a period end, with days 1-7 counted in the previous month.
fn adjusted_month(end: Date) -> (i32, i8) {
    let (year, month) = (i32::from(end.year()), end.month());
    if end.day() > 7 {
        (year, month)
    } else if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

impl FiscalCalendar {
    /// The year-end month of the latest fiscal-year flow fact; December without one.
    #[must_use]
    pub fn infer(facts: &[Fact]) -> Self {
        let latest_year_end = facts
            .iter()
            .filter(|fact| {
                fact.period_start
                    .and_then(|start| SpanKind::of(start, fact.period_end))
                    == Some(SpanKind::Year)
            })
            .map(|fact| fact.period_end)
            .max();
        Self {
            year_end_month: latest_year_end.map_or(12, |end| adjusted_month(end).1),
        }
    }

    /// `(fiscal_year, quarter)` of a period ending at `end`; `None` off the quarter grid.
    #[must_use]
    pub fn position(self, end: Date) -> Option<(i32, u8)> {
        let (year, month) = adjusted_month(end);
        let offset = (month - self.year_end_month).rem_euclid(12);
        if offset % 3 != 0 {
            return None;
        }
        let quarter = if offset == 0 { 4 } else { offset / 3 };
        let fiscal_year = if month <= self.year_end_month {
            year
        } else {
            year + 1
        };
        Some((fiscal_year, u8::try_from(quarter).ok()?))
    }
}

/// One selected or derived value with its D5 provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub value: f64,
    pub unit: String,
    pub period_end: Date,
    pub known_at: Timestamp,
    pub known_at_basis: String,
    /// The source's publication instant (audit value, never a cutoff); for a derived cell the
    /// latest of its inputs, `None` when any input lacks one.
    pub source_known_at: Option<Timestamp>,
    /// The filing form (`10-K`, `ITR`…); `None` for a derived cell.
    pub form: Option<String>,
    /// The stored vintage, or `derived(<v1>|<v2>…)` for a derived cell.
    pub vintage_id: String,
    /// Human formula of a derived cell.
    pub formula: Option<String>,
}

impl Cell {
    /// A cell straight from a stored fact.
    #[must_use]
    pub fn from_fact(fact: &Fact) -> Self {
        Self {
            value: fact.value,
            unit: fact.unit.clone(),
            period_end: fact.period_end,
            known_at: fact.known_at,
            known_at_basis: fact.known_at_basis.clone(),
            source_known_at: fact.source_known_at,
            form: Some(fact.form.clone()),
            vintage_id: fact.vintage_id.clone(),
            formula: None,
        }
    }

    #[must_use]
    pub fn derived(&self) -> bool {
        self.formula.is_some()
    }
}

/// Basis rank when several inputs share the max `known_at` (SPEC-0029 §4.4): a capture
/// basis is never relabelled as an official one.
fn basis_rank(basis: &str) -> usize {
    [
        "capture_time",
        "capture_floor",
        "source_precision_unspecified",
        "source_instant",
        "source_date_next_day",
    ]
    .iter()
    .position(|b| *b == basis)
    .unwrap_or(usize::MAX)
}

/// Combines inputs: `value` is computed by the caller; `known_at = max(inputs)`, the
/// basis is that of the latest input, the vintage lists every input.
#[must_use]
pub fn combine(inputs: &[&Cell], value: f64, period_end: Date, formula: String) -> Option<Cell> {
    let latest = inputs.iter().map(|cell| cell.known_at).max()?;
    let basis = inputs
        .iter()
        .filter(|cell| cell.known_at == latest)
        .min_by_key(|cell| basis_rank(&cell.known_at_basis))?
        .known_at_basis
        .clone();
    let vintages: Vec<&str> = inputs.iter().map(|cell| cell.vintage_id.as_str()).collect();
    let sources: Option<Vec<Timestamp>> = inputs.iter().map(|cell| cell.source_known_at).collect();
    Some(Cell {
        value,
        unit: inputs.first()?.unit.clone(),
        period_end,
        known_at: latest,
        known_at_basis: basis,
        source_known_at: sources.and_then(|all| all.into_iter().max()),
        form: None,
        vintage_id: format!("derived({})", vintages.join("|")),
        formula: Some(formula),
    })
}

/// Flow inputs of one line, keyed by `(fiscal_year, quarter-end index)`:
/// `three_month` holds 3-month facts, `ytd` the year-to-date facts ending at quarter 2
/// (6M), 3 (9M) or 4 (the fiscal year).
#[derive(Debug, Clone, Default)]
pub struct FlowInputs {
    pub three_month: BTreeMap<(i32, u8), Cell>,
    pub ytd: BTreeMap<(i32, u8), Cell>,
}

impl FlowInputs {
    /// Year-to-date value ending at quarter `q` (Q1 YTD is the Q1 3-month value).
    fn ytd_at(&self, fiscal_year: i32, q: u8) -> Option<&Cell> {
        if q == 1 {
            self.three_month.get(&(fiscal_year, 1))
        } else {
            self.ytd.get(&(fiscal_year, q))
        }
    }

    /// Fiscal-year values.
    #[must_use]
    pub fn annual(&self) -> BTreeMap<PeriodKey, Cell> {
        self.ytd
            .iter()
            .filter(|((_, q), _)| *q == 4)
            .map(|(&(fy, _), cell)| (PeriodKey::year(fy), cell.clone()))
            .collect()
    }

    /// Discrete quarters: a reported 3-month value, else (when `difference` is set)
    /// `YTD(q) − YTD(q−1)`, with `Q4 = FY − 9M`. A missing input means no value.
    #[must_use]
    pub fn quarterly(&self, market: Market, difference: bool) -> BTreeMap<PeriodKey, Cell> {
        let mut years: Vec<i32> = self
            .three_month
            .keys()
            .chain(self.ytd.keys())
            .map(|&(fy, _)| fy)
            .collect();
        years.sort_unstable();
        years.dedup();
        let mut out = BTreeMap::new();
        for fy in years {
            for q in 1..=4u8 {
                let cell = match self.three_month.get(&(fy, q)) {
                    Some(direct) => Some(direct.clone()),
                    None if difference && q >= 2 => {
                        match (self.ytd_at(fy, q), self.ytd_at(fy, q - 1)) {
                            (Some(to), Some(from)) => combine(
                                &[to, from],
                                to.value - from.value,
                                to.period_end,
                                format!(
                                    "{} − {}",
                                    ytd_label(market, fy, q),
                                    ytd_label(market, fy, q - 1)
                                ),
                            ),
                            _ => None,
                        }
                    }
                    None => None,
                };
                if let Some(cell) = cell {
                    out.insert(PeriodKey::quarter(fy, q), cell);
                }
            }
        }
        out
    }
}

/// Trailing twelve months: the sum of the latest four quarters when they are exactly
/// four contiguous discrete quarters, else `None` (never a guess, never an FY fallback).
#[must_use]
pub fn ttm(quarters: &BTreeMap<PeriodKey, Cell>, market: Market) -> Option<Cell> {
    let latest: Vec<(&PeriodKey, &Cell)> = quarters
        .iter()
        .filter(|(key, _)| key.quarter.is_some())
        .rev()
        .take(4)
        .collect();
    if latest.len() != 4 {
        return None;
    }
    let mut ordered = latest;
    ordered.reverse();
    if ordered
        .windows(2)
        .any(|pair| pair[0].0.next_quarter() != Some(*pair[1].0))
    {
        return None;
    }
    let cells: Vec<&Cell> = ordered.iter().map(|(_, cell)| *cell).collect();
    let labels: Vec<String> = ordered.iter().map(|(key, _)| key.label(market)).collect();
    let last = cells.last()?;
    combine(
        &cells,
        cells.iter().map(|cell| cell.value).sum(),
        last.period_end,
        format!("TTM = {}", labels.join(" + ")),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn cell(value: f64, end: Date, known_at: &str, vintage: &str) -> Cell {
        Cell {
            value,
            unit: "USD".into(),
            period_end: end,
            known_at: known_at.parse().unwrap(),
            known_at_basis: "source_instant".into(),
            source_known_at: None,
            form: Some("10-Q".into()),
            vintage_id: vintage.into(),
            formula: None,
        }
    }

    #[test]
    fn fifty_two_week_years_land_on_the_quarter_grid() {
        assert_eq!(
            SpanKind::of(date(2023, 10, 1), date(2024, 9, 28)),
            Some(SpanKind::Year)
        );
        assert_eq!(
            SpanKind::of(date(2024, 9, 29), date(2024, 12, 28)),
            Some(SpanKind::Quarter)
        );
        assert_eq!(
            SpanKind::of(date(2024, 9, 29), date(2025, 6, 28)),
            Some(SpanKind::NineMonths)
        );
        let apple = FiscalCalendar { year_end_month: 9 };
        assert_eq!(apple.position(date(2024, 9, 28)), Some((2024, 4)));
        assert_eq!(apple.position(date(2024, 12, 28)), Some((2025, 1)));
        assert_eq!(apple.position(date(2025, 3, 29)), Some((2025, 2)));
        // A year ending on the first days of October still belongs to September.
        assert_eq!(apple.position(date(2022, 10, 1)), Some((2022, 4)));
        let calendar = FiscalCalendar { year_end_month: 12 };
        assert_eq!(calendar.position(date(2024, 9, 30)), Some((2024, 3)));
        assert_eq!(calendar.position(date(2025, 1, 2)), Some((2024, 4)));
        assert_eq!(calendar.position(date(2024, 8, 31)), None);
    }

    #[test]
    fn labels_follow_each_market() {
        assert_eq!(PeriodKey::year(2025).label(Market::Us), "FY2025");
        assert_eq!(PeriodKey::quarter(2026, 1).label(Market::Us), "Q1 FY2026");
        assert_eq!(PeriodKey::year(2024).label(Market::Br), "2024");
        assert_eq!(PeriodKey::quarter(2024, 3).label(Market::Br), "3T24");
        assert_eq!(PeriodKey::quarter(2009, 4).label(Market::Br), "4T09");
    }

    /// Brief PR1 test: Q4 and YTD differencing, with `known_at = max(inputs)`.
    #[test]
    fn q4_and_ytd_differencing_take_the_latest_input_known_at() {
        let mut inputs = FlowInputs::default();
        let q1 = cell(10.0, date(2024, 3, 31), "2024-05-01T20:00:00Z", "q1");
        let h1 = cell(25.0, date(2024, 6, 30), "2024-08-01T20:00:00Z", "h1");
        let m9 = cell(45.0, date(2024, 9, 30), "2024-11-01T20:00:00Z", "m9");
        let fy = cell(70.0, date(2024, 12, 31), "2025-02-20T21:00:00Z", "fy");
        inputs.three_month.insert((2024, 1), q1);
        inputs.ytd.insert((2024, 2), h1);
        inputs.ytd.insert((2024, 3), m9.clone());
        inputs.ytd.insert((2024, 4), fy.clone());
        let quarters = inputs.quarterly(Market::Us, true);
        let values: Vec<f64> = quarters.values().map(|c| c.value).collect();
        assert_eq!(values, [10.0, 15.0, 20.0, 25.0]);
        let q4 = &quarters[&PeriodKey::quarter(2024, 4)];
        assert_eq!(q4.known_at, fy.known_at.max(m9.known_at));
        assert_eq!(q4.known_at, fy.known_at);
        assert_eq!(q4.period_end, date(2024, 12, 31));
        assert_eq!(q4.vintage_id, "derived(fy|m9)");
        assert_eq!(q4.formula.as_deref(), Some("FY2024 − 9M FY2024"));
        assert!(q4.form.is_none());
        let q2 = &quarters[&PeriodKey::quarter(2024, 2)];
        assert_eq!(q2.formula.as_deref(), Some("6M FY2024 − Q1 FY2024"));
        assert_eq!(
            inputs.quarterly(Market::Br, true)[&PeriodKey::quarter(2024, 4)]
                .formula
                .as_deref(),
            Some("2024 − 9M 2024")
        );
        // A restated 9M input known after the FY moves the derived Q4 to its instant.
        let late = cell(44.0, date(2024, 9, 30), "2025-03-01T12:00:00Z", "m9b");
        inputs.ytd.insert((2024, 3), late.clone());
        let q4 = &inputs.quarterly(Market::Us, true)[&PeriodKey::quarter(2024, 4)];
        assert_eq!((q4.value, q4.known_at), (26.0, late.known_at));
        // Without differencing (shares), only reported quarters exist.
        assert_eq!(inputs.quarterly(Market::Us, false).len(), 1);
        // A missing input means no derived quarter.
        inputs.ytd.remove(&(2024, 3));
        let quarters = inputs.quarterly(Market::Us, true);
        assert!(!quarters.contains_key(&PeriodKey::quarter(2024, 3)));
        assert!(!quarters.contains_key(&PeriodKey::quarter(2024, 4)));
    }

    /// Brief PR1 test: TTM is null when the latest four quarters have a gap.
    #[test]
    fn ttm_needs_four_contiguous_quarters() {
        let at = "2025-01-01T00:00:00Z";
        let mut quarters = BTreeMap::new();
        for (fy, q, value) in [
            (2024, 2, 2.0),
            (2024, 3, 3.0),
            (2024, 4, 4.0),
            (2025, 1, 5.0),
        ] {
            quarters.insert(
                PeriodKey::quarter(fy, q),
                cell(value, date(2025, 1, 1), at, "v"),
            );
        }
        let sum = ttm(&quarters, Market::Us).unwrap();
        assert_eq!(sum.value, 14.0);
        assert_eq!(
            sum.formula.as_deref(),
            Some("TTM = Q2 FY2024 + Q3 FY2024 + Q4 FY2024 + Q1 FY2025")
        );
        // Q2 FY2025 known, Q1 FY2025 missing: the latest four have a gap.
        quarters.remove(&PeriodKey::quarter(2025, 1));
        quarters.insert(
            PeriodKey::quarter(2025, 2),
            cell(6.0, date(2025, 1, 1), at, "v"),
        );
        assert!(ttm(&quarters, Market::Us).is_none());
        // Fewer than four quarters.
        let three: BTreeMap<_, _> = quarters.into_iter().take(3).collect();
        assert!(ttm(&three, Market::Us).is_none());
    }
}
