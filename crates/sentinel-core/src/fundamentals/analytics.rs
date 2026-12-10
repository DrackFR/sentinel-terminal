//! Derived fundamentals analytics over the stored facts (equities batch H):
//!
//! - [`list_filings`]: the `cf.filings` table (`CF`): one row per stored publication.
//! - [`build_metrics`] with [`MetricSet::CashFlow`]: the `cf.view` table (`CF`): cash from
//!   operations / investing / financing, capex, free cash flow and their ratios, per period.
//! - [`build_metrics`] with [`MetricSet::Ratios`]: the `ra.ratios` table (`RA`): growth,
//!   margins, returns, leverage, liquidity and valuation multiples over time.
//! - [`build_kpis`]: the `kpi.summary` table (`KPI`): the latest of each, plus the current
//!   valuation.
//!
//! The two period tables use the `fa.statements` schema (a metric is a line), so a reader
//! of `FA` reads them too. Units: [`UNIT_PCT`] (percent, `12.5` = 12.5 %), [`UNIT_MULTIPLE`]
//! (`x`), [`UNIT_PRICE`], or the reporting currency / per-share unit of the inputs.
//!
//! **Point in time (Rule D3).** Every function refuses an input row known after `as_of`
//! (core re-checks the reader). Per-period ratios use the values as restated at `as_of`,
//! like `FA`. A period's valuation multiples are taken **at the instant that period was
//! first known** (the publication that first reported it), from only the facts known then
//! and the last close strictly before that day: no later price, restatement or filing
//! enters them. `KPI`'s current multiples use the last close known at `as_of` and the
//! latest figures; a split-like jump in the closes after those figures were published
//! withholds them (raw closes and pre-split per-share figures would not compare).
//! Quarterly ratios use trailing-twelve-month flows (four contiguous quarters, never a
//! guess) over the average of the stock at the period end and a year earlier.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use arrow_array::builder::{BooleanBuilder, Float64Builder, StringBuilder, UInt32Builder};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_schema::{DataType, Field, Schema};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;

use super::arrow::batch;
use super::lines::{
    layout_supported, line_def, match_rank, Line, Market, DEI_SHARES_OUTSTANDING, DEI_TAXONOMY,
    LINES,
};
use super::period::{combine, Cell, FiscalCalendar, Freq, PeriodKey};
use super::snapshot::shares_outstanding;
use super::statement::{latest_per_key, line_series, table_batch, visible_facts};
use super::{Fact, FundamentalsError, IssuerId};
use crate::returns::split_like_moves;

/// Percent (`12.5` = 12.5 %).
pub const UNIT_PCT: &str = "%";
/// A multiple (`x`).
pub const UNIT_MULTIPLE: &str = "x";
/// A listing price (the listing's currency).
pub const UNIT_PRICE: &str = "price";

/// Which period table [`build_metrics`] builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricSet {
    /// `cf.view`: the cash-flow view (per-period flows).
    CashFlow,
    /// `ra.ratios`: ratio analysis (quarterly columns use TTM flows).
    Ratios,
}

/// One daily close known at `as_of` (raw, as traded), by session date.
pub type Close = (Date, f64);

const FLOW_LINES: [Line; 15] = [
    Line::Revenue,
    Line::GrossProfit,
    Line::OperatingIncome,
    Line::PretaxIncome,
    Line::IncomeTax,
    Line::NetIncome,
    Line::EpsBasic,
    Line::EpsDiluted,
    Line::DilutedShares,
    Line::OperatingCashFlow,
    Line::InvestingCashFlow,
    Line::FinancingCashFlow,
    Line::Capex,
    Line::FreeCashFlow,
    Line::DividendsPaid,
];
const STOCK_LINES: [Line; 8] = [
    Line::Cash,
    Line::CurrentAssets,
    Line::TotalAssets,
    Line::CurrentLiabilities,
    Line::TotalLiabilities,
    Line::DebtCurrent,
    Line::DebtNoncurrent,
    Line::TotalEquity,
];

type Series = BTreeMap<PeriodKey, Cell>;

/// The EPS line of a market (diluted in the US, basic by share class on B3).
fn eps_line(market: Market) -> Line {
    match market {
        Market::Us => Line::EpsDiluted,
        Market::Br => Line::EpsBasic,
    }
}

fn prev_year(key: PeriodKey) -> PeriodKey {
    PeriodKey {
        fiscal_year: key.fiscal_year - 1,
        quarter: key.quarter,
    }
}

fn prev_quarter(key: PeriodKey) -> Option<PeriodKey> {
    match key.quarter? {
        1 => Some(PeriodKey::quarter(key.fiscal_year - 1, 4)),
        q => Some(PeriodKey::quarter(key.fiscal_year, q - 1)),
    }
}

/// TTM at every quarter that closes four contiguous discrete quarters.
fn rolling_ttm(quarters: &Series, market: Market) -> Series {
    quarters
        .keys()
        .filter_map(|&key| {
            let mut keys = vec![key];
            for _ in 0..3 {
                keys.push(prev_quarter(*keys.last()?)?);
            }
            keys.reverse();
            let cells: Vec<&Cell> = keys
                .iter()
                .map(|k| quarters.get(k))
                .collect::<Option<_>>()?;
            let labels: Vec<String> = keys.iter().map(|k| k.label(market)).collect();
            let value = cells.iter().map(|c| c.value).sum();
            let last = cells.last()?;
            Some((
                key,
                combine(
                    &cells,
                    value,
                    last.period_end,
                    format!("TTM = {}", labels.join(" + ")),
                )?,
            ))
        })
        .collect()
}

/// A derived cell with its own unit (`None` for a non-finite value).
fn derived(inputs: &[&Cell], value: f64, end: Date, unit: &str, formula: String) -> Option<Cell> {
    if !value.is_finite() {
        return None;
    }
    let mut cell = combine(inputs, value, end, formula)?;
    cell.unit = unit.to_owned();
    Some(cell)
}

/// The per-period inputs of one view: flows (`FY`, discrete quarter or TTM) and stocks.
struct Inputs {
    market: Market,
    flows: HashMap<Line, Series>,
    stocks: HashMap<Line, Series>,
    /// The flows are trailing twelve months.
    ttm: bool,
}

const EMPTY: &Series = &BTreeMap::new();

impl Inputs {
    fn new(
        market: Market,
        facts: &[&Fact],
        calendar: FiscalCalendar,
        freq: Freq,
        ttm: bool,
        share_class: Option<&str>,
    ) -> Self {
        let series = |line: Line, f: Freq| {
            line_series(line_def(line), market, facts, calendar, f, share_class)
        };
        let flows = FLOW_LINES
            .iter()
            .map(|&line| {
                let s = series(line, freq);
                // Share counts are never summed into a TTM.
                let s = if ttm && freq == Freq::Quarterly && line != Line::DilutedShares {
                    rolling_ttm(&s, market)
                } else {
                    s
                };
                (line, s)
            })
            .collect();
        let stocks = STOCK_LINES
            .iter()
            .map(|&line| (line, series(line, freq)))
            .collect();
        Self {
            market,
            flows,
            stocks,
            ttm: ttm && freq == Freq::Quarterly,
        }
    }

