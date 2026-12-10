//! Security-scoped equity reference data (equities batch C, SPEC-0011 A2-c): the wire DTOs
//! of the Desktop-only `equity.summary` op (`ANR`, `EE`/`EEG`, `ERN`, `DVD`, `HDS`, `SI`)
//! and `equity.screen` op (`EQS`).
//!
//! Every value is a display reference captured by the host (never persisted). Rule D3:
//! a section carries its capture time (`known_at`); the sources publish no announcement
//! time, so estimates are "as of capture" and are never back-filled into history (the
//! reported quarters carry the consensus the source recorded for them, never today's).

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::shp1::MonitorSourceDto;

/// `equity.summary`: one section of a listing's reference data.
pub const OP_EQUITY_SUMMARY: &str = "equity.summary";
/// `equity.screen`: the equity screener.
pub const OP_EQUITY_SCREEN: &str = "equity.screen";

/// Sections of `equity.summary`.
pub const EQUITY_SECTIONS: [&str; 8] = [
    SECTION_ANALYST,
    SECTION_ESTIMATES,
    SECTION_EARNINGS,
    SECTION_DIVIDENDS,
    SECTION_HOLDERS,
    SECTION_SHORT,
    SECTION_MODEL,
    SECTION_EVENTS,
];
/// Analyst recommendations and price targets (`ANR`).
pub const SECTION_ANALYST: &str = "analyst";
/// Consensus estimates by period (`EE`, `EEG`).
pub const SECTION_ESTIMATES: &str = "estimates";
/// Reported quarters and the next report (`ERN`).
pub const SECTION_EARNINGS: &str = "earnings";
/// Dividend history and yield (`DVD`).
pub const SECTION_DIVIDENDS: &str = "dividends";
/// Holders (`HDS`).
pub const SECTION_HOLDERS: &str = "holders";
/// Short interest (`SI`).
pub const SECTION_SHORT: &str = "short";
/// Earnings model: reported and estimated EPS / revenue by quarter and year (`EM`).
pub const SECTION_MODEL: &str = "model";
/// Corporate events: earnings dates, dividend dates, splits (`EVT`).
pub const SECTION_EVENTS: &str = "events";
/// A section the source does not cover for this market (e.g. short interest on B3).
pub const NOT_COVERED: &str = "NOT_COVERED";

/// Most rows of any list in an `equity.summary` answer.
pub const MAX_SUMMARY_ROWS: usize = 600;
/// Most rows of an `equity.screen` answer.
pub const MAX_SCREEN_ROWS: usize = 500;
/// Markets of `equity.screen`.
pub const SCREEN_MARKETS: [&str; 2] = ["US", "BR"];
/// Sort keys of `equity.screen`.
pub const SCREEN_SORTS: [&str; 7] = [
    "mcap",
    "chg",
    "volume",
    "pe",
    "div_yield",
    "name",
    "perf_ytd",
];

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

fn parse_as_of(as_of: &str, reason: &'static str) -> Result<jiff::Timestamp, CoreError> {
    if as_of.is_empty() || as_of.len() > 64 {
        return Err(wire_error(reason));
    }
    as_of
        .parse::<jiff::Timestamp>()
        .map_err(|_| wire_error(reason))
}

/// `^[A-Za-z0-9_-]{1,32}$` (the `provider.trigger_sync` ticker alphabet).
fn is_ticker(ticker: &str) -> bool {
    (1..=32).contains(&ticker.len())
        && ticker
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `^[A-Z0-9]{2,8}$` (a SPEC-0025 exchange token).
fn is_exchange(exchange: &str) -> bool {
    (2..=8).contains(&exchange.len())
        && exchange
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// `equity.summary` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquitySummaryReq {
    /// Listing ticker (`AAPL`, `PETR4`, `BRK-B`).
    pub ticker: String,
    /// Exchange token (`US`, `B3`, a MIC).
    pub exchange: String,
    /// One of [`EQUITY_SECTIONS`].
    pub section: String,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl EquitySummaryReq {
    /// Checks the alphabets and the closed section set and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !is_ticker(&self.ticker) {
            return Err(wire_error("shp1 equity: bad ticker"));
        }
        if !is_exchange(&self.exchange) {
            return Err(wire_error("shp1 equity: bad exchange"));
        }
        if !EQUITY_SECTIONS.contains(&self.section.as_str()) {
            return Err(wire_error("shp1 equity: unsupported section"));
        }
        parse_as_of(&self.as_of, "shp1 equity: as_of must be RFC 3339")
    }
}

