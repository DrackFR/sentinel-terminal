//! The live `ref.snapshot` fields computed from stored facts: `shares_out`,
//! `revenue_ttm`, `book_value`, `net_debt` and `eps_ttm`. The desktop `derive.ts`
//! formulas (P/S, P/B, EV, EV/R, Trl P/E) consume them; every other snapshot field stays
//! "Not reported" in this slice.

use std::collections::BTreeMap;
use std::sync::Arc;

use arrow_array::builder::{Float64Builder, StringBuilder};
use arrow_array::{ArrayRef, RecordBatch};
use jiff::Timestamp;

use super::arrow::{batch, ref_snapshot_schema};
use super::lines::{line_def, Line, Market, DEI_SHARES_OUTSTANDING, DEI_TAXONOMY};
use super::period::{combine, ttm, Cell, FiscalCalendar, Freq, PeriodKey};
use super::statement::{latest_per_key, line_series, visible_facts};
use super::{Fact, FundamentalsError, IssuerId};
use crate::Figi;

/// The field ids this module fills, in output order.
pub const SNAPSHOT_FIELDS: [&str; 5] = [
    "shares_out",
    "revenue_ttm",
    "book_value",
    "net_debt",
    "eps_ttm",
];

/// Cover-page shares outstanding (US only): the values of the latest date in the
/// latest-known filing for that date. More than one distinct value there means several
/// share classes, so the field is `None` (brief §5 accepted risk).
pub(crate) fn shares_outstanding<'f>(facts: impl IntoIterator<Item = &'f Fact>) -> Option<Cell> {
    let candidates: Vec<&Fact> = facts
        .into_iter()
        .filter(|fact| {
            fact.taxonomy == DEI_TAXONOMY
                && fact.concept == DEI_SHARES_OUTSTANDING
                && fact.unit == "shares"
        })
        .collect();
    let latest_end = candidates.iter().map(|fact| fact.period_end).max()?;
    let on_date: Vec<&&Fact> = candidates
        .iter()
        .filter(|fact| fact.period_end == latest_end)
        .collect();
    let newest = on_date
        .iter()
        .map(|fact| (fact.known_at, fact.vintage_id.as_str()))
        .max()?;
    let filing: Vec<&&&Fact> = on_date
        .iter()
        .filter(|fact| (fact.known_at, fact.vintage_id.as_str()) == newest)
        .collect();
    let first = filing.first()?;
    if filing
        .iter()
        .any(|fact| fact.value.to_bits() != first.value.to_bits())
    {
        return None;
    }
    Some(Cell::from_fact(first))
}

/// The value of the latest period of a quarterly series.
fn latest(series: &BTreeMap<PeriodKey, Cell>) -> Option<&Cell> {
    series.values().next_back()
}

