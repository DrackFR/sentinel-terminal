//! The `fa.statements` table: lines as rows, fiscal periods as columns, newest last.
//!
//! Values are "as restated": for every stored key (taxonomy, concept, unit,
//! consolidation, period) the latest-known row at `as_of` wins (the storage read with
//! `latest_per_key = true` already returns exactly these; this module re-applies the rule
//! so it also accepts the full history). Then, per line and period, the best match of
//! the frozen map wins: `con` before `ind` (CVM), then tag priority (US).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use arrow_array::builder::{
    BooleanBuilder, Float64Builder, StringBuilder, UInt16Builder, UInt32Builder,
};
use arrow_array::{ArrayRef, RecordBatch};
use jiff::Timestamp;

use super::arrow::{batch, fa_statement_schema, facts_from_batch};
use super::lines::{
    layout_supported, line_def, match_rank, BrMap, Derivation, Kind, LineDef, Market, Statement,
    UsMap, CONSOLIDATED, LINES,
};
use super::period::{combine, Cell, FiscalCalendar, FlowInputs, Freq, PeriodKey, SpanKind};
use super::{Fact, FundamentalsError, IssuerId};

/// Decodes, checks issuer and `as_of` (Rule D3), and keeps the latest-known row per key.
pub(crate) fn visible_facts(
    issuer: &IssuerId,
    facts: &RecordBatch,
    as_of: Timestamp,
) -> Result<Vec<Fact>, FundamentalsError> {
    let facts = facts_from_batch(facts)?;
    for fact in &facts {
        if fact.issuer_scheme != issuer.scheme() || fact.issuer_id != issuer.value() {
            return Err(FundamentalsError::InvalidInput(
                "fact of another issuer in the input",
            ));
        }
        if fact.known_at > as_of {
            return Err(FundamentalsError::FutureRowInInput);
        }
    }
    Ok(facts)
}

/// The latest-known row per stored key (the storage `QUALIFY` order: `known_at DESC,
/// vintage_id DESC`; then the larger value, so the result never depends on row order).
pub(crate) fn latest_per_key<'f>(facts: impl IntoIterator<Item = &'f Fact>) -> Vec<&'f Fact> {
    type Key<'a> = (
        &'a str,
        &'a str,
        &'a str,
        Option<&'a str>,
        Option<jiff::civil::Date>,
        jiff::civil::Date,
    );
    let mut latest: HashMap<Key<'f>, &'f Fact> = HashMap::new();
    for fact in facts {
        let key = (
            fact.taxonomy.as_str(),
            fact.concept.as_str(),
            fact.unit.as_str(),
            fact.consolidation.as_deref(),
            fact.period_start,
            fact.period_end,
        );
        let newer = |old: &Fact| {
            (fact.known_at, &fact.vintage_id)
                .cmp(&(old.known_at, &old.vintage_id))
                .then(fact.value.total_cmp(&old.value))
                .is_gt()
        };
        match latest.get(&key) {
            Some(old) if !newer(old) => {}
            _ => {
                latest.insert(key, fact);
            }
        }
    }
    let mut out: Vec<&Fact> = latest.into_values().collect();
    out.sort_by(|a, b| {
        (&a.concept, a.period_end, a.period_start, &a.vintage_id).cmp(&(
            &b.concept,
            b.period_end,
            b.period_start,
            &b.vintage_id,
        ))
    });
    out
}

/// Better candidate first: consolidated, then tag priority, then latest known.
fn better(a: (usize, &Fact), b: (usize, &Fact)) -> bool {
    let rank = |(tag, fact): (usize, &Fact)| {
        (
            fact.consolidation.is_some() && fact.consolidation.as_deref() != Some(CONSOLIDATED),
            tag,
            std::cmp::Reverse(fact.known_at),
            std::cmp::Reverse(fact.vintage_id.clone()),
            std::cmp::Reverse(fact.value.to_bits()),
        )
    };
    rank(a) < rank(b)
}