/// Recommendation counts of one month (`0m` = this month, `-1m`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecTrendDto {
    pub period: String,
    pub strong_buy: u32,
    pub buy: u32,
    pub hold: u32,
    pub sell: u32,
    pub strong_sell: u32,
}

/// One broker rating action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatingActionDto {
    /// `YYYY-MM-DD` (UTC date of the action).
    pub date: String,
    pub firm: String,
    pub to_grade: Option<String>,
    pub from_grade: Option<String>,
    /// `up`, `down`, `main`, `init`, `reit`.
    pub action: Option<String>,
    pub price_target: Option<f64>,
    pub prior_price_target: Option<f64>,
}

/// `ANR`: consensus rating, price targets, monthly trend and broker actions.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalystDto {
    pub price: Option<f64>,
    pub target_mean: Option<f64>,
    pub target_median: Option<f64>,
    pub target_high: Option<f64>,
    pub target_low: Option<f64>,
    pub analysts: Option<u32>,
    /// `strong_buy`, `buy`, `hold`, `underperform`, `sell`.
    pub rec_key: Option<String>,
    /// 1 (strong buy) … 5 (sell).
    pub rec_mean: Option<f64>,
    pub trend: Vec<RecTrendDto>,
    pub actions: Vec<RatingActionDto>,
}

/// `EE` / `EEG`: the consensus of one period (`0q`, `+1q`, `0y`, `+1y`, `+5y`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EstimateDto {
    pub period: String,
    /// Period end, `YYYY-MM-DD`.
    pub end_date: Option<String>,
    /// Growth the analysts expect for the period (fraction).
    pub growth: Option<f64>,
    pub eps_avg: Option<f64>,
    pub eps_low: Option<f64>,
    pub eps_high: Option<f64>,
    pub eps_year_ago: Option<f64>,
    pub eps_analysts: Option<u32>,
    pub eps_growth: Option<f64>,
    pub rev_avg: Option<f64>,
    pub rev_low: Option<f64>,
    pub rev_high: Option<f64>,
    pub rev_year_ago: Option<f64>,
    pub rev_analysts: Option<u32>,
    pub rev_growth: Option<f64>,
    /// The EPS consensus now and 7 / 30 / 60 / 90 days ago (the source's own record).
    pub eps_trend_current: Option<f64>,
    pub eps_trend_7d: Option<f64>,
    pub eps_trend_30d: Option<f64>,
    pub eps_trend_60d: Option<f64>,
    pub eps_trend_90d: Option<f64>,
    pub up_7d: Option<u32>,
    pub up_30d: Option<u32>,
    pub down_7d: Option<u32>,
    pub down_30d: Option<u32>,
}

/// `ERN`: one reported quarter, EPS actual vs the consensus the source recorded for it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EarningsReportDto {
    /// Quarter end, `YYYY-MM-DD`.
    pub quarter_end: String,
    pub eps_actual: Option<f64>,
    pub eps_estimate: Option<f64>,
    pub eps_difference: Option<f64>,
    /// Fraction (0.05 = 5 % beat).
    pub surprise_pct: Option<f64>,
}

/// `ERN`: revenue and earnings of a fiscal quarter (`3Q2025`) or year (`2025`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EarningsPeriodDto {
    pub label: String,
    /// `quarterly` | `yearly`.
    pub freq: String,
    pub revenue: Option<f64>,
    pub earnings: Option<f64>,
}

/// `ERN`: the next announcement and its consensus.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NextEarningsDto {
    /// `YYYY-MM-DD`, one or two (a window).
    pub dates: Vec<String>,
    /// Not confirmed by the company yet.
    pub estimated: bool,
    pub eps_avg: Option<f64>,
    pub eps_low: Option<f64>,
    pub eps_high: Option<f64>,
    pub rev_avg: Option<f64>,
    pub rev_low: Option<f64>,
    pub rev_high: Option<f64>,
}