    fn flow(&self, line: Line) -> &Series {
        self.flows.get(&line).unwrap_or(EMPTY)
    }

    fn stock(&self, line: Line) -> &Series {
        self.stocks.get(&line).unwrap_or(EMPTY)
    }

    fn name(&self, line: Line) -> String {
        let label = line_def(line).label(self.market);
        if self.ttm && self.flows.contains_key(&line) && line != Line::DilutedShares {
            format!("{label} TTM")
        } else {
            label.to_owned()
        }
    }

    /// Every column key of the inputs.
    fn keys(&self) -> BTreeSet<PeriodKey> {
        self.flows
            .values()
            .chain(self.stocks.values())
            .flat_map(|s| s.keys().copied())
            .collect()
    }

    /// `num ÷ den × scale` at `key` (`den` must be non-zero, or positive when `positive`).
    fn ratio(
        &self,
        key: PeriodKey,
        num: (&Series, String),
        den: (&Series, String),
        scale: f64,
        unit: &str,
        positive: bool,
    ) -> Option<Cell> {
        let (a, b) = (num.0.get(&key)?, den.0.get(&key)?);
        if b.value == 0.0 || (positive && b.value <= 0.0) {
            return None;
        }
        derived(
            &[a, b],
            a.value / b.value * scale,
            a.period_end.max(b.period_end),
            unit,
            format!("{} ÷ {} ({})", num.1, den.1, key.label(self.market)),
        )
    }

    /// The average of a stock at `key` and a year earlier (the end value alone when the
    /// year-ago value is missing): `(value, inputs, description)`.
    fn average(&self, line: Line, key: PeriodKey) -> Option<(f64, Vec<&Cell>, String)> {
        let s = self.stock(line);
        let end = s.get(&key)?;
        let name = line_def(line).label(self.market);
        match s.get(&prev_year(key)) {
            Some(ago) => Some((
                (end.value + ago.value) / 2.0,
                vec![end, ago],
                format!("average {name}"),
            )),
            None => Some((end.value, vec![end], format!("ending {name}"))),
        }
    }

    /// Year-over-year growth of a flow, %.
    fn growth(&self, line: Line, key: PeriodKey) -> Option<Cell> {
        let s = self.flow(line);
        let (now, ago) = (s.get(&key)?, s.get(&prev_year(key))?);
        if ago.value <= 0.0 || now.value < 0.0 {
            return None;
        }
        derived(
            &[now, ago],
            (now.value / ago.value - 1.0) * 100.0,
            now.period_end,
            UNIT_PCT,
            format!(
                "{} {} ÷ {} − 1",
                self.name(line),
                key.label(self.market),
                prev_year(key).label(self.market)
            ),
        )
    }

    /// A return on an averaged stock, %: `flow ÷ average(stock)`.
    fn return_on(&self, flow: &Cell, flow_name: &str, line: Line, key: PeriodKey) -> Option<Cell> {
        let (avg, mut inputs, desc) = self.average(line, key)?;
        if avg <= 0.0 {
            return None;
        }
        inputs.insert(0, flow);
        derived(
            &inputs,
            flow.value / avg * 100.0,
            flow.period_end,
            UNIT_PCT,
            format!("{flow_name} ÷ {desc} ({})", key.label(self.market)),
        )
    }

    /// Total debt (current + non-current) at `key`.
    fn debt(&self, key: PeriodKey) -> Option<(f64, Vec<&Cell>)> {
        let a = self.stock(Line::DebtCurrent).get(&key)?;
        let b = self.stock(Line::DebtNoncurrent).get(&key)?;
        Some((a.value + b.value, vec![a, b]))
    }

    /// After-tax operating income (`operating income × (1 − tax / pre-tax income)`).
    fn nopat(&self, key: PeriodKey) -> Option<(f64, Vec<&Cell>)> {
        let op = self.flow(Line::OperatingIncome).get(&key)?;
        let tax = self.flow(Line::IncomeTax).get(&key)?;
        let pre = self.flow(Line::PretaxIncome).get(&key)?;
        if pre.value <= 0.0 {
            return None;
        }
        let rate = (tax.value / pre.value).clamp(0.0, 1.0);
        Some((op.value * (1.0 - rate), vec![op, tax, pre]))
    }
}

/// The ids and labels of a set, in display order.
fn metric_order(set: MetricSet) -> &'static [(&'static str, &'static str)] {
    match set {
        MetricSet::CashFlow => &[
            ("cfo", "Cash from operations"),
            ("capex", "Capex"),
            ("fcf", "Free cash flow"),
            ("cfi", "Cash from investing"),
            ("cff", "Cash from financing"),
            ("dividends_paid", "Dividends paid"),
            ("cfo_margin", "Operating cash flow margin"),
            ("fcf_margin", "Free cash flow margin"),
            ("capex_to_revenue", "Capex / revenue"),
            ("cash_conversion", "Cash conversion (CFO / net income)"),
            ("fcf_per_share", "Free cash flow per share"),
        ],
        MetricSet::Ratios => &[
            ("revenue_growth", "Revenue growth"),
            ("eps_growth", "EPS growth"),
            ("gross_margin", "Gross margin"),
            ("operating_margin", "Operating margin"),
            ("net_margin", "Net margin"),
            ("fcf_margin", "Free cash flow margin"),
            ("roe", "Return on equity"),
            ("roa", "Return on assets"),
            ("roic", "Return on invested capital"),
            ("debt_to_equity", "Debt / equity"),
            ("liabilities_to_assets", "Liabilities / assets"),
            ("net_debt", "Net debt"),
            ("current_ratio", "Current ratio"),
            ("cash_ratio", "Cash ratio"),
            ("cash_conversion", "Cash conversion (CFO / net income)"),
            ("price_at_filing", "Price at filing"),
            ("pe", "P/E"),
            ("ps", "P/S"),
            ("pb", "P/B"),
            ("p_fcf", "P/FCF"),
            ("ev_ebit", "EV/EBIT"),
        ],
    }
}

