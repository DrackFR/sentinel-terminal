//! Point-in-time metric vintages for SQQ `fa.*` fields (SQuant batch SQ-2).
//!
//! SQQ reads fundamentals as `fundamentals_pit` rows: one value per (metric, fiscal
//! period) per publication, keyed by `known_at`. Sentinel stores raw filing facts
//! (`fundamentals_facts`), so the host derives those rows here with the SAME line maps
//! and period rules as the `FA` statements ([`super::statement`]): for every distinct
//! publication instant `k` of the issuer, the statement lines are rebuilt from the facts
//! with `known_at <= k`, and a row is emitted whenever a (metric, period) value appears or
//! changes. Its `known_at` is `k`, the first instant at which that value was computable
//! from public filings, so a row never carries a value earlier than its inputs (Rule D3).

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::Timestamp;

use super::lines::{layout_supported, line_def, Line, Market};
use super::period::{combine, Cell, FiscalCalendar, Freq, PeriodKey};
use super::statement::{latest_per_key, line_series};
use super::{Fact, IssuerId};

/// SQQ metric names (`fields.toml` `column`) and the `FA` line each one reads. `ebitda`
/// has no line in Sentinel's frozen maps and is deliberately absent (the host reports it
/// as having no data source). `total_debt` is `DebtCurrent + DebtNoncurrent`.
pub const SQQ_METRIC_LINES: [(&str, Line); 9] = [
    ("revenue", Line::Revenue),
    ("ebit", Line::OperatingIncome),
    ("net_income", Line::NetIncome),
    ("eps_diluted", Line::EpsDiluted),
    ("total_assets", Line::TotalAssets),
    ("total_equity", Line::TotalEquity),
    ("operating_cash_flow", Line::OperatingCashFlow),
    ("capex", Line::Capex),
    ("shares_outstanding", Line::DilutedShares),
];

/// The derived SQQ metric (sum of two lines of the same period).
pub const SQQ_TOTAL_DEBT: &str = "total_debt";

/// SQQ fundamentals metrics with no source in Sentinel's store.
pub const SQQ_METRICS_WITHOUT_SOURCE: [&str; 1] = ["ebitda"];

/// One `fundamentals_pit` row.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricVintage {
    pub metric: &'static str,
    pub fiscal_year: i32,
    /// `FY` or `Q1`..`Q4`.
    pub fiscal_period: &'static str,
    pub period_end: Date,
    pub value: f64,
    pub unit: String,
    /// Unique per (issuer, publication instant).
    pub vintage_id: String,
    pub known_at: Timestamp,
}

type Series = BTreeMap<PeriodKey, Cell>;