/// `ERN` section.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EarningsDto {
    pub next: Option<NextEarningsDto>,
    pub history: Vec<EarningsReportDto>,
    pub periods: Vec<EarningsPeriodDto>,
}

/// One cash dividend, as traded (split-unadjusted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DividendDto {
    /// Ex-date, `YYYY-MM-DD` (exchange-local).
    pub ex_date: String,
    pub amount: f64,
}

/// `DVD` section.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DividendsDto {
    pub price: Option<f64>,
    pub rate_fwd: Option<f64>,
    /// Fraction.
    pub yield_fwd: Option<f64>,
    pub rate_ttm: Option<f64>,
    /// Fraction.
    pub yield_ttm: Option<f64>,
    /// Fraction.
    pub payout_ratio: Option<f64>,
    /// Percent (the source's own unit).
    pub yield_5y_avg_pct: Option<f64>,
    pub next_ex_date: Option<String>,
    pub next_pay_date: Option<String>,
    /// Oldest first.
    pub history: Vec<DividendDto>,
}

/// One holder of a position.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HolderDto {
    pub name: String,
    /// Fraction of shares outstanding.
    pub pct_held: Option<f64>,
    pub position: Option<f64>,
    pub value: Option<f64>,
    /// `YYYY-MM-DD`.
    pub report_date: Option<String>,
    /// Fraction.
    pub pct_change: Option<f64>,
}

/// One insider (public filings: officer or director).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InsiderDto {
    pub name: String,
    pub relation: Option<String>,
    /// `YYYY-MM-DD` of the latest transaction.
    pub date: Option<String>,
    pub transaction: Option<String>,
    pub position: Option<f64>,
}

/// `HDS` section.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldersDto {
    /// Fractions.
    pub insiders_pct: Option<f64>,
    pub institutions_pct: Option<f64>,
    pub institutions_float_pct: Option<f64>,
    pub institutions_count: Option<u32>,
    pub institutions: Vec<HolderDto>,
    pub funds: Vec<HolderDto>,
    pub insiders: Vec<InsiderDto>,
}

/// `SI` section.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortInterestDto {
    pub shares_short: Option<f64>,
    pub shares_short_prior: Option<f64>,
    /// Days to cover.
    pub short_ratio: Option<f64>,
    /// Fractions.
    pub short_pct_float: Option<f64>,
    pub short_pct_out: Option<f64>,
    /// Settlement date of the figure, `YYYY-MM-DD`.
    pub settlement_date: Option<String>,
    /// Settlement date of the prior figure, `YYYY-MM-DD`.
    pub prior_date: Option<String>,
    pub float_shares: Option<f64>,
    pub shares_out: Option<f64>,
}

/// One column of the earnings model (`EM`): a reported or estimated quarter or year.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRowDto {
    /// `Q3 2024` (calendar quarter of the period end) or `FY2024`.
    pub period: String,
    /// `quarter` | `year`.
    pub kind: String,
    /// `reported` | `estimate`.
    pub status: String,
    /// The source's period code for an estimate (`0q`, `+1q`, `0y`, `+1y`).
    pub code: Option<String>,
    pub end_date: Option<String>,
    pub eps_actual: Option<f64>,
    /// For a reported quarter: the consensus the source recorded before the report.
    pub eps_estimate: Option<f64>,
    pub eps_low: Option<f64>,
    pub eps_high: Option<f64>,
    /// Fraction (`0.05` = 5 %).
    pub surprise_pct: Option<f64>,
    pub revenue_actual: Option<f64>,
    pub earnings_actual: Option<f64>,
    pub revenue_estimate: Option<f64>,
    pub revenue_low: Option<f64>,
    pub revenue_high: Option<f64>,
    /// Estimated growth versus a year earlier, fractions.
    pub eps_growth: Option<f64>,
    pub revenue_growth: Option<f64>,
    pub analysts: Option<u32>,
    /// EPS consensus 30 days ago (revision = current vs this).
    pub eps_30d_ago: Option<f64>,
}

/// One corporate event (`EVT`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventDto {
    /// `YYYY-MM-DD` (exchange-local for dividends and splits).
    pub date: String,
    /// The end of a date range (an earnings window), else `None`.
    pub end_date: Option<String>,
    /// `earnings` | `ex_dividend` | `dividend_pay` | `dividend` | `split`.
    pub kind: String,
    pub title: String,
    /// Dividend amount per share (as traded) or split ratio (new / old shares).
    pub value: Option<f64>,
    /// The source marks the date as an estimate.
    pub estimated: bool,
}