/// Computes one non-valuation metric at `key`.
#[allow(clippy::too_many_lines)]
fn metric(inp: &Inputs, id: &str, key: PeriodKey) -> Option<Cell> {
    let f = |line: Line| (inp.flow(line), inp.name(line));
    let s = |line: Line| (inp.stock(line), inp.name(line));
    let direct = |line: Line| inp.flow(line).get(&key).cloned();
    match id {
        "cfo" => direct(Line::OperatingCashFlow),
        "capex" => direct(Line::Capex),
        "fcf" => direct(Line::FreeCashFlow),
        "cfi" => direct(Line::InvestingCashFlow),
        "cff" => direct(Line::FinancingCashFlow),
        "dividends_paid" => direct(Line::DividendsPaid),
        "cfo_margin" => inp.ratio(
            key,
            f(Line::OperatingCashFlow),
            f(Line::Revenue),
            100.0,
            UNIT_PCT,
            true,
        ),
        "fcf_margin" => inp.ratio(
            key,
            f(Line::FreeCashFlow),
            f(Line::Revenue),
            100.0,
            UNIT_PCT,
            true,
        ),
        "capex_to_revenue" => {
            inp.ratio(key, f(Line::Capex), f(Line::Revenue), 100.0, UNIT_PCT, true)
        }
        "cash_conversion" => inp.ratio(
            key,
            f(Line::OperatingCashFlow),
            f(Line::NetIncome),
            1.0,
            UNIT_MULTIPLE,
            true,
        ),
        "fcf_per_share" => {
            let fcf = inp.flow(Line::FreeCashFlow).get(&key)?;
            let shares = inp.flow(Line::DilutedShares).get(&key)?;
            if shares.value <= 0.0 || inp.ttm {
                return None;
            }
            derived(
                &[fcf, shares],
                fcf.value / shares.value,
                fcf.period_end,
                &format!("{}/shares", fcf.unit),
                format!(
                    "Free cash flow ÷ Diluted shares ({})",
                    key.label(inp.market)
                ),
            )
        }
        "revenue_growth" => inp.growth(Line::Revenue, key),
        "eps_growth" => inp.growth(eps_line(inp.market), key),
        "gross_margin" => inp.ratio(
            key,
            f(Line::GrossProfit),
            f(Line::Revenue),
            100.0,
            UNIT_PCT,
            true,
        ),
        "operating_margin" => inp.ratio(
            key,
            f(Line::OperatingIncome),
            f(Line::Revenue),
            100.0,
            UNIT_PCT,
            true,
        ),
        "net_margin" => inp.ratio(
            key,
            f(Line::NetIncome),
            f(Line::Revenue),
            100.0,
            UNIT_PCT,
            true,
        ),
        "roe" => {
            let ni = inp.flow(Line::NetIncome).get(&key)?;
            inp.return_on(ni, &inp.name(Line::NetIncome), Line::TotalEquity, key)
        }
        "roa" => {
            let ni = inp.flow(Line::NetIncome).get(&key)?;
            inp.return_on(ni, &inp.name(Line::NetIncome), Line::TotalAssets, key)
        }
        "roic" => {
            let (nopat, mut inputs) = inp.nopat(key)?;
            let (debt, debt_cells) = inp.debt(key)?;
            let equity = inp.stock(Line::TotalEquity).get(&key)?;
            let capital = debt + equity.value;
            if capital <= 0.0 {
                return None;
            }
            inputs.extend(debt_cells);
            inputs.push(equity);
            let end = inputs.iter().map(|c| c.period_end).max()?;
            derived(
                &inputs,
                nopat / capital * 100.0,
                end,
                UNIT_PCT,
                format!(
                    "{} × (1 − tax rate) ÷ (Debt + Total equity) ({})",
                    inp.name(Line::OperatingIncome),
                    key.label(inp.market)
                ),
            )
        }
        "debt_to_equity" => {
            let (debt, mut inputs) = inp.debt(key)?;
            let equity = inp.stock(Line::TotalEquity).get(&key)?;
            if equity.value <= 0.0 {
                return None;
            }
            inputs.push(equity);
            derived(
                &inputs,
                debt / equity.value,
                equity.period_end,
                UNIT_MULTIPLE,
                format!(
                    "(Debt, current + non-current) ÷ Total equity ({})",
                    key.label(inp.market)
                ),
            )
        }
        "liabilities_to_assets" => inp.ratio(
            key,
            s(Line::TotalLiabilities),
            s(Line::TotalAssets),
            100.0,
            UNIT_PCT,
            true,
        ),
        "net_debt" => {
            let (debt, mut inputs) = inp.debt(key)?;
            let cash = inp.stock(Line::Cash).get(&key)?;
            inputs.push(cash);
            let unit = cash.unit.clone();
            derived(
                &inputs,
                debt - cash.value,
                cash.period_end,
                &unit,
                format!(
                    "Debt, current + non-current − Cash ({})",
                    key.label(inp.market)
                ),
            )
        }
        "current_ratio" => inp.ratio(
            key,
            s(Line::CurrentAssets),
            s(Line::CurrentLiabilities),
            1.0,
            UNIT_MULTIPLE,
            true,
        ),
        "cash_ratio" => inp.ratio(
            key,
            s(Line::Cash),
            s(Line::CurrentLiabilities),
            1.0,
            UNIT_MULTIPLE,
            true,
        ),
        _ => None,
    }
}

// ------------------------------------------------------------------ valuation

/// The figures a valuation needs, as known at one instant.
struct ValuationInputs {
    /// When the source published the figures (see [`published`]).
    at: Timestamp,
    key: PeriodKey,
    market: Market,
    eps: Option<Cell>,
    revenue: Option<Cell>,
    fcf: Option<Cell>,
    ebit: Option<Cell>,
    equity: Option<Cell>,
    debt: Option<(f64, Vec<Cell>)>,
    cash: Option<Cell>,
    shares_out: Option<Cell>,
    /// Labels of the flows (`EPS diluted TTM`, …).
    names: HashMap<Line, String>,
}

impl ValuationInputs {
    fn from_inputs(inp: &Inputs, key: PeriodKey, at: Timestamp, shares_out: Option<Cell>) -> Self {
        let get = |line: Line| inp.flow(line).get(&key).cloned();
        let stock = |line: Line| inp.stock(line).get(&key).cloned();
        let debt = inp
            .debt(key)
            .map(|(v, cells)| (v, cells.into_iter().cloned().collect()));
        let eps = eps_line(inp.market);
        let names = [
            eps,
            Line::Revenue,
            Line::FreeCashFlow,
            Line::OperatingIncome,
        ]
        .into_iter()
        .map(|l| (l, inp.name(l)))
        .collect();
        Self {
            at,
            key,
            market: inp.market,
            eps: get(eps),
            revenue: get(Line::Revenue),
            fcf: get(Line::FreeCashFlow),
            ebit: get(Line::OperatingIncome),
            equity: stock(Line::TotalEquity),
            debt,
            cash: stock(Line::Cash),
            shares_out,
            names,
        }
    }

    fn name(&self, line: Line) -> &str {
        self.names.get(&line).map_or("", String::as_str)
    }