/// Builds the live `ref.snapshot` rows of one listing.
///
/// `facts` must be read with `latest_per_key = false`: the multi-class check on the
/// cover-page shares needs every value of one filing (a latest-per-key read keeps one).
/// `share_class` (`ON`, `PN`, …) selects the CVM EPS sub-account. Each field is always
/// emitted; an unavailable one has a null value. Derived fields carry `known_at =
/// max(inputs)` and their formula.
///
/// # Errors
///
/// [`FundamentalsError::FutureRowInInput`] if a row has `known_at > as_of` (D3);
/// [`FundamentalsError::InvalidInput`] for a malformed batch or another issuer's rows.
pub fn snapshot_fields(
    figi: &Figi,
    issuer: &IssuerId,
    facts: &RecordBatch,
    share_class: Option<&str>,
    as_of: Timestamp,
) -> Result<RecordBatch, FundamentalsError> {
    let market = Market::of(issuer);
    let all = visible_facts(issuer, facts, as_of)?;
    let calendar = FiscalCalendar::infer(&all);
    let latest_rows = latest_per_key(&all);
    let quarterly = |line: Line| {
        line_series(
            line_def(line),
            market,
            &latest_rows,
            calendar,
            Freq::Quarterly,
            share_class,
        )
    };
    let shares_out = match market {
        Market::Us => shares_outstanding(&all),
        Market::Br => None,
    };
    let revenue_ttm = ttm(&quarterly(Line::Revenue), market);
    let book_value = latest(&quarterly(Line::TotalEquity)).cloned();
    let net_debt = {
        let cash = quarterly(Line::Cash);
        let current = quarterly(Line::DebtCurrent);
        let noncurrent = quarterly(Line::DebtNoncurrent);
        cash.iter().next_back().and_then(|(key, cash)| {
            let (current, noncurrent) = (current.get(key)?, noncurrent.get(key)?);
            combine(
                &[current, noncurrent, cash],
                current.value + noncurrent.value - cash.value,
                cash.period_end,
                format!(
                    "Debt, current + Debt, non-current − Cash & equivalents ({})",
                    key.label(market)
                ),
            )
        })
    };
    let eps_line = match market {
        Market::Us => Line::EpsDiluted,
        Market::Br => Line::EpsBasic,
    };
    let eps_ttm = ttm(&quarterly(eps_line), market);
    let cells = [shares_out, revenue_ttm, book_value, net_debt, eps_ttm];

    let mut figis = StringBuilder::new();
    let mut fields = StringBuilder::new();
    let mut values = Float64Builder::with_capacity(cells.len());
    let mut texts = StringBuilder::new();
    let mut units = StringBuilder::new();
    let mut sources = StringBuilder::new();
    let mut known_at = StringBuilder::new();
    let mut formulas = StringBuilder::new();
    for (field, cell) in SNAPSHOT_FIELDS.iter().zip(&cells) {
        figis.append_value(figi.as_str());
        fields.append_value(field);
        values.append_option(cell.as_ref().map(|c| c.value));
        texts.append_null();
        units.append_option(cell.as_ref().map(|c| c.unit.as_str()));
        sources.append_value(market.source());
        known_at.append_option(cell.as_ref().map(|c| c.known_at.to_string()));
        formulas.append_option(cell.as_ref().and_then(|c| c.formula.as_deref()));
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(figis.finish()),
        Arc::new(fields.finish()),
        Arc::new(values.finish()),
        Arc::new(texts.finish()),
        Arc::new(units.finish()),
        Arc::new(sources.finish()),
        Arc::new(known_at.finish()),
        Arc::new(formulas.finish()),
    ];
    batch(ref_snapshot_schema(), columns)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use arrow_array::{Array, Float64Array, StringArray};
    use jiff::civil::date;

    use super::super::statement::tests::{apple, rows_batch, us, Row};
    use super::*;

    fn field(batch: &RecordBatch, name: &str) -> (Option<f64>, Option<String>, Option<String>) {
        let ids = batch
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let values = batch
            .column(2)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        let known = batch
            .column(6)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let formula = batch
            .column(7)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let i = (0..batch.num_rows())
            .find(|&i| ids.value(i) == name)
            .unwrap();
        let opt = |a: &StringArray| (!a.is_null(i)).then(|| a.value(i).to_owned());
        (
            (!values.is_null(i)).then(|| values.value(i)),
            opt(known),
            opt(formula),
        )
    }

    fn shares(value: f64, vintage: &'static str, known_at: &'static str) -> Row {
        Row {
            taxonomy: "dei",
            concept: "EntityCommonStockSharesOutstanding",
            unit: "shares",
            ..us("x", None, date(2024, 10, 18), value, vintage, known_at)
        }
    }

    #[test]
    fn snapshot_fields_from_facts() {
        let figi = Figi::parse("BBG000B9XRY4").unwrap();
        let fs = date(2023, 10, 1);
        let q = |concept, end, value, known_at| us(concept, Some(fs), end, value, "v", known_at);
        let mut rows = vec![
            shares(15_000.0, "a", "2024-11-01T10:30:00Z"),
            // Revenue: Q1 = 120, 6M = 210, 9M = 296, FY = 391 → Q2 90, Q3 86, Q4 95.
            q(
                "Revenues",
                date(2023, 12, 30),
                120.0,
                "2024-02-02T21:00:00Z",
            ),
            q("Revenues", date(2024, 3, 30), 210.0, "2024-05-03T21:00:00Z"),
            q("Revenues", date(2024, 6, 29), 296.0, "2024-08-02T21:00:00Z"),
            q("Revenues", date(2024, 9, 28), 391.0, "2024-11-01T10:30:00Z"),
            us(
                "StockholdersEquity",
                None,
                date(2024, 9, 28),
                57.0,
                "v",
                "2024-11-01T10:30:00Z",
            ),
            us(
                "CashAndCashEquivalentsAtCarryingValue",
                None,
                date(2024, 9, 28),
                30.0,
                "v",
                "2024-11-01T10:30:00Z",
            ),
            us(
                "LongTermDebtCurrent",
                None,
                date(2024, 9, 28),
                10.0,
                "v",
                "2024-11-01T10:30:00Z",
            ),
            us(
                "LongTermDebtNoncurrent",
                None,
                date(2024, 9, 28),
                86.0,
                "v",
                "2024-11-01T10:30:00Z",
            ),
        ];
        let at = "2025-01-01T00:00:00Z".parse().unwrap();
        let out = snapshot_fields(&figi, &apple(), &rows_batch(&apple(), &rows), None, at).unwrap();
        assert_eq!(out.num_rows(), 5);
        assert_eq!(field(&out, "shares_out").0, Some(15_000.0));
        let (revenue, known, formula) = field(&out, "revenue_ttm");
        assert_eq!(revenue, Some(391.0));
        // known_at = max(inputs): the 10-K, which feeds the derived Q4.
        assert_eq!(known.as_deref(), Some("2024-11-01T10:30:00Z"));
        assert_eq!(
            formula.as_deref(),
            Some("TTM = Q1 FY2024 + Q2 FY2024 + Q3 FY2024 + Q4 FY2024")
        );
        assert_eq!(field(&out, "book_value").0, Some(57.0));
        assert_eq!(field(&out, "net_debt").0, Some(66.0));
        assert_eq!(field(&out, "eps_ttm").0, None);
        // Two classes on one cover page: no single share count.
        rows.push(shares(5_000.0, "a", "2024-11-01T10:30:00Z"));
        let out = snapshot_fields(&figi, &apple(), &rows_batch(&apple(), &rows), None, at).unwrap();
        assert_eq!(field(&out, "shares_out").0, None);
    }
}