/// One share split (`EVT`, `DVD`): `ratio` = new shares per old share.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SplitDto {
    pub date: String,
    pub numerator: f64,
    pub denominator: f64,
}

/// `equity.summary` response: the requested section only (the others are `None`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquitySummaryResp {
    pub ticker: String,
    pub exchange: String,
    pub section: String,
    /// The vendor symbol the values came from (`PETR4.SA`).
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub currency: Option<String>,
    /// Currency of the financial figures (may differ from the listing's, e.g. ADRs).
    pub financial_currency: Option<String>,
    pub refreshing: bool,
    pub source: MonitorSourceDto,
    pub analyst: Option<AnalystDto>,
    pub estimates: Option<Vec<EstimateDto>>,
    pub earnings: Option<EarningsDto>,
    pub dividends: Option<DividendsDto>,
    pub holders: Option<HoldersDto>,
    pub short: Option<ShortInterestDto>,
    #[serde(default)]
    pub model: Option<Vec<ModelRowDto>>,
    #[serde(default)]
    pub events: Option<Vec<EventDto>>,
}

fn finite(values: &[Option<f64>]) -> bool {
    values.iter().flatten().all(|v| v.is_finite())
}

impl EquitySummaryResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        let too_many = |n: usize| n > MAX_SUMMARY_ROWS;
        let mut ok = true;
        if let Some(a) = &self.analyst {
            ok &= !too_many(a.trend.len()) && !too_many(a.actions.len());
            ok &= finite(&[
                a.price,
                a.target_mean,
                a.target_median,
                a.target_high,
                a.target_low,
                a.rec_mean,
            ]);
            ok &= a
                .actions
                .iter()
                .all(|r| finite(&[r.price_target, r.prior_price_target]));
        }
        if let Some(e) = &self.estimates {
            ok &= !too_many(e.len());
            ok &= e.iter().all(|r| {
                finite(&[
                    r.growth,
                    r.eps_avg,
                    r.eps_low,
                    r.eps_high,
                    r.eps_year_ago,
                    r.eps_growth,
                    r.rev_avg,
                    r.rev_low,
                    r.rev_high,
                    r.rev_year_ago,
                    r.rev_growth,
                    r.eps_trend_current,
                    r.eps_trend_7d,
                    r.eps_trend_30d,
                    r.eps_trend_60d,
                    r.eps_trend_90d,
                ])
            });
        }
        if let Some(e) = &self.earnings {
            ok &= !too_many(e.history.len()) && !too_many(e.periods.len());
            ok &= e.history.iter().all(|r| {
                finite(&[
                    r.eps_actual,
                    r.eps_estimate,
                    r.eps_difference,
                    r.surprise_pct,
                ])
            });
            ok &= e.periods.iter().all(|r| finite(&[r.revenue, r.earnings]));
        }
        if let Some(d) = &self.dividends {
            ok &= !too_many(d.history.len());
            ok &= d.history.iter().all(|r| r.amount.is_finite());
            ok &= finite(&[
                d.price,
                d.rate_fwd,
                d.yield_fwd,
                d.rate_ttm,
                d.yield_ttm,
                d.payout_ratio,
                d.yield_5y_avg_pct,
            ]);
        }
        if let Some(h) = &self.holders {
            ok &= !too_many(h.institutions.len())
                && !too_many(h.funds.len())
                && !too_many(h.insiders.len());
            ok &= finite(&[h.insiders_pct, h.institutions_pct, h.institutions_float_pct]);
            ok &= h
                .institutions
                .iter()
                .chain(&h.funds)
                .all(|r| finite(&[r.pct_held, r.position, r.value, r.pct_change]));
            ok &= h.insiders.iter().all(|r| finite(&[r.position]));
        }
        if let Some(m) = &self.model {
            ok &= !too_many(m.len());
            ok &= m.iter().all(|r| {
                finite(&[
                    r.eps_actual,
                    r.eps_estimate,
                    r.eps_low,
                    r.eps_high,
                    r.surprise_pct,
                    r.revenue_actual,
                    r.earnings_actual,
                    r.revenue_estimate,
                    r.revenue_low,
                    r.revenue_high,
                    r.eps_growth,
                    r.revenue_growth,
                    r.eps_30d_ago,
                ])
            });
        }
        if let Some(e) = &self.events {
            ok &= !too_many(e.len());
            ok &= e.iter().all(|r| finite(&[r.value]));
        }
        if let Some(s) = &self.short {
            ok &= finite(&[
                s.shares_short,
                s.shares_short_prior,
                s.short_ratio,
                s.short_pct_float,
                s.short_pct_out,
                s.float_shares,
                s.shares_out,
            ]);
        }
        if ok {
            Ok(())
        } else {
            Err(wire_error("shp1 equity: bad summary"))
        }
    }
}