    /// The valuation cells (`price_at_filing`, `pe`, `ps`, `pb`, `p_fcf`, `ev_ebit`) at
    /// `price` (`(session date, close)`); `when` describes the price for the formulas.
    fn cells(&self, price: Close, when: &str) -> Vec<(&'static str, Cell)> {
        let mut out = Vec::new();
        let (day, close) = price;
        let label = self.key.label(self.market);
        let price_text = format!("close {day} ({close:.2}, {when})");
        let anchor = [
            self.eps.as_ref(),
            self.revenue.as_ref(),
            self.equity.as_ref(),
        ]
        .into_iter()
        .flatten()
        .max_by_key(|c| c.known_at);
        let Some(anchor) = anchor else {
            return out;
        };
        if let Some(c) = derived(
            &[anchor],
            close,
            anchor.period_end,
            UNIT_PRICE,
            format!("Price: {price_text}"),
        ) {
            out.push(("price_at_filing", c));
        }
        if let Some(eps) = self.eps.as_ref().filter(|e| e.value > 0.0) {
            if let Some(c) = derived(
                &[eps],
                close / eps.value,
                eps.period_end,
                UNIT_MULTIPLE,
                format!(
                    "Price ÷ {} {label} ({}) — {price_text}",
                    self.name(eps_line(self.market)),
                    fmt_num(eps.value)
                ),
            ) {
                out.push(("pe", c));
            }
        }
        // Market value needs the cover-page share count (US filers).
        let Some(shares) = self.shares_out.as_ref().filter(|s| s.value > 0.0) else {
            return out;
        };
        let mcap = close * shares.value;
        let mcap_text = format!(
            "market value = {price_text} × {} shares",
            fmt_num(shares.value)
        );
        let mut multiple = |id: &'static str, den: Option<&Cell>, name: &str| {
            if let Some(den) = den.filter(|d| d.value > 0.0) {
                if let Some(c) = derived(
                    &[den, shares],
                    mcap / den.value,
                    den.period_end,
                    UNIT_MULTIPLE,
                    format!("Market value ÷ {name} {label}; {mcap_text}"),
                ) {
                    out.push((id, c));
                }
            }
        };
        multiple("ps", self.revenue.as_ref(), self.name(Line::Revenue));
        multiple("pb", self.equity.as_ref(), "Total equity");
        multiple("p_fcf", self.fcf.as_ref(), self.name(Line::FreeCashFlow));
        if let (Some(ebit), Some((debt, debt_cells)), Some(cash)) = (
            self.ebit.as_ref().filter(|e| e.value > 0.0),
            self.debt.as_ref(),
            self.cash.as_ref(),
        ) {
            let mut inputs: Vec<&Cell> = vec![ebit, shares, cash];
            inputs.extend(debt_cells.iter());
            if let Some(c) = derived(
                &inputs,
                (mcap + debt - cash.value) / ebit.value,
                ebit.period_end,
                UNIT_MULTIPLE,
                format!(
                    "(Market value + Debt − Cash) ÷ {} {label}; {mcap_text}",
                    self.name(Line::OperatingIncome)
                ),
            ) {
                out.push(("ev_ebit", c));
            }
        }
        out
    }
}

fn fmt_num(v: f64) -> String {
    if v.abs() >= 1e6 {
        format!("{:.0}", v)
    } else {
        format!("{v:.2}")
    }
}

/// The last close strictly before `day`.
fn close_before(closes: &[Close], day: Date) -> Option<Close> {
    closes
        .iter()
        .filter(|(d, c)| *d < day && c.is_finite() && *c > 0.0)
        .max_by_key(|(d, _)| *d)
        .copied()
}

fn utc_day(t: Timestamp) -> Date {
    t.to_zoned_datetime(TimeZone::UTC).date()
}

/// The facts any input line or the cover-page share count can use (a speed filter).
fn relevant<'a>(market: Market, all: &'a [Fact], share_class: Option<&str>) -> Vec<&'a Fact> {
    // Every mapped line counts: derived lines (FCF, B3 total liabilities) read operands.
    let mut out: Vec<&Fact> = all
        .iter()
        .filter(|fact| {
            (fact.taxonomy == DEI_TAXONOMY && fact.concept == DEI_SHARES_OUTSTANDING)
                || LINES
                    .iter()
                    .any(|d| match_rank(d, market, fact, share_class).is_some())
        })
        .collect();
    out.sort_by_key(|f| published(f));
    out
}

/// When the source published a fact: its own instant (CVM receipt, SEC acceptance) when
/// stored and earlier, else `known_at`. Used only to date the close a multiple is priced
/// at; which facts are visible is always decided by `known_at` (D3). A history first
/// captured today is still priced when the market first saw it.
fn published(f: &Fact) -> Timestamp {
    f.source_known_at.map_or(f.known_at, |s| s.min(f.known_at))
}

/// Each column's valuation inputs as first known: for every publication instant (oldest
/// first) the inputs are rebuilt from the facts known then; a column takes the instant its
/// anchor flow (revenue, else EPS) first appeared.
fn first_known_valuations(
    market: Market,
    relevant: &[&Fact],
    calendar: FiscalCalendar,
    freq: Freq,
    share_class: Option<&str>,
) -> BTreeMap<PeriodKey, ValuationInputs> {
    let mut out: BTreeMap<PeriodKey, ValuationInputs> = BTreeMap::new();
    let mut i = 0;
    while i < relevant.len() {
        let at = published(relevant[i]);
        while i < relevant.len() && published(relevant[i]) == at {
            i += 1;
        }
        let known = &relevant[..i];
        let latest = latest_per_key(known.iter().copied());
        let inp = Inputs::new(market, &latest, calendar, freq, true, share_class);
        let anchors: BTreeSet<PeriodKey> = inp
            .flow(Line::Revenue)
            .keys()
            .chain(inp.flow(eps_line(market)).keys())
            .copied()
            .collect();
        let fresh: Vec<PeriodKey> = anchors
            .into_iter()
            .filter(|k| !out.contains_key(k))
            .collect();
        if fresh.is_empty() {
            continue;
        }
        let shares = match market {
            Market::Us => shares_outstanding(known.iter().copied()),
            Market::Br => None,
        };
        for key in fresh {
            out.insert(
                key,
                ValuationInputs::from_inputs(&inp, key, at, shares.clone()),
            );
        }
    }
    out
}