fn keep_best<'a, K: Ord>(
    slots: &mut BTreeMap<K, (usize, &'a Fact)>,
    key: K,
    candidate: (usize, &'a Fact),
) {
    let replace = slots
        .get(&key)
        .is_none_or(|current| better(candidate, *current));
    if replace {
        // `slots` holds references into the caller's facts, so this is a cheap swap.
        let _ = slots.insert(key, candidate);
    }
}

/// The per-period values of one line (mapped or derived) for `freq`.
pub(crate) fn line_series(
    def: &LineDef,
    market: Market,
    facts: &[&Fact],
    calendar: FiscalCalendar,
    freq: Freq,
    share_class: Option<&str>,
) -> BTreeMap<PeriodKey, Cell> {
    let derivation = match (market, def.us, def.br) {
        (Market::Us, UsMap::Derived(d), _) | (Market::Br, _, BrMap::Derived(d)) => Some(d),
        (Market::Us, UsMap::Absent, _) | (Market::Br, _, BrMap::NotCaptured | BrMap::Absent) => {
            return BTreeMap::new();
        }
        _ => None,
    };
    if let Some(derivation) = derivation {
        return derived_series(derivation, market, facts, calendar, freq, share_class);
    }
    let matched = facts
        .iter()
        .filter_map(|fact| Some((match_rank(def, market, fact, share_class)?, *fact)));
    match def.kind {
        Kind::Stock => {
            let mut slots = BTreeMap::new();
            for (rank, fact) in matched.filter(|(_, fact)| fact.period_start.is_none()) {
                let Some((fy, q)) = calendar.position(fact.period_end) else {
                    continue;
                };
                let key = match freq {
                    Freq::Annual if q == 4 => PeriodKey::year(fy),
                    Freq::Annual => continue,
                    Freq::Quarterly => PeriodKey::quarter(fy, q),
                };
                keep_best(&mut slots, key, (rank, fact));
            }
            slots
                .into_iter()
                .map(|(key, (_, fact))| (key, Cell::from_fact(fact)))
                .collect()
        }
        Kind::Flow => {
            let mut three_month = BTreeMap::new();
            let mut ytd = BTreeMap::new();
            for (rank, fact) in matched {
                let Some(start) = fact.period_start else {
                    continue;
                };
                let (Some(span), Some((fy, q))) = (
                    SpanKind::of(start, fact.period_end),
                    calendar.position(fact.period_end),
                ) else {
                    continue;
                };
                match (span, q) {
                    (SpanKind::Quarter, _) => keep_best(&mut three_month, (fy, q), (rank, fact)),
                    (SpanKind::SixMonths, 2) | (SpanKind::NineMonths, 3) | (SpanKind::Year, 4) => {
                        keep_best(&mut ytd, (fy, q), (rank, fact));
                    }
                    _ => {}
                }
            }
            let cells = |slots: BTreeMap<(i32, u8), (usize, &Fact)>| {
                slots
                    .into_iter()
                    .map(|(key, (_, fact))| (key, Cell::from_fact(fact)))
                    .collect()
            };
            let inputs = FlowInputs {
                three_month: cells(three_month),
                ytd: cells(ytd),
            };
            match freq {
                Freq::Annual => inputs.annual(),
                Freq::Quarterly => inputs.quarterly(market, def.unit.differenced()),
            }
        }
    }
}

fn derived_series(
    derivation: Derivation,
    market: Market,
    facts: &[&Fact],
    calendar: FiscalCalendar,
    freq: Freq,
    share_class: Option<&str>,
) -> BTreeMap<PeriodKey, Cell> {
    let (left, right, sign, op) = match derivation {
        Derivation::Sum(a, b) => (a, b, 1.0, "+"),
        Derivation::Difference(a, b) => (a, b, -1.0, "−"),
    };
    let (left_def, right_def) = (line_def(left), line_def(right));
    let lhs = line_series(left_def, market, facts, calendar, freq, share_class);
    let rhs = line_series(right_def, market, facts, calendar, freq, share_class);
    lhs.iter()
        .filter_map(|(key, a)| {
            let b = rhs.get(key)?;
            let formula = format!(
                "{} {op} {}",
                left_def.label(market),
                right_def.label(market)
            );
            Some((
                *key,
                combine(&[a, b], a.value + sign * b.value, a.period_end, formula)?,
            ))
        })
        .collect()
}

/// Builds the `fa.statements` table of one statement.
///
/// `facts` are `fundamentals_facts` rows of `issuer` read at `as_of` (either
/// `latest_per_key` mode). `periods` caps the columns (`usize::MAX`: every stored period);
/// the newest are kept, oldest first. `share_class` (`ON`, `PN`, …) selects
/// the CVM EPS sub-account; it is ignored for US issuers.
///
/// # Errors
///
/// - [`FundamentalsError::FutureRowInInput`] if a row has `known_at > as_of` (D3);
/// - [`FundamentalsError::UnsupportedLayout`] for banks, insurers, IFRS/20-F and non-USD
///   US filers (and for an issuer with no facts at all);
/// - [`FundamentalsError::InvalidInput`] for a malformed batch or another issuer's rows.
pub fn build_statement(
    issuer: &IssuerId,
    facts: &RecordBatch,
    statement: Statement,
    freq: Freq,
    periods: usize,
    share_class: Option<&str>,
    as_of: Timestamp,
) -> Result<RecordBatch, FundamentalsError> {
    let market = Market::of(issuer);
    let all = visible_facts(issuer, facts, as_of)?;
    if !layout_supported(market, &all) {
        return Err(FundamentalsError::UnsupportedLayout);
    }
    let calendar = FiscalCalendar::infer(&all);
    let latest = latest_per_key(&all);
    let lines: Vec<(&LineDef, BTreeMap<PeriodKey, Cell>)> = LINES
        .iter()
        .filter(|def| def.statement == statement && def.shown(market))
        .map(|def| {
            let series = line_series(def, market, &latest, calendar, freq, share_class);
            (def, series)
        })
        .collect();
    let named: Vec<(&'static str, &'static str, &BTreeMap<PeriodKey, Cell>)> = lines
        .iter()
        .map(|(def, series)| (def.id, def.label(market), series))
        .collect();
    table_batch(market, &named, periods)
}

/// Writes `fa_statement_schema` rows for named per-period series (one row per line ×
/// column). The columns are the union of the series' periods, the newest `periods` kept,
/// oldest first.
pub(crate) fn table_batch(
    market: Market,
    lines: &[(&str, &str, &BTreeMap<PeriodKey, Cell>)],
    periods: usize,
) -> Result<RecordBatch, FundamentalsError> {
    let mut columns: BTreeMap<PeriodKey, jiff::civil::Date> = BTreeMap::new();
    for (_, _, series) in lines {
        for (key, cell) in series.iter() {
            let end = columns.entry(*key).or_insert(cell.period_end);
            *end = (*end).max(cell.period_end);
        }
    }
    let skip = columns.len().saturating_sub(periods);
    let columns: Vec<(PeriodKey, jiff::civil::Date)> = columns.into_iter().skip(skip).collect();
    let rows = lines.len() * columns.len();
    let mut line_id = StringBuilder::new();
    let mut line_label = StringBuilder::new();
    let mut line_order = UInt32Builder::with_capacity(rows);
    let mut period_label = StringBuilder::new();
    let mut period_order = UInt32Builder::with_capacity(rows);
    let mut fiscal_year = UInt16Builder::with_capacity(rows);
    let mut fiscal_period = StringBuilder::new();
    let mut period_end = StringBuilder::new();
    let mut value = Float64Builder::with_capacity(rows);
    let mut unit = StringBuilder::new();
    let mut form = StringBuilder::new();
    let mut vintage_id = StringBuilder::new();
    let mut known_at = StringBuilder::new();
    let mut known_at_basis = StringBuilder::new();
    let mut formula = StringBuilder::new();
    let mut source_known_at = StringBuilder::new();
    let mut derived = BooleanBuilder::with_capacity(rows);
    for (line_index, (id, label, series)) in lines.iter().enumerate() {
        for (column_index, (key, end)) in columns.iter().enumerate() {
            let year = u16::try_from(key.fiscal_year)
                .map_err(|_| FundamentalsError::InvalidInput("fiscal year out of range"))?;
            line_id.append_value(id);
            line_label.append_value(label);
            line_order.append_value(u32::try_from(line_index).unwrap_or(u32::MAX));
            period_label.append_value(key.label(market));
            period_order.append_value(u32::try_from(column_index).unwrap_or(u32::MAX));
            fiscal_year.append_value(year);
            fiscal_period.append_value(key.fiscal_period());
            period_end.append_value(end.to_string());
            let cell = series.get(key);
            value.append_option(cell.map(|c| c.value));
            unit.append_option(cell.map(|c| c.unit.as_str()));
            form.append_option(cell.and_then(|c| c.form.as_deref()));
            vintage_id.append_option(cell.map(|c| c.vintage_id.as_str()));
            known_at.append_option(cell.map(|c| c.known_at.to_string()));
            known_at_basis.append_option(cell.map(|c| c.known_at_basis.as_str()));
            formula.append_option(cell.and_then(|c| c.formula.as_deref()));
            derived.append_value(cell.is_some_and(Cell::derived));
            source_known_at
                .append_option(cell.and_then(|c| c.source_known_at).map(|t| t.to_string()));
        }
    }
    let arrays: Vec<ArrayRef> = vec![
        Arc::new(line_id.finish()),
        Arc::new(line_label.finish()),
        Arc::new(line_order.finish()),
        Arc::new(period_label.finish()),
        Arc::new(period_order.finish()),
        Arc::new(fiscal_year.finish()),
        Arc::new(fiscal_period.finish()),
        Arc::new(period_end.finish()),
        Arc::new(value.finish()),
        Arc::new(unit.finish()),
        Arc::new(form.finish()),
        Arc::new(vintage_id.finish()),
        Arc::new(known_at.finish()),
        Arc::new(known_at_basis.finish()),
        Arc::new(formula.finish()),
        Arc::new(derived.finish()),
        Arc::new(source_known_at.finish()),
    ];
    batch(fa_statement_schema(), arrays)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use arrow_array::builder::FixedSizeBinaryBuilder;
    use arrow_array::{
        Array, BooleanArray, Date32Array, Float64Array, Int32Array, StringArray,
        TimestampNanosecondArray,
    };
    use jiff::civil::{date, Date};

    use super::super::arrow::{epoch_days, fundamental_facts_schema};
    use super::*;

    /// One synthetic stored fact row.
    #[derive(Clone)]
    pub(crate) struct Row {
        pub taxonomy: &'static str,
        pub concept: &'static str,
        pub label: Option<&'static str>,
        pub consolidation: Option<&'static str>,
        pub unit: &'static str,
        pub start: Option<Date>,
        pub end: Date,
        pub value: f64,
        pub form: &'static str,
        pub vintage: &'static str,
        pub known_at: &'static str,
    }

    pub(crate) fn us(
        concept: &'static str,
        start: Option<Date>,
        end: Date,
        value: f64,
        vintage: &'static str,
        known_at: &'static str,
    ) -> Row {
        Row {
            taxonomy: "us-gaap",
            concept,
            label: None,
            consolidation: None,
            unit: "USD",
            start,
            end,
            value,
            form: "10-K",
            vintage,
            known_at,
        }
    }

    pub(crate) fn rows_batch(issuer: &IssuerId, rows: &[Row]) -> RecordBatch {
        let n = rows.len();
        let text = |f: &dyn Fn(&Row) -> Option<String>| -> ArrayRef {
            Arc::new(rows.iter().map(f).collect::<StringArray>())
        };
        let ts = |f: &dyn Fn(&Row) -> i64| -> ArrayRef {
            Arc::new(
                TimestampNanosecondArray::from(rows.iter().map(f).collect::<Vec<_>>())
                    .with_timezone("UTC"),
            )
        };
        let sha = || -> ArrayRef {
            let mut b = FixedSizeBinaryBuilder::with_capacity(n, 32);
            for _ in rows {
                b.append_value([7u8; 32]).unwrap();
            }
            Arc::new(b.finish())
        };
        let ns = |s: &str| -> i64 {
            i64::try_from(s.parse::<Timestamp>().unwrap().as_nanosecond()).unwrap()
        };
        let columns: Vec<ArrayRef> = vec![
            text(&|_| Some(issuer.scheme().into())),
            text(&|_| Some(issuer.value().into())),
            text(&|r| {
                Some(
                    if r.taxonomy == "cvm" {
                        "cvm_dados_abertos"
                    } else {
                        "sec_edgar"
                    }
                    .into(),
                )
            }),
            text(&|r| Some(r.form.into())),
            text(&|r| Some(r.vintage.into())),
            text(&|r| Some(r.taxonomy.into())),
            text(&|r| Some(r.concept.into())),
            text(&|r| r.label.map(Into::into)),
            text(&|_| None),
            text(&|r| r.consolidation.map(Into::into)),
            text(&|_| None),
            text(&|r| Some(r.unit.into())),
            Arc::new(
                rows.iter()
                    .map(|r| r.start.map(epoch_days))
                    .collect::<Date32Array>(),
            ),
            Arc::new(
                rows.iter()
                    .map(|r| Some(epoch_days(r.end)))
                    .collect::<Date32Array>(),
            ),
            Arc::new(Int32Array::from(vec![None::<i32>; n])),
            text(&|_| None),
            Arc::new(Float64Array::from(
                rows.iter().map(|r| r.value).collect::<Vec<_>>(),
            )),
            text(&|r| Some(r.vintage.into())),
            ts(&|r| ns(r.known_at)),
            ts(&|r| ns(r.known_at)),
            text(&|_| Some("source_instant".into())),
            ts(&|r| ns(r.known_at)),
            sha(),
            sha(),
        ];
        RecordBatch::try_new(Arc::new(fundamental_facts_schema()), columns).unwrap()
    }

    pub(crate) fn apple() -> IssuerId {
        IssuerId::parse("sec_cik", "0000320193").unwrap()
    }

    fn values(batch: &RecordBatch, line: &str) -> Vec<(String, Option<f64>)> {
        let id = batch
            .column_by_name("line_id")
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let label = batch
            .column_by_name("period_label")
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let value = batch
            .column_by_name("value")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        (0..batch.num_rows())
            .filter(|&i| id.value(i) == line)
            .map(|i| {
                (
                    label.value(i).to_owned(),
                    (!value.is_null(i)).then(|| value.value(i)),
                )
            })
            .collect()
    }

    const AS_OF: &str = "2030-01-01T00:00:00Z";

    /// Brief PR1 test: line priority across a tag switch (first match per period wins).
    #[test]
    fn line_priority_across_a_tag_switch() {
        let fy = |y: i16| (Some(date(y - 1, 10, 1)), date(y, 9, 30));
        let (s16, e16) = fy(2016);
        let (s17, e17) = fy(2017);
        let (s18, e18) = fy(2018);
        let rows = [
            us(
                "SalesRevenueNet",
                s16,
                e16,
                215.0,
                "0000320193-16-000001",
                "2016-10-27T00:00:00Z",
            ),
            us(
                "SalesRevenueNet",
                s17,
                e17,
                229.0,
                "0000320193-17-000001",
                "2017-11-03T00:00:00Z",
            ),
            // After the switch the new tag also reports FY2017 as a comparative.
            us(
                "RevenueFromContractWithCustomerExcludingAssessedTax",
                s17,
                e17,
                229.5,
                "0000320193-18-000001",
                "2018-11-05T00:00:00Z",
            ),
            us(
                "RevenueFromContractWithCustomerExcludingAssessedTax",
                s18,
                e18,
                265.0,
                "0000320193-18-000001",
                "2018-11-05T00:00:00Z",
            ),
            // A lower-priority tag never wins over a higher one for the same period.
            us(
                "Revenues",
                s18,
                e18,
                999.0,
                "0000320193-18-000001",
                "2018-11-05T00:00:00Z",
            ),
        ];
        let batch = rows_batch(&apple(), &rows);
        let out = build_statement(
            &apple(),
            &batch,
            Statement::Income,
            Freq::Annual,
            5,
            None,
            AS_OF.parse().unwrap(),
        )
        .unwrap();
        assert_eq!(
            values(&out, "revenue"),
            [
                ("FY2016".to_owned(), Some(215.0)),
                ("FY2017".to_owned(), Some(229.5)),
                ("FY2018".to_owned(), Some(265.0)),
            ]
        );
        // The column cap keeps the newest periods, oldest first.
        let two = build_statement(
            &apple(),
            &batch,
            Statement::Income,
            Freq::Annual,
            2,
            None,
            AS_OF.parse().unwrap(),
        )
        .unwrap();
        assert_eq!(values(&two, "revenue")[0].0, "FY2017");
    }

    /// `usize::MAX` keeps every stored period, and each cell carries the source's publication
    /// instant (the test rows store it equal to `known_at`).
    #[test]
    fn all_periods_and_the_source_publication_instant_are_served() {
        let rows = [
            Row {
                taxonomy: "us-gaap",
                concept: "Revenues",
                label: None,
                consolidation: None,
                unit: "USD",
                start: Some(date(2016, 10, 1)),
                end: date(2017, 9, 30),
                value: 229.5,
                form: "10-K",
                vintage: "0000320193-17-000070",
                known_at: "2017-11-03T00:00:00Z",
            },
            Row {
                taxonomy: "us-gaap",
                concept: "Revenues",
                label: None,
                consolidation: None,
                unit: "USD",
                start: Some(date(2017, 10, 1)),
                end: date(2018, 9, 29),
                value: 265.0,
                form: "10-K",
                vintage: "0000320193-18-000145",
                known_at: "2018-11-05T00:00:00Z",
            },
        ];
        let batch = rows_batch(&apple(), &rows);
        let all = build_statement(
            &apple(),
            &batch,
            Statement::Income,
            Freq::Annual,
            usize::MAX,
            None,
            AS_OF.parse().unwrap(),
        )
        .unwrap();
        assert_eq!(values(&all, "revenue").len(), 2);
        let source = all
            .column_by_name("source_known_at_utc")
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let line = all
            .column_by_name("line_id")
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let row = (0..all.num_rows())
            .find(|i| line.value(*i) == "revenue")
            .unwrap();
        assert_eq!(source.value(row), "2017-11-03T00:00:00Z");
    }

    /// Brief PR1 test: the CVM code **and** description guard rejects a bank plan.
    #[test]
    fn cvm_description_guard_rejects_a_bank_plan() {
        let bank = IssuerId::parse("cnpj", "60746948000112").unwrap();
        let row = |code, label, value| Row {
            taxonomy: "cvm",
            concept: code,
            label: Some(label),
            consolidation: Some("con"),
            unit: "BRL",
            start: Some(date(2024, 1, 1)),
            end: date(2024, 12, 31),
            value,
            form: "DFP",
            vintage: "2024-12-31.v1",
            known_at: "2025-02-06T03:00:00Z",
        };
        // Same codes, bank meanings.
        let rows = [
            row("3.01", "Receitas da Intermediação Financeira", 100.0),
            row("3.02", "Despesas da Intermediação Financeira", -60.0),
        ];
        let batch = rows_batch(&bank, &rows);
        let at = AS_OF.parse().unwrap();
        assert_eq!(
            build_statement(
                &bank,
                &batch,
                Statement::Income,
                Freq::Annual,
                5,
                Some("PN"),
                at
            ),
            Err(FundamentalsError::UnsupportedLayout)
        );
        // The non-financial plan passes, with accents and case normalized.
        let petrobras = IssuerId::parse("cnpj", "33000167000101").unwrap();
        let rows = [
            row("3.01", "Receita de Venda de Bens e/ou Serviços", 490.0),
            row("3.02", "Custo dos Bens e/ou Serviços Vendidos", -250.0),
            // A code whose description does not match stays empty.
            row("3.03", "Receitas da Intermediação Financeira", 1.0),
            row("3.99.01.02", "PN", 2.5),
            row("3.99.01.01", "ON", 2.4),
        ];
        let batch = rows_batch(&petrobras, &rows);
        let out = build_statement(
            &petrobras,
            &batch,
            Statement::Income,
            Freq::Annual,
            5,
            Some("PN"),
            at,
        )
        .unwrap();
        assert_eq!(values(&out, "revenue"), [("2024".to_owned(), Some(490.0))]);
        assert_eq!(values(&out, "gross_profit"), [("2024".to_owned(), None)]);
        assert_eq!(values(&out, "eps_basic"), [("2024".to_owned(), Some(2.5))]);
        let derived = out
            .column_by_name("derived")
            .unwrap()
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        assert_eq!(derived.true_count(), 0);
    }

    #[test]
    fn future_rows_are_refused_and_ifrs_filers_unsupported() {
        let (s, e) = (Some(date(2023, 10, 1)), date(2024, 9, 28));
        let rows = [us(
            "Revenues",
            s,
            e,
            1.0,
            "0000320193-24-000001",
            "2024-11-01T10:30:00Z",
        )];
        let batch = rows_batch(&apple(), &rows);
        let before = "2024-11-01T10:29:59Z".parse().unwrap();
        assert_eq!(
            build_statement(
                &apple(),
                &batch,
                Statement::Income,
                Freq::Annual,
                5,
                None,
                before
            ),
            Err(FundamentalsError::FutureRowInInput)
        );
        let mut ifrs = rows[0].clone();
        ifrs.taxonomy = "ifrs-full";
        let batch = rows_batch(&apple(), &[ifrs]);
        assert_eq!(
            build_statement(
                &apple(),
                &batch,
                Statement::Income,
                Freq::Annual,
                5,
                None,
                AS_OF.parse().unwrap()
            ),
            Err(FundamentalsError::UnsupportedLayout)
        );
    }

    #[test]
    fn quarterly_cash_flow_and_free_cash_flow_are_derived() {
        let ytd = |concept, start: Date, end: Date, value, vintage, known_at| {
            us(concept, Some(start), end, value, vintage, known_at)
        };
        let fs = date(2023, 10, 1);
        let rows = [
            ytd(
                "NetCashProvidedByUsedInOperatingActivities",
                fs,
                date(2023, 12, 30),
                40.0,
                "q1",
                "2024-02-02T21:00:00Z",
            ),
            ytd(
                "NetCashProvidedByUsedInOperatingActivities",
                fs,
                date(2024, 3, 30),
                62.0,
                "q2",
                "2024-05-03T21:00:00Z",
            ),
            ytd(
                "NetCashProvidedByUsedInOperatingActivities",
                fs,
                date(2024, 6, 29),
                91.0,
                "q3",
                "2024-08-02T21:00:00Z",
            ),
            ytd(
                "NetCashProvidedByUsedInOperatingActivities",
                fs,
                date(2024, 9, 28),
                118.0,
                "fy",
                "2024-11-01T21:00:00Z",
            ),
            ytd(
                "PaymentsToAcquirePropertyPlantAndEquipment",
                fs,
                date(2023, 12, 30),
                2.0,
                "q1",
                "2024-02-02T21:00:00Z",
            ),
            ytd(
                "PaymentsToAcquirePropertyPlantAndEquipment",
                fs,
                date(2024, 3, 30),
                4.0,
                "q2",
                "2024-05-03T21:00:00Z",
            ),
        ];
        let batch = rows_batch(&apple(), &rows);
        let out = build_statement(
            &apple(),
            &batch,
            Statement::CashFlow,
            Freq::Quarterly,
            8,
            None,
            AS_OF.parse().unwrap(),
        )
        .unwrap();
        assert_eq!(
            values(&out, "cfo"),
            [
                ("Q1 FY2024".to_owned(), Some(40.0)),
                ("Q2 FY2024".to_owned(), Some(22.0)),
                ("Q3 FY2024".to_owned(), Some(29.0)),
                ("Q4 FY2024".to_owned(), Some(27.0)),
            ]
        );
        let fcf = values(&out, "fcf");
        assert_eq!(fcf[0], ("Q1 FY2024".to_owned(), Some(38.0)));
        assert_eq!(fcf[1], ("Q2 FY2024".to_owned(), Some(20.0)));
        assert_eq!(fcf[2].1, None);
    }

    /// Vertical slice 2 (PR3 review note): a reported quarterly EPS (a 3-month fact ending
    /// at the fiscal Q4, as some 10-Ks tag it) is preferred over `FY − 9M`, which is only an
    /// approximation for a per-share value (the share counts of the two spans differ). With
    /// no such fact the derived `FY − 9M` cell stays, labelled with its formula.
    #[test]
    fn reported_q4_eps_is_preferred_over_fy_minus_nine_months() {
        let eps = |start: Date, end: Date, value, form, vintage, known_at| Row {
            unit: "USD/shares",
            form,
            ..us(
                "EarningsPerShareDiluted",
                Some(start),
                end,
                value,
                vintage,
                known_at,
            )
        };
        let fs = date(2023, 10, 1);
        let ten_k = "2024-11-01T21:00:00Z";
        let mut rows = vec![
            us(
                "RevenueFromContractWithCustomerExcludingAssessedTax",
                Some(fs),
                date(2024, 9, 28),
                391.0,
                "fy",
                ten_k,
            ),
            eps(
                fs,
                date(2023, 12, 30),
                2.18,
                "10-Q",
                "q1",
                "2024-02-02T21:00:00Z",
            ),
            eps(
                fs,
                date(2024, 3, 30),
                3.71,
                "10-Q",
                "q2",
                "2024-05-03T21:00:00Z",
            ),
            eps(
                fs,
                date(2024, 6, 29),
                5.11,
                "10-Q",
                "q3",
                "2024-08-02T21:00:00Z",
            ),
            eps(fs, date(2024, 9, 28), 6.08, "10-K", "fy", ten_k),
            // The 10-K's own fourth-quarter EPS: not equal to FY − 9M (6.08 − 5.11 = 0.97).
            eps(
                date(2024, 6, 30),
                date(2024, 9, 28),
                0.98,
                "10-K",
                "fy",
                ten_k,
            ),
        ];
        let build = |rows: &[Row]| {
            build_statement(
                &apple(),
                &rows_batch(&apple(), rows),
                Statement::Income,
                Freq::Quarterly,
                8,
                None,
                AS_OF.parse().unwrap(),
            )
            .unwrap()
        };
        let q4 = |batch: &RecordBatch| {
            let label = batch
                .column_by_name("period_label")
                .unwrap()
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
                .clone();
            let id = batch
                .column_by_name("line_id")
                .unwrap()
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
                .clone();
            let i = (0..batch.num_rows())
                .find(|&i| id.value(i) == "eps_diluted" && label.value(i) == "Q4 FY2024")
                .unwrap();
            let text = |name: &str| {
                let col = batch
                    .column_by_name(name)
                    .unwrap()
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .unwrap()
                    .clone();
                (!col.is_null(i)).then(|| col.value(i).to_owned())
            };
            let derived = batch
                .column_by_name("derived")
                .unwrap()
                .as_any()
                .downcast_ref::<BooleanArray>()
                .unwrap()
                .value(i);
            (text("form"), text("vintage_id"), text("formula"), derived)
        };
        let reported = build(&rows);
        assert_eq!(
            values(&reported, "eps_diluted")[3],
            ("Q4 FY2024".to_owned(), Some(0.98))
        );
        assert_eq!(
            q4(&reported),
            (Some("10-K".to_owned()), Some("fy".to_owned()), None, false)
        );
        // Q2 and Q3 have no reported 3-month value here: they stay differenced.
        let quarters: Vec<Option<f64>> = values(&reported, "eps_diluted")
            .into_iter()
            .map(|(_, v)| v.map(|x| (x * 100.0).round() / 100.0))
            .collect();
        assert_eq!(quarters, [Some(2.18), Some(1.53), Some(1.4), Some(0.98)]);

        let _ = rows.pop();
        let derived = build(&rows);
        let value = values(&derived, "eps_diluted")[3].1.unwrap();
        assert!((value - 0.97).abs() < 1e-9);
        assert_eq!(
            q4(&derived),
            (
                None,
                Some("derived(fy|q3)".to_owned()),
                Some("FY2024 − 9M FY2024".to_owned()),
                true
            )
        );
    }
}