/// `equity.screen` request. Bounds are inclusive; `None` means no bound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquityScreenReq {
    /// One of [`SCREEN_MARKETS`].
    pub market: String,
    /// Exact sector name as the screener spells it (`Technology Services`); `None` = all.
    pub sector: Option<String>,
    /// Market cap in US dollars.
    pub mcap_min: Option<f64>,
    pub mcap_max: Option<f64>,
    pub pe_min: Option<f64>,
    pub pe_max: Option<f64>,
    /// Percent.
    pub div_yield_min: Option<f64>,
    /// Day change, percent.
    pub chg_min: Option<f64>,
    pub chg_max: Option<f64>,
    /// Shares traded today.
    pub volume_min: Option<f64>,
    /// One of [`SCREEN_SORTS`].
    pub sort: String,
    pub descending: bool,
    /// `1..=`[`MAX_SCREEN_ROWS`].
    pub limit: u32,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
    /// Also answer the sector / industry groups of the whole universe (`GICS`).
    #[serde(default)]
    pub groups: bool,
    /// A listing ticker whose sector and industry the answer names (`GICS`).
    #[serde(default)]
    pub focus: Option<String>,
}

impl EquityScreenReq {
    /// Checks the closed sets, the bounds and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !SCREEN_MARKETS.contains(&self.market.as_str()) {
            return Err(wire_error("shp1 screen: unsupported market"));
        }
        if !SCREEN_SORTS.contains(&self.sort.as_str()) {
            return Err(wire_error("shp1 screen: unsupported sort"));
        }
        if self.limit == 0 || self.limit as usize > MAX_SCREEN_ROWS {
            return Err(wire_error("shp1 screen: limit out of range"));
        }
        if let Some(sector) = &self.sector {
            if sector.is_empty()
                || sector.len() > 64
                || !sector
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" &-,.'/".contains(&b))
            {
                return Err(wire_error("shp1 screen: bad sector"));
            }
        }
        let bounds = [
            self.mcap_min,
            self.mcap_max,
            self.pe_min,
            self.pe_max,
            self.div_yield_min,
            self.chg_min,
            self.chg_max,
            self.volume_min,
        ];
        if !finite(&bounds) {
            return Err(wire_error("shp1 screen: non-finite bound"));
        }
        if self.focus.as_deref().is_some_and(|t| !is_ticker(t)) {
            return Err(wire_error("shp1 screen: bad focus ticker"));
        }
        parse_as_of(&self.as_of, "shp1 screen: as_of must be RFC 3339")
    }
}

/// One screener hit.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenRowDto {
    /// Listing ticker in Sentinel form (`AAPL`, `PETR4`).
    pub ticker: String,
    /// Sentinel exchange token (`US`, `B3`).
    pub exchange: String,
    /// The screener's own symbol (`NASDAQ:AAPL`).
    pub vendor_symbol: String,
    pub name: Option<String>,
    pub sector: Option<String>,
    pub industry: Option<String>,
    pub currency: Option<String>,
    pub last: Option<f64>,
    /// Percent.
    pub chg_pct: Option<f64>,
    pub volume: Option<f64>,
    /// US dollars.
    pub mcap_usd: Option<f64>,
    pub pe: Option<f64>,
    /// Percent.
    pub div_yield_pct: Option<f64>,
    /// Percent.
    pub perf_ytd_pct: Option<f64>,
}