/// Builds `cf.view` ([`MetricSet::CashFlow`]) or `ra.ratios` ([`MetricSet::Ratios`]) in the
/// `fa.statements` schema. `facts` must be read with `latest_per_key = false` (valuations
/// need every version); `closes` are the listing's raw daily closes known at `as_of`
/// (only `Ratios` reads them). `periods` caps the columns (newest kept, oldest first).
/// Metrics without a value in any column are left out.
///
/// # Errors
///
/// As [`super::build_statement`]: [`FundamentalsError::FutureRowInInput`] (D3),
/// [`FundamentalsError::UnsupportedLayout`], [`FundamentalsError::InvalidInput`].
#[allow(clippy::too_many_arguments)]
pub fn build_metrics(
    issuer: &IssuerId,
    facts: &RecordBatch,
    set: MetricSet,
    freq: Freq,
    periods: usize,
    share_class: Option<&str>,
    closes: &[Close],
    as_of: Timestamp,
) -> Result<RecordBatch, FundamentalsError> {
    let market = Market::of(issuer);
    let all = visible_facts(issuer, facts, as_of)?;
    if !layout_supported(market, &all) {
        return Err(FundamentalsError::UnsupportedLayout);
    }
    let calendar = FiscalCalendar::infer(&all);
    let latest = latest_per_key(&all);
    let ttm = set == MetricSet::Ratios;
    let inp = Inputs::new(market, &latest, calendar, freq, ttm, share_class);
    let keys = inp.keys();
    let mut table: Vec<(&'static str, &'static str, Series)> = metric_order(set)
        .iter()
        .map(|(id, label)| {
            let series: Series = keys
                .iter()
                .filter_map(|&k| metric(&inp, id, k).map(|c| (k, c)))
                .collect();
            (*id, *label, series)
        })
        .collect();
    if set == MetricSet::Ratios {
        let rel = relevant(market, &all, share_class);
        let valuations = first_known_valuations(market, &rel, calendar, freq, share_class);
        for (key, v) in &valuations {
            let day = utc_day(v.at);
            let Some(price) = close_before(closes, day) else {
                continue;
            };
            let when = format!(
                "last session before the {} publication of {day}",
                key.label(market)
            );
            for (id, cell) in v.cells(price, &when) {
                if let Some(row) = table.iter_mut().find(|r| r.0 == id) {
                    row.2.insert(*key, cell);
                }
            }
        }
    }
    let named: Vec<(&str, &str, &Series)> = table
        .iter()
        .filter(|(_, _, s)| !s.is_empty())
        .map(|(id, label, s)| (*id, *label, s))
        .collect();
    table_batch(market, &named, periods)
}

// ------------------------------------------------------------------ KPI

/// Schema of `kpi.summary`: one row per metric (`value` null when unavailable, with the
/// reason in `note`).
#[must_use]
pub fn kpi_schema() -> Schema {
    let s = |n: &str, nullable: bool| Field::new(n, DataType::Utf8, nullable);
    Schema::new(vec![
        s("group", false),
        s("metric_id", false),
        s("label", false),
        Field::new("value", DataType::Float64, true),
        s("unit", true),
        s("basis", true),
        s("known_at_utc", true),
        s("formula", true),
        s("note", true),
    ])
}

struct KpiRow {
    group: &'static str,
    id: &'static str,
    label: &'static str,
    cell: Option<Cell>,
    basis: Option<String>,
    note: Option<String>,
}