fn metric_series(
    market: Market,
    facts: &[&Fact],
    calendar: FiscalCalendar,
    share_class: Option<&str>,
) -> Vec<(&'static str, Series)> {
    let both = |line: Line| {
        let def = line_def(line);
        let mut s = line_series(def, market, facts, calendar, Freq::Quarterly, share_class);
        s.extend(line_series(
            def,
            market,
            facts,
            calendar,
            Freq::Annual,
            share_class,
        ));
        s
    };
    let mut out: Vec<(&'static str, Series)> = SQQ_METRIC_LINES
        .iter()
        .map(|(metric, line)| (*metric, both(*line)))
        .collect();
    let current = both(Line::DebtCurrent);
    let noncurrent = both(Line::DebtNoncurrent);
    let debt: Series = current
        .iter()
        .filter_map(|(key, a)| {
            let b = noncurrent.get(key)?;
            let cell = combine(
                &[a, b],
                a.value + b.value,
                a.period_end,
                "debt current + debt noncurrent".to_owned(),
            )?;
            Some((*key, cell))
        })
        .collect();
    out.push((SQQ_TOTAL_DEBT, debt));
    out
}

/// Every metric vintage of one issuer's facts (any order; any `known_at`).
///
/// Facts of another issuer are ignored. An issuer whose layout the `FA` maps do not
/// support (banks, insurers, IFRS/20-F, non-USD US filers) yields no rows.
#[must_use]
pub fn metric_vintages(
    issuer: &IssuerId,
    facts: &[Fact],
    share_class: Option<&str>,
) -> Vec<MetricVintage> {
    let market = Market::of(issuer);
    let mut mine: Vec<&Fact> = facts
        .iter()
        .filter(|f| f.issuer_scheme == issuer.scheme() && f.issuer_id == issuer.value())
        .collect();
    mine.sort_by_key(|f| f.known_at);
    let mut instants: Vec<Timestamp> = mine.iter().map(|f| f.known_at).collect();
    instants.dedup();
    let mut last: BTreeMap<(&'static str, PeriodKey), f64> = BTreeMap::new();
    let mut out = Vec::new();
    for k in instants {
        let visible_owned: Vec<Fact> = mine
            .iter()
            .take_while(|f| f.known_at <= k)
            .map(|f| (*f).clone())
            .collect();
        if !layout_supported(market, &visible_owned) {
            continue;
        }
        let calendar = FiscalCalendar::infer(&visible_owned);
        let latest = latest_per_key(&visible_owned);
        let vintage_id = format!("sqq:{}:{}", issuer.value(), k.as_nanosecond());
        for (metric, series) in metric_series(market, &latest, calendar, share_class) {
            for (key, cell) in series {
                if !cell.value.is_finite() {
                    continue;
                }
                let slot = (metric, key);
                if last.get(&slot).is_some_and(|v| v.to_bits() == cell.value.to_bits()) {
                    continue;
                }
                last.insert(slot, cell.value);
                out.push(MetricVintage {
                    metric,
                    fiscal_year: key.fiscal_year,
                    fiscal_period: key.fiscal_period(),
                    period_end: cell.period_end,
                    value: cell.value,
                    unit: cell.unit.clone(),
                    vintage_id: vintage_id.clone(),
                    known_at: k,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::SecCik;

    fn fact(concept: &str, start: Date, end: Date, value: f64, vintage: &str, known: &str) -> Fact {
        Fact {
            issuer_scheme: "sec_cik".into(),
            issuer_id: "0000320193".into(),
            source: "sec_edgar".into(),
            form: "10-Q".into(),
            filing_key: vintage.into(),
            taxonomy: "us-gaap".into(),
            concept: concept.into(),
            concept_label: None,
            consolidation: None,
            unit: "USD".into(),
            period_start: Some(start),
            period_end: end,
            value,
            vintage_id: vintage.into(),
            known_at: known.parse().unwrap(),
            known_at_basis: "official_acceptance".into(),
            source_known_at: None,
        }
    }

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn a_value_first_appears_at_its_filing_and_a_restatement_is_a_new_vintage() {
        let issuer = IssuerId::SecCik(SecCik::parse("0000320193").unwrap());
        let facts = vec![
            fact("Revenues", d("2023-10-01"), d("2024-09-28"), 100.0, "a24", "2024-11-01T21:00:00Z"),
            fact("Revenues", d("2024-09-29"), d("2024-12-28"), 30.0, "q1", "2025-01-31T21:00:00Z"),
            // A later filing restates the fiscal year.
            fact("Revenues", d("2023-10-01"), d("2024-09-28"), 101.0, "a25", "2025-11-01T21:00:00Z"),
        ];
        let rows = metric_vintages(&issuer, &facts, None);
        let fy: Vec<_> = rows
            .iter()
            .filter(|r| r.metric == "revenue" && r.fiscal_period == "FY" && r.fiscal_year == 2024)
            .map(|r| (r.value, r.known_at.to_string()))
            .collect();
        assert_eq!(
            fy,
            [
                (100.0, "2024-11-01T21:00:00Z".to_owned()),
                (101.0, "2025-11-01T21:00:00Z".to_owned())
            ]
        );
        // No row is known before the first filing.
        assert!(rows
            .iter()
            .all(|r| r.known_at >= "2024-11-01T21:00:00Z".parse::<Timestamp>().unwrap()));
        assert!(rows.iter().any(|r| r.fiscal_period == "Q1" && r.value == 30.0));
    }
}