/// Most sector / industry groups of an `equity.screen` answer.
pub const MAX_SCREEN_GROUPS: usize = 400;

/// One sector or industry of the screener's own taxonomy (`GICS`; not the licensed GICS).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectorGroupDto {
    pub sector: String,
    /// `None` for the sector's own row.
    pub industry: Option<String>,
    pub members: u32,
    /// Sum of the members' market caps, US dollars.
    pub mcap_usd: Option<f64>,
    /// Market-cap-weighted day change, percent.
    pub chg_pct: Option<f64>,
    /// Market-cap-weighted year-to-date performance, percent.
    pub perf_ytd_pct: Option<f64>,
    /// Median trailing P/E of the members with one.
    pub pe_median: Option<f64>,
    /// The largest members' tickers (at most 5).
    pub leaders: Vec<String>,
}

/// `equity.screen` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquityScreenResp {
    pub market: String,
    pub refreshing: bool,
    pub source: MonitorSourceDto,
    /// Matches of the filters (rows hold the first `limit`).
    pub total: u32,
    /// Sectors of the market's universe (the filter's choices).
    pub sectors: Vec<String>,
    pub rows: Vec<ScreenRowDto>,
    /// Sector rows then their industries (only when the request asked for `groups`).
    #[serde(default)]
    pub groups: Vec<SectorGroupDto>,
    /// The focus listing's `(sector, industry)`, when found.
    #[serde(default)]
    pub focus_sector: Option<String>,
    #[serde(default)]
    pub focus_industry: Option<String>,
}

impl EquityScreenResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.rows.len() > MAX_SCREEN_ROWS
            || self.sectors.len() > 64
            || self.groups.len() > MAX_SCREEN_GROUPS
        {
            return Err(wire_error("shp1 screen: too many rows"));
        }
        let ok = self.rows.iter().all(|r| {
            finite(&[
                r.last,
                r.chg_pct,
                r.volume,
                r.mcap_usd,
                r.pe,
                r.div_yield_pct,
                r.perf_ytd_pct,
            ])
        }) && self
            .groups
            .iter()
            .all(|g| finite(&[g.mcap_usd, g.chg_pct, g.perf_ytd_pct, g.pe_median]));
        if ok {
            Ok(())
        } else {
            Err(wire_error("shp1 screen: non-finite number"))
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn summary_request_checks_alphabets_and_sections() {
        let ok = EquitySummaryReq {
            ticker: "BRK-B".into(),
            exchange: "US".into(),
            section: "analyst".into(),
            as_of: "2026-12-09T12:00:00Z".into(),
        };
        assert!(ok.validate().is_ok());
        for bad in [
            EquitySummaryReq {
                ticker: "A.B".into(),
                ..ok.clone()
            },
            EquitySummaryReq {
                exchange: "us".into(),
                ..ok.clone()
            },
            EquitySummaryReq {
                section: "everything".into(),
                ..ok.clone()
            },
            EquitySummaryReq {
                as_of: "yesterday".into(),
                ..ok.clone()
            },
        ] {
            assert!(bad.validate().is_err());
        }
    }

    #[test]
    fn screen_request_checks_market_sort_limit_and_bounds() {
        let ok = EquityScreenReq {
            market: "BR".into(),
            sector: Some("Energy Minerals".into()),
            mcap_min: Some(1e9),
            mcap_max: None,
            pe_min: None,
            pe_max: Some(15.0),
            div_yield_min: Some(4.0),
            chg_min: None,
            chg_max: None,
            volume_min: None,
            sort: "mcap".into(),
            descending: true,
            limit: 100,
            as_of: "2026-12-09T12:00:00Z".into(),
            groups: false,
            focus: None,
        };
        assert!(ok.validate().is_ok());
        assert!(EquityScreenReq {
            market: "JP".into(),
            ..ok.clone()
        }
        .validate()
        .is_err());
        assert!(EquityScreenReq {
            limit: 0,
            ..ok.clone()
        }
        .validate()
        .is_err());
        assert!(EquityScreenReq {
            pe_max: Some(f64::NAN),
            ..ok.clone()
        }
        .validate()
        .is_err());
        assert!(EquityScreenReq {
            sector: Some("x\"; drop".into()),
            ..ok
        }
        .validate()
        .is_err());
    }
}