/// Builds `kpi.summary`: size, growth, profitability, returns and balance-sheet metrics at
/// the latest trailing-twelve-month quarter (as restated at `as_of`), the 3-year revenue
/// CAGR from fiscal years, and the current valuation at the last close in `closes`.
///
/// # Errors
///
/// As [`build_metrics`].
#[allow(clippy::too_many_lines)]
pub fn build_kpis(
    issuer: &IssuerId,
    facts: &RecordBatch,
    share_class: Option<&str>,
    closes: &[Close],
    as_of: Timestamp,
) -> Result<RecordBatch, FundamentalsError> {
    let market = Market::of(issuer);
    let all = visible_facts(issuer, facts, as_of)?;
    if !layout_supported(market, &all) {
        return Err(FundamentalsError::UnsupportedLayout);
    }
    let calendar = FiscalCalendar::infer(&all);
    let latest = latest_per_key(&all);
    let quarterly = Inputs::new(
        market,
        &latest,
        calendar,
        Freq::Quarterly,
        true,
        share_class,
    );
    let annual = Inputs::new(market, &latest, calendar, Freq::Annual, false, share_class);
    // The latest TTM quarter; an issuer without quarterly flows uses its fiscal years.
    let ttm_key = quarterly.flow(Line::Revenue).keys().next_back().copied();
    let fy_key = annual.flow(Line::Revenue).keys().next_back().copied();
    let ttm_is_current = match (ttm_key, fy_key) {
        (Some(t), Some(y)) => t.fiscal_year >= y.fiscal_year,
        (Some(_), None) => true,
        _ => false,
    };
    let (q, key, basis) = if ttm_is_current {
        (
            &quarterly,
            ttm_key,
            ttm_key.map(|k| format!("TTM {}", k.label(market))),
        )
    } else {
        let key = fy_key.or_else(|| annual.keys().into_iter().next_back());
        (&annual, key, key.map(|k| k.label(market)))
    };
    let at = |id: &str| key.and_then(|k| metric(q, id, k));
    let flow = |line: Line| key.and_then(|k| q.flow(line).get(&k).cloned());
    let mut rows: Vec<KpiRow> = Vec::new();
    let mut push =
        |group, id, label, cell: Option<Cell>, basis: Option<String>, note: Option<String>| {
            rows.push(KpiRow {
                group,
                id,
                label,
                cell,
                basis,
                note,
            });
        };

    // Price and the current valuation.
    let last = closes
        .iter()
        .filter(|(_, c)| c.is_finite() && *c > 0.0)
        .max_by_key(|(d, _)| *d)
        .copied();
    let shares = match market {
        Market::Us => shares_outstanding(&all),
        Market::Br => None,
    };
    let val = key.map(|k| ValuationInputs::from_inputs(q, k, as_of, shares.clone()));
    let published = val.as_ref().and_then(|v| {
        [
            v.eps.as_ref(),
            v.revenue.as_ref(),
            v.equity.as_ref(),
            v.shares_out.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|c| c.known_at)
        .max()
    });
    let split_after = published.and_then(|p| {
        let day = utc_day(p);
        let recent: Vec<Close> = closes.iter().copied().filter(|(d, _)| *d >= day).collect();
        split_like_moves(&recent).into_iter().next()
    });
    let mut valuation: HashMap<&'static str, Cell> = HashMap::new();
    let mut val_note: Option<String> = None;
    match (last, &val, split_after) {
        (None, _, _) => val_note = Some("no stored daily close".to_owned()),
        (Some(_), _, Some(split)) => {
            val_note = Some(format!(
                "split-like move on {} (×{:.3}) after the latest filing: multiples withheld",
                split.date, split.ratio
            ));
        }
        (Some(price), Some(v), None) => {
            valuation = v.cells(price, "latest close").into_iter().collect();
        }
        (Some(_), None, None) => val_note = Some("no filed figures".to_owned()),
    }
    let price_basis = last.map(|(d, _)| format!("Close {d}"));
    let price_cell = last.and_then(|(d, c)| {
        let anchor = val
            .as_ref()
            .and_then(|v| v.revenue.clone().or_else(|| v.eps.clone()))?;
        derived(
            &[&anchor],
            c,
            anchor.period_end,
            UNIT_PRICE,
            format!("Latest stored close, {d}"),
        )
    });
    push(
        "valuation",
        "price",
        "Price",
        price_cell,
        price_basis.clone(),
        last.is_none().then(|| "no stored daily close".to_owned()),
    );
    let mcap = match (last, shares.as_ref()) {
        (Some((d, c)), Some(s)) if split_after.is_none() && s.value > 0.0 => derived(
            &[s],
            c * s.value,
            s.period_end,
            &val.as_ref()
                .and_then(|v| v.revenue.as_ref().map(|r| r.unit.clone()))
                .unwrap_or_default(),
            format!(
                "Close {d} ({c:.2}) × {} cover-page shares",
                fmt_num(s.value)
            ),
        ),
        _ => None,
    };
    let mcap_note = if market == Market::Br {
        Some("no share count in CVM filings".to_owned())
    } else {
        val_note.clone()
    };
    push(
        "valuation",
        "market_cap",
        "Market value",
        mcap.clone(),
        price_basis.clone(),
        mcap.is_none().then(|| mcap_note.clone()).flatten(),
    );
    for (id, label) in [
        ("pe", "P/E (TTM)"),
        ("ps", "P/S (TTM)"),
        ("pb", "P/B"),
        ("p_fcf", "P/FCF (TTM)"),
        ("ev_ebit", "EV/EBIT (TTM)"),
    ] {
        let cell = valuation.remove(id);
        let note = if cell.is_some() {
            None
        } else {
            val_note.clone()
        };
        push("valuation", id, label, cell, price_basis.clone(), note);
    }
    let div_yield = match (flow(Line::DividendsPaid), mcap.as_ref()) {
        (Some(div), Some(m)) if m.value > 0.0 => derived(
            &[&div, m],
            div.value.abs() / m.value * 100.0,
            div.period_end,
            UNIT_PCT,
            format!(
                "Dividends paid TTM ÷ market value ({})",
                basis.clone().unwrap_or_default()
            ),
        ),
        _ => None,
    };
    push(
        "valuation",
        "dividend_yield",
        "Dividend yield (TTM)",
        div_yield,
        basis.clone(),
        None,
    );

    // Size.
    push(
        "size",
        "revenue_ttm",
        "Revenue (TTM)",
        flow(Line::Revenue),
        basis.clone(),
        None,
    );
    push(
        "size",
        "net_income_ttm",
        "Net income (TTM)",
        flow(Line::NetIncome),
        basis.clone(),
        None,
    );
    push(
        "size",
        "fcf_ttm",
        "Free cash flow (TTM)",
        flow(Line::FreeCashFlow),
        basis.clone(),
        None,
    );
    push(
        "size",
        "eps_ttm",
        "EPS (TTM)",
        flow(eps_line(market)),
        basis.clone(),
        None,
    );
    push(
        "size",
        "net_debt",
        "Net debt",
        at("net_debt"),
        basis.clone(),
        None,
    );

    // Growth.
    push(
        "growth",
        "revenue_growth",
        "Revenue growth (TTM YoY)",
        at("revenue_growth"),
        basis.clone(),
        None,
    );
    push(
        "growth",
        "eps_growth",
        "EPS growth (TTM YoY)",
        at("eps_growth"),
        basis.clone(),
        None,
    );
    let cagr = annual
        .flow(Line::Revenue)
        .iter()
        .next_back()
        .and_then(|(k, now)| {
            let then_key = PeriodKey::year(k.fiscal_year - 3);
            let then = annual.flow(Line::Revenue).get(&then_key)?;
            if then.value <= 0.0 || now.value <= 0.0 {
                return None;
            }
            derived(
                &[now, then],
                ((now.value / then.value).powf(1.0 / 3.0) - 1.0) * 100.0,
                now.period_end,
                UNIT_PCT,
                format!(
                    "(Revenue {} ÷ Revenue {})^(1/3) − 1",
                    k.label(market),
                    then_key.label(market)
                ),
            )
        });
    let cagr_basis = annual
        .flow(Line::Revenue)
        .keys()
        .next_back()
        .map(|k| k.label(market));
    push(
        "growth",
        "revenue_cagr_3y",
        "Revenue CAGR (3 years)",
        cagr,
        cagr_basis,
        None,
    );

    // Profitability and returns.
    for (group, id, label) in [
        ("profitability", "gross_margin", "Gross margin"),
        ("profitability", "operating_margin", "Operating margin"),
        ("profitability", "net_margin", "Net margin"),
        ("profitability", "fcf_margin", "Free cash flow margin"),
        ("returns", "roe", "Return on equity"),
        ("returns", "roa", "Return on assets"),
        ("returns", "roic", "Return on invested capital"),
        ("balance", "debt_to_equity", "Debt / equity"),
        ("balance", "current_ratio", "Current ratio"),
        (
            "balance",
            "cash_conversion",
            "Cash conversion (CFO / net income)",
        ),
    ] {
        push(group, id, label, at(id), basis.clone(), None);
    }

    let n = rows.len();
    let mut cols: Vec<StringBuilder> = (0..8).map(|_| StringBuilder::new()).collect();
    let mut value = Float64Builder::with_capacity(n);
    for r in &rows {
        cols[0].append_value(r.group);
        cols[1].append_value(r.id);
        cols[2].append_value(r.label);
        value.append_option(r.cell.as_ref().map(|c| c.value));
        cols[3].append_option(r.cell.as_ref().map(|c| c.unit.as_str()));
        cols[4].append_option(r.basis.as_deref());
        cols[5].append_option(r.cell.as_ref().map(|c| c.known_at.to_string()));
        cols[6].append_option(r.cell.as_ref().and_then(|c| c.formula.as_deref()));
        cols[7].append_option(r.note.as_deref());
    }
    let mut it = cols
        .into_iter()
        .map(|mut b| Arc::new(b.finish()) as ArrayRef);
    let mut next = || {
        it.next()
            .ok_or(FundamentalsError::InvalidInput("kpi columns"))
    };
    let columns: Vec<ArrayRef> = vec![
        next()?,
        next()?,
        next()?,
        Arc::new(value.finish()),
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
    ];
    batch(kpi_schema(), columns)
}

// ------------------------------------------------------------------ filings

/// Schema of `cf.filings`: one row per stored publication, newest first.
#[must_use]
pub fn filings_schema() -> Schema {
    let s = |n: &str, nullable: bool| Field::new(n, DataType::Utf8, nullable);
    Schema::new(vec![
        s("vintage_id", false),
        s("filing_key", false),
        s("form", false),
        s("source", false),
        s("period_end", true),
        s("period_label", true),
        s("known_at_utc", false),
        s("known_at_basis", false),
        s("source_known_at_utc", true),
        Field::new("facts", DataType::UInt32, false),
        Field::new("amendment", DataType::Boolean, false),
    ])
}

/// `true` for an annual report form (`10-K`, `10-K/A`, `20-F`, `DFP`).
fn annual_form(form: &str) -> bool {
    let f = form.to_ascii_uppercase();
    f.starts_with("10-K") || f.starts_with("20-F") || f.starts_with("DFP") || f.starts_with("40-F")
}

/// Builds `cf.filings`: every publication with a stored fact known at `as_of`, newest
/// first. `period_end` is the latest non-cover-page period the publication reports;
/// `amendment` marks an `/A` form or a later version of an earlier filing key (a CVM
/// re-submission).
///
/// # Errors
///
/// [`FundamentalsError::FutureRowInInput`] (D3), [`FundamentalsError::InvalidInput`].
pub fn list_filings(
    issuer: &IssuerId,
    facts: &RecordBatch,
    as_of: Timestamp,
) -> Result<RecordBatch, FundamentalsError> {
    let market = Market::of(issuer);
    let all = visible_facts(issuer, facts, as_of)?;
    let calendar = FiscalCalendar::infer(&all);
    struct Filing<'a> {
        first: &'a Fact,
        period_end: Option<Date>,
        facts: u32,
    }
    let mut by_vintage: BTreeMap<&str, Filing<'_>> = BTreeMap::new();
    for fact in &all {
        let entry = by_vintage
            .entry(fact.vintage_id.as_str())
            .or_insert(Filing {
                first: fact,
                period_end: None,
                facts: 0,
            });
        if fact.known_at < entry.first.known_at {
            entry.first = fact;
        }
        entry.facts = entry.facts.saturating_add(1);
        if fact.taxonomy != DEI_TAXONOMY {
            entry.period_end = Some(
                entry
                    .period_end
                    .map_or(fact.period_end, |e| e.max(fact.period_end)),
            );
        }
    }
    let mut filings: Vec<Filing<'_>> = by_vintage.into_values().collect();
    filings.sort_by(|a, b| {
        (b.first.known_at, &b.first.vintage_id).cmp(&(a.first.known_at, &a.first.vintage_id))
    });
    let earliest_of_key: HashMap<&str, Timestamp> =
        filings.iter().fold(HashMap::new(), |mut m, f| {
            let e = m
                .entry(f.first.filing_key.as_str())
                .or_insert(f.first.known_at);
            *e = (*e).min(f.first.known_at);
            m
        });
    let n = filings.len();
    let mut text: Vec<StringBuilder> = (0..9).map(|_| StringBuilder::new()).collect();
    let mut count = UInt32Builder::with_capacity(n);
    let mut amendment = BooleanBuilder::with_capacity(n);
    for f in &filings {
        let fact = f.first;
        let label = f.period_end.and_then(|end| {
            let (fy, q) = calendar.position(end)?;
            Some(if annual_form(&fact.form) {
                PeriodKey::year(fy).label(market)
            } else {
                PeriodKey::quarter(fy, q).label(market)
            })
        });
        text[0].append_value(&fact.vintage_id);
        text[1].append_value(&fact.filing_key);
        text[2].append_value(&fact.form);
        text[3].append_value(&fact.source);
        text[4].append_option(f.period_end.map(|d| d.to_string()));
        text[5].append_option(label);
        text[6].append_value(fact.known_at.to_string());
        text[7].append_value(&fact.known_at_basis);
        text[8].append_option(fact.source_known_at.map(|t| t.to_string()));
        count.append_value(f.facts);
        let later_version = earliest_of_key
            .get(fact.filing_key.as_str())
            .is_some_and(|first| *first < fact.known_at);
        amendment.append_value(fact.form.to_ascii_uppercase().ends_with("/A") || later_version);
    }
    let mut it = text
        .into_iter()
        .map(|mut b| Arc::new(b.finish()) as ArrayRef);
    let mut next = || {
        it.next()
            .ok_or(FundamentalsError::InvalidInput("filings columns"))
    };
    let mut columns: Vec<ArrayRef> = Vec::with_capacity(11);
    for _ in 0..9 {
        columns.push(next()?);
    }
    columns.push(Arc::new(count.finish()));
    columns.push(Arc::new(amendment.finish()));
    batch(filings_schema(), columns)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use arrow_array::{Array, Float64Array, StringArray};
    use jiff::civil::date;

    use super::super::statement::tests::{apple, rows_batch, us, Row};
    use super::*;

    fn text<'a>(b: &'a RecordBatch, n: &str) -> &'a StringArray {
        b.column_by_name(n)
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
    }

    fn cells(b: &RecordBatch, id: &str) -> Vec<(String, Option<f64>)> {
        let ids = text(b, "line_id");
        let labels = text(b, "period_label");
        let v = b
            .column_by_name("value")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        (0..b.num_rows())
            .filter(|&i| ids.value(i) == id)
            .map(|i| {
                (
                    labels.value(i).to_owned(),
                    (!v.is_null(i)).then(|| v.value(i)),
                )
            })
            .collect()
    }

    fn fy(y: i16) -> (Option<Date>, Date) {
        (Some(date(y - 1, 10, 1)), date(y, 9, 30))
    }

    /// Two fiscal years of a synthetic filer; FY2024 is first filed 2024-11-01, then
    /// restated by a 10-K/A on 2025-01-15.
    fn rows() -> Vec<Row> {
        let (s23, e23) = fy(2023);
        let (s24, e24) = fy(2024);
        let k23 = "2023-11-03T10:00:00Z";
        let k24 = "2024-11-01T10:00:00Z";
        let ka = "2025-01-15T22:00:00Z";
        let flow = |c, s, e, v, vin, k| us(c, s, e, v, vin, k);
        let stock = |c, e, v, vin, k| us(c, None, e, v, vin, k);
        let eps = |e, v, vin, k| Row {
            unit: "USD/shares",
            ..us("EarningsPerShareDiluted", None, e, v, vin, k)
        };
        let mut r = vec![
            flow("Revenues", s23, e23, 100.0, "a23", k23),
            flow("GrossProfit", s23, e23, 40.0, "a23", k23),
            flow("NetIncomeLoss", s23, e23, 10.0, "a23", k23),
            flow(
                "NetCashProvidedByUsedInOperatingActivities",
                s23,
                e23,
                15.0,
                "a23",
                k23,
            ),
            flow(
                "PaymentsToAcquirePropertyPlantAndEquipment",
                s23,
                e23,
                5.0,
                "a23",
                k23,
            ),
            stock("StockholdersEquity", e23, 50.0, "a23", k23),
            flow("Revenues", s24, e24, 120.0, "a24", k24),
            flow("GrossProfit", s24, e24, 54.0, "a24", k24),
            flow("NetIncomeLoss", s24, e24, 12.0, "a24", k24),
            flow(
                "NetCashProvidedByUsedInOperatingActivities",
                s24,
                e24,
                20.0,
                "a24",
                k24,
            ),
            flow(
                "PaymentsToAcquirePropertyPlantAndEquipment",
                s24,
                e24,
                4.0,
                "a24",
                k24,
            ),
            stock("StockholdersEquity", e24, 70.0, "a24", k24),
            // The amendment restates FY2024 revenue.
            flow("Revenues", s24, e24, 125.0, "aa24", ka),
            Row {
                taxonomy: "dei",
                concept: "EntityCommonStockSharesOutstanding",
                unit: "shares",
                ..us("x", None, date(2024, 10, 20), 10.0, "a24", k24)
            },
        ];
        let mut e = eps(e24, 1.2, "a24", k24);
        e.start = s24;
        r.push(e);
        let mut e = eps(e23, 1.0, "a23", k23);
        e.start = s23;
        r.push(e);
        r
    }

    const AS_OF: &str = "2026-01-01T00:00:00Z";

    #[test]
    fn cash_flow_view_has_flows_and_ratios_per_period() {
        let b = rows_batch(&apple(), &rows());
        let out = build_metrics(
            &apple(),
            &b,
            MetricSet::CashFlow,
            Freq::Annual,
            5,
            None,
            &[],
            AS_OF.parse().unwrap(),
        )
        .unwrap();
        assert_eq!(
            cells(&out, "fcf"),
            vec![("FY2023".into(), Some(10.0)), ("FY2024".into(), Some(16.0))]
        );
        // FY2024 FCF margin uses the restated revenue: 16 / 125.
        assert_eq!(cells(&out, "fcf_margin")[1].1, Some(16.0 / 125.0 * 100.0));
        assert_eq!(cells(&out, "cash_conversion")[0].1, Some(1.5));
        // A metric with no value anywhere is left out.
        assert!(cells(&out, "fcf_per_share").is_empty());
    }

    /// A history first captured in one go (every `known_at` the capture) is still priced
    /// at each period's own source publication, never at the capture day.
    #[test]
    fn valuations_are_dated_by_source_publication_not_capture() {
        let b = rows_batch(&apple(), &rows());
        let mut all = visible_facts(&apple(), &b, AS_OF.parse().unwrap()).unwrap();
        let capture: Timestamp = "2025-12-01T00:00:00Z".parse().unwrap();
        for f in &mut all {
            f.source_known_at = Some(f.known_at);
            f.known_at = capture;
        }
        let calendar = FiscalCalendar::infer(&all);
        let rel = relevant(Market::Us, &all, None);
        let v = first_known_valuations(Market::Us, &rel, calendar, Freq::Annual, None);
        let days: Vec<String> = v.values().map(|x| utc_day(x.at).to_string()).collect();
        assert_eq!(days, ["2023-11-03", "2024-11-01"]);
        // Without a source instant every period falls back to the capture.
        for f in &mut all {
            f.source_known_at = None;
        }
        let rel = relevant(Market::Us, &all, None);
        let v = first_known_valuations(Market::Us, &rel, calendar, Freq::Annual, None);
        assert!(v.values().all(|x| x.at == capture));
    }

    #[test]
    fn ratios_use_restated_values_and_first_known_valuation() {
        let b = rows_batch(&apple(), &rows());
        let closes = [
            (date(2024, 10, 30), 24.0),
            (date(2024, 10, 31), 25.0),
            // The filing day's own close is not used (strictly before).
            (date(2024, 11, 1), 99.0),
            (date(2025, 1, 14), 30.0),
        ];
        let out = build_metrics(
            &apple(),
            &b,
            MetricSet::Ratios,
            Freq::Annual,
            5,
            None,
            &closes,
            AS_OF.parse().unwrap(),
        )
        .unwrap();
        // Gross margin FY2024 as restated: 54 / 125.
        assert_eq!(cells(&out, "gross_margin")[1].1, Some(54.0 / 125.0 * 100.0));
        // ROE FY2024 = 12 / avg(70, 50).
        assert_eq!(cells(&out, "roe")[1].1, Some(12.0 / 60.0 * 100.0));
        assert_eq!(cells(&out, "revenue_growth")[1].1, Some(25.0));
        // P/E at first filing: close 2024-10-31 (25) / EPS 1.2; P/S uses the revenue
        // first reported (120), not the later restatement, and 10 cover shares.
        let pe = cells(&out, "pe");
        assert_eq!(pe[1].1, Some(25.0 / 1.2));
        assert_eq!(cells(&out, "ps")[1].1, Some(250.0 / 120.0));
        assert_eq!(cells(&out, "price_at_filing")[1].1, Some(25.0));
        // FY2023 was first known 2023-11-03: no close before it, so no multiple.
        assert_eq!(pe[0].1, None);
        // Before the amendment existed, the restatement is invisible (D3).
        let before: Vec<Row> = rows()
            .into_iter()
            .filter(|r| r.known_at < "2025-01-15T22")
            .collect();
        let early_batch = rows_batch(&apple(), &before);
        let early = build_metrics(
            &apple(),
            &early_batch,
            MetricSet::Ratios,
            Freq::Annual,
            5,
            None,
            &closes,
            "2025-01-15T21:59:59Z".parse().unwrap(),
        )
        .unwrap();
        assert_eq!(
            cells(&early, "gross_margin")[1].1,
            Some(54.0 / 120.0 * 100.0)
        );
        // A future row in the input is refused.
        assert!(matches!(
            build_metrics(
                &apple(),
                &b,
                MetricSet::Ratios,
                Freq::Annual,
                5,
                None,
                &closes,
                "2024-12-01T00:00:00Z".parse().unwrap()
            ),
            Err(FundamentalsError::FutureRowInInput)
        ));
    }

    #[test]
    fn filings_are_listed_newest_first_with_amendments() {
        let b = rows_batch(&apple(), &rows());
        let out = list_filings(&apple(), &b, AS_OF.parse().unwrap()).unwrap();
        assert_eq!(out.num_rows(), 3);
        assert_eq!(text(&out, "vintage_id").value(0), "aa24");
        assert_eq!(text(&out, "period_end").value(1), "2024-09-30");
    }

    #[test]
    fn kpis_withhold_multiples_after_a_split_like_move() {
        let b = rows_batch(&apple(), &rows());
        let at: Timestamp = AS_OF.parse().unwrap();
        let get = |out: &RecordBatch, id: &str| {
            let ids = text(out, "metric_id");
            let v = out
                .column_by_name("value")
                .unwrap()
                .as_any()
                .downcast_ref::<Float64Array>()
                .unwrap();
            let i = (0..out.num_rows()).find(|&i| ids.value(i) == id).unwrap();
            (
                (!v.is_null(i)).then(|| v.value(i)),
                text(out, "note")
                    .is_valid(i)
                    .then(|| text(out, "note").value(i).to_owned()),
            )
        };
        let out = build_kpis(&apple(), &b, None, &[(date(2025, 12, 30), 40.0)], at).unwrap();
        assert_eq!(get(&out, "price").0, Some(40.0));
        assert_eq!(get(&out, "market_cap").0, Some(400.0));
        assert_eq!(get(&out, "revenue_cagr_3y").0, None);
        let split = [(date(2025, 6, 1), 80.0), (date(2025, 6, 2), 40.0)];
        let out = build_kpis(&apple(), &b, None, &split, at).unwrap();
        let (pe, note) = get(&out, "market_cap");
        assert_eq!(pe, None);
        assert!(note.unwrap().contains("split-like"));
    }
}
