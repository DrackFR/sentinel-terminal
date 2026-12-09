//! Yahoo Finance JSON parsers (SIMD via `sonic-rs`), split unadjustment, and schema-drift guards.
//!
//! Ported from PersonalBB `yahoo.py`:
//! - `parse_chart_daily`: daily OHLCV bars, dividends, splits, meta, and schema-drift report.
//!   Yahoo's `close` is split-adjusted and `adjclose` is split+dividend adjusted (`adjclose` is
//!   deliberately ignored for raw bars per Rule D3). Pre-split OHLC and dividend amounts are
//!   reconstructed back to as-traded raw prices using `events.splits` (`raw = adj * factor`,
//!   `raw_vol = vol / factor`) where `factor` is the product of all split ratios strictly after
//!   the bar's trade date.
//! - `parse_intraday`: intraday bars (`1m`..`90m`, `60m`) with UTC `timestamp_ns`, dropping
//!   null-close gaps and flagging all-null drift.
//! - `parse_quote`: latest quote derived from chart `meta` and recent bars, stamped with
//!   `known_at = captured_at` (never earlier).
//! - `parse_search`: symbol search hits from `/v1/finance/search`.

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::{
    CorporateActionEvent, CorporateActionKind, CurrencyCode, Figi, FreshnessBadge, ProviderId,
    QuoteSnapshot, RawOhlcvBar,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::official::common::date_to_ns;

const PROVIDER: &str = "yahoo";

/// Provenance of daily bar prices returned by Yahoo Finance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceBasis {
    /// No split event occurred strictly after any kept bar; Yahoo's OHLC equals raw traded prices.
    UnmodifiedNoSplits,
    /// At least one kept bar preceded a split in `events.splits` and was unadjusted back to
    /// as-traded raw prices (`price * cum_split_factor`, `volume / cum_split_factor`).
    ReconstructedFromSplits,
}

/// Schema-drift diagnostics observed while parsing a Yahoo payload (audit P-65).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DriftReport {
    /// Total timestamps present in the Yahoo payload.
    pub total_rows: usize,
    /// Rows dropped because `close` was null (holidays, empty auctions, or drift).
    pub null_close_rows: usize,
    /// Kept rows where `open`, `high`, or `low` was null and filled from `close`.
    pub partial_null_ohlc_rows: usize,
    /// Whether `indicators.adjclose` was absent.
    pub missing_adjclose: bool,
}

/// Chart metadata extracted from Yahoo's `meta` object.
#[derive(Debug, Clone, PartialEq)]
pub struct YahooMeta {
    pub symbol: String,
    pub currency: Option<String>,
    pub exchange: Option<String>,
    pub exchange_name: Option<String>,
    pub timezone: Option<String>,
    pub gmtoffset_secs: i64,
    pub instrument_type: Option<String>,
    pub name: String,
    pub regular_market_price: Option<f64>,
    pub regular_market_time: Option<Timestamp>,
    pub regular_market_date: Option<Date>,
    pub prev_close: Option<f64>,
    pub day_high: Option<f64>,
    pub day_low: Option<f64>,
    pub volume: Option<f64>,
    pub high_52w: Option<f64>,
    pub low_52w: Option<f64>,
}

/// Parsed daily Yahoo chart response: raw (split-unadjusted) bars and corporate actions kept apart.
#[derive(Debug, Clone)]
pub struct YahooChartOutput {
    pub figi: Figi,
    pub bars: Vec<RawOhlcvBar>,
    pub corporate_actions: Vec<CorporateActionEvent>,
    pub meta: YahooMeta,
    pub price_basis: PriceBasis,
    pub drift: DriftReport,
    pub captured_at: Timestamp,
    pub freshness: FreshnessBadge,
}

/// Parsed intraday Yahoo chart response.
#[derive(Debug, Clone)]
pub struct YahooIntradayOutput {
    pub symbol: String,
    pub bars: Vec<RawOhlcvBar>,
    pub meta: YahooMeta,
    pub drift: DriftReport,
    pub captured_at: Timestamp,
    pub freshness: FreshnessBadge,
}

/// Latest quote derived from Yahoo chart `meta` and recent bars.
#[derive(Debug, Clone, PartialEq)]
pub struct YahooQuote {
    pub symbol: String,
    pub price: f64,
    pub prev_close: Option<f64>,
    pub change_pct: Option<f64>,
    pub date: Option<Date>,
    pub price_time: Option<Timestamp>,
    pub currency: Option<String>,
    pub name: String,
    pub exchange: Option<String>,
    pub instrument_type: Option<String>,
    /// Point-in-time knowledge instant: always `captured_at` (never earlier).
    pub known_at: Timestamp,
    pub freshness: FreshnessBadge,
}

impl YahooQuote {
    /// Converts this quote into a canonical [`QuoteSnapshot`] for `figi`.
    #[must_use]
    pub fn to_quote_snapshot(&self, figi: Figi, volume: Option<f64>) -> QuoteSnapshot {
        let ts = self.price_time.unwrap_or(self.known_at);
        let timestamp_ns = i64::try_from(ts.as_nanosecond()).unwrap_or(0);
        QuoteSnapshot {
            figi,
            timestamp_ns,
            bid: f64::NAN,
            ask: f64::NAN,
            last: self.price,
            bid_size: f64::NAN,
            ask_size: f64::NAN,
            volume: volume.unwrap_or(f64::NAN),
        }
    }
}

/// One symbol lookup hit from `/v1/finance/search`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YahooSearchHit {
    pub symbol: String,
    pub short_name: Option<String>,
    pub long_name: Option<String>,
    pub exchange: Option<String>,
    pub exchange_name: Option<String>,
    pub quote_type: Option<String>,
}

// ------------------------------------------------------------------ Serde wire structs

#[derive(Deserialize)]
struct ChartEnvelope {
    chart: Option<ChartBody>,
}

#[derive(Deserialize)]
struct ChartBody {
    result: Option<Vec<ChartResult>>,
    error: Option<ChartError>,
}

#[derive(Deserialize)]
struct ChartError {
    code: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
struct ChartResult {
    meta: Option<WireMeta>,
    #[serde(default)]
    timestamp: Option<Vec<i64>>,
    indicators: Option<WireIndicators>,
    events: Option<WireEvents>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireMeta {
    symbol: Option<String>,
    currency: Option<String>,
    exchange_name: Option<String>,
    full_exchange_name: Option<String>,
    exchange_timezone_name: Option<String>,
    gmtoffset: Option<i64>,
    instrument_type: Option<String>,
    long_name: Option<String>,
    short_name: Option<String>,
    regular_market_time: Option<i64>,
    regular_market_price: Option<f64>,
    regular_market_day_high: Option<f64>,
    regular_market_day_low: Option<f64>,
    regular_market_volume: Option<f64>,
    previous_close: Option<f64>,
    chart_previous_close: Option<f64>,
    fifty_two_week_high: Option<f64>,
    fifty_two_week_low: Option<f64>,
}

#[derive(Deserialize)]
struct WireIndicators {
    #[serde(default)]
    quote: Option<Vec<WireQuoteColumns>>,
    #[serde(default)]
    adjclose: Option<Vec<WireAdjClose>>,
}

#[derive(Deserialize, Default)]
struct WireQuoteColumns {
    #[serde(default)]
    open: Vec<Option<f64>>,
    #[serde(default)]
    high: Vec<Option<f64>>,
    #[serde(default)]
    low: Vec<Option<f64>>,
    #[serde(default)]
    close: Vec<Option<f64>>,
    #[serde(default)]
    volume: Vec<Option<f64>>,
}

#[derive(Deserialize)]
struct WireAdjClose {
    #[serde(default)]
    adjclose: Vec<Option<f64>>,
}

#[derive(Deserialize, Default)]
struct WireEvents {
    #[serde(default)]
    dividends: BTreeMap<String, WireDividend>,
    #[serde(default)]
    splits: BTreeMap<String, WireSplit>,
}

#[derive(Deserialize)]
struct WireDividend {
    date: i64,
    amount: Option<f64>,
}

#[derive(Deserialize)]
struct WireSplit {
    date: i64,
    numerator: Option<f64>,
    denominator: Option<f64>,
}

#[derive(Deserialize)]
struct SearchEnvelope {
    #[serde(default)]
    quotes: Vec<WireSearchQuote>,
}

#[derive(Deserialize)]
struct WireSearchQuote {
    symbol: Option<String>,
    shortname: Option<String>,
    longname: Option<String>,
    exchange: Option<String>,
    #[serde(rename = "exchDisp")]
    exch_disp: Option<String>,
    #[serde(rename = "quoteType")]
    quote_type: Option<String>,
}

// ------------------------------------------------------------------ Helpers

fn json_error(what: &str, e: &sonic_rs::Error) -> ProviderError {
    ProviderError::parse(
        PROVIDER,
        format!(
            "{what}: {:?} error at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        ),
    )
}

fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

/// Converts a Yahoo Unix timestamp (seconds) to an exchange-local trade [`Date`].
///
/// Yahoo's `meta.gmtoffset` is today's offset, so a midnight-stamped bar from the other side
/// of a DST boundary lands at 22:00/23:00 the previous day. Matching PersonalBB's
/// `yahoo._local_date`, local times from 22:00 onward advance by 3 hours to the true session day.
pub fn local_date(ts_secs: i64, gmtoffset_secs: i64) -> Result<Date, ProviderError> {
    let mut shifted = ts_secs
        .checked_add(gmtoffset_secs)
        .ok_or_else(|| ProviderError::parse(PROVIDER, "timestamp overflow"))?;
    let dt = Timestamp::from_second(shifted)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid unix timestamp"))?
        .to_zoned_datetime(TimeZone::UTC);
    if dt.hour() >= 22 {
        shifted = shifted
            .checked_add(3 * 3_600)
            .ok_or_else(|| ProviderError::parse(PROVIDER, "timestamp overflow"))?;
        let fixed = Timestamp::from_second(shifted)
            .map_err(|_| ProviderError::parse(PROVIDER, "invalid unix timestamp"))?
            .to_zoned_datetime(TimeZone::UTC);
        return Ok(fixed.date());
    }
    Ok(dt.date())
}

fn unwrap_chart_result(body: &[u8], symbol: &str) -> Result<ChartResult, ProviderError> {
    let env: ChartEnvelope =
        sonic_rs::from_slice(body).map_err(|e| json_error("yahoo chart", &e))?;
    let chart = env
        .chart
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing `chart` object"))?;
    if let Some(err) = chart.error {
        let detail = err
            .description
            .or(err.code)
            .unwrap_or_else(|| "unknown yahoo chart error".to_owned());
        let clipped: String = detail.chars().take(200).collect();
        return Err(ProviderError::parse(
            PROVIDER,
            format!("{symbol}: {clipped}"),
        ));
    }
    chart
        .result
        .and_then(|mut list| list.drain(..).next())
        .ok_or_else(|| ProviderError::parse(PROVIDER, format!("{symbol}: empty chart result")))
}

fn parse_meta(raw: Option<WireMeta>, fallback_symbol: &str) -> Result<YahooMeta, ProviderError> {
    let m = raw.unwrap_or_default();
    let off = m.gmtoffset.unwrap_or(0);
    let regular_market_time = match m.regular_market_time {
        Some(t) => Some(
            Timestamp::from_second(t)
                .map_err(|_| ProviderError::parse(PROVIDER, "bad regularMarketTime"))?,
        ),
        None => None,
    };
    let regular_market_date = match m.regular_market_time {
        Some(t) => Some(local_date(t, off)?),
        None => None,
    };
    let symbol = m.symbol.unwrap_or_else(|| fallback_symbol.to_owned());
    let name = m
        .long_name
        .clone()
        .or_else(|| m.short_name.clone())
        .unwrap_or_else(|| symbol.clone());
    let prev_close = finite(m.previous_close).or_else(|| finite(m.chart_previous_close));
    Ok(YahooMeta {
        symbol,
        currency: m.currency,
        exchange: m.exchange_name,
        exchange_name: m.full_exchange_name,
        timezone: m.exchange_timezone_name,
        gmtoffset_secs: off,
        instrument_type: m.instrument_type,
        name,
        regular_market_price: finite(m.regular_market_price),
        regular_market_time,
        regular_market_date,
        prev_close,
        day_high: finite(m.regular_market_day_high),
        day_low: finite(m.regular_market_day_low),
        volume: finite(m.regular_market_volume),
        high_52w: finite(m.fifty_two_week_high),
        low_52w: finite(m.fifty_two_week_low),
    })
}

/// Intermediate split-adjusted bar before unadjustment.
#[derive(Debug, Clone, Copy)]
struct SplitAdjBar {
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: f64,
    volume: Option<f64>,
}

/// Intermediate parsed daily chart (still in Yahoo's split-adjusted scale, before FIGI binding).
pub(crate) struct ParsedDaily {
    pub(crate) meta: YahooMeta,
    bars: BTreeMap<Date, SplitAdjBar>,
    splits: Vec<(Date, f64, f64)>, // (ex_date, numerator, denominator)
    dividends: Vec<(Date, f64)>,   // (ex_date, split_adj_amount)
    pub(crate) drift: DriftReport,
}

fn parse_daily_raw(body: &[u8], symbol: &str) -> Result<ParsedDaily, ProviderError> {
    let res = unwrap_chart_result(body, symbol)?;
    let meta = parse_meta(res.meta, symbol)?;
    let off = meta.gmtoffset_secs;
    let timestamps = res.timestamp.unwrap_or_default();

    let missing_adjclose = res
        .indicators
        .as_ref()
        .and_then(|ind| ind.adjclose.as_ref())
        .and_then(|list| list.first())
        .is_none_or(|a| a.adjclose.is_empty());

    let quote_cols = res
        .indicators
        .and_then(|ind| ind.quote)
        .and_then(|mut list| list.drain(..).next());

    if !timestamps.is_empty() && quote_cols.is_none() {
        return Err(ProviderError::parse(
            PROVIDER,
            "yahoo schema drift: timestamps present but indicators.quote missing",
        ));
    }
    let q = quote_cols.unwrap_or_default();

    let mut bars: BTreeMap<Date, SplitAdjBar> = BTreeMap::new();
    let mut null_opens: BTreeMap<Date, Option<f64>> = BTreeMap::new();
    let mut drift = DriftReport {
        total_rows: timestamps.len(),
        null_close_rows: 0,
        partial_null_ohlc_rows: 0,
        missing_adjclose,
    };

    for (i, &ts) in timestamps.iter().enumerate() {
        let day = local_date(ts, off)?;
        let close = finite(q.close.get(i).copied().flatten());
        let open = finite(q.open.get(i).copied().flatten());
        let Some(close) = close else {
            drift.null_close_rows += 1;
            null_opens.insert(day, open);
            continue;
        };
        let high = finite(q.high.get(i).copied().flatten());
        let low = finite(q.low.get(i).copied().flatten());
        let volume = finite(q.volume.get(i).copied().flatten());
        if open.is_none() || high.is_none() || low.is_none() {
            drift.partial_null_ohlc_rows += 1;
        }
        // Duplicate dates in one response (live bar alongside session bar): last one wins.
        bars.insert(
            day,
            SplitAdjBar {
                open,
                high,
                low,
                close,
                volume,
            },
        );
    }

    // Tokyo (and similar exchanges) list today's live session with null OHLC while meta already
    // carries regularMarketPrice / dayHigh / dayLow / volume.
    if let (Some(today), Some(price)) = (meta.regular_market_date, meta.regular_market_price) {
        let latest = bars.keys().next_back().copied();
        if let Some(open) = null_opens.get(&today).copied() {
            if !bars.contains_key(&today) && latest.is_none_or(|last| today > last) {
                bars.insert(
                    today,
                    SplitAdjBar {
                        open,
                        high: meta.day_high,
                        low: meta.day_low,
                        close: price,
                        volume: meta.volume,
                    },
                );
            }
        }
    }

    // Schema drift guard (audit P-65): non-empty timestamps with every single close null.
    if !timestamps.is_empty() && bars.is_empty() {
        return Err(ProviderError::parse(
            PROVIDER,
            "yahoo schema drift: all close values returned null",
        ));
    }
    // Systematic OHLC null drift: >= 5 rows kept and every single row is missing open/high/low.
    if bars.len() >= 5 && drift.partial_null_ohlc_rows >= bars.len() {
        return Err(ProviderError::parse(
            PROVIDER,
            "yahoo schema drift: all open/high/low columns returned null",
        ));
    }

    let events = res.events.unwrap_or_default();
    let mut splits_map: BTreeMap<Date, (f64, f64)> = BTreeMap::new();
    for s in events.splits.values() {
        let (Some(num), Some(den)) = (finite(s.numerator), finite(s.denominator)) else {
            continue;
        };
        if num > 0.0 && den > 0.0 {
            let day = local_date(s.date, off)?;
            splits_map.insert(day, (num, den));
        }
    }
    let mut divs_map: BTreeMap<Date, f64> = BTreeMap::new();
    for d in events.dividends.values() {
        if let Some(amt) = finite(d.amount) {
            if amt >= 0.0 {
                let day = local_date(d.date, off)?;
                divs_map.insert(day, amt);
            }
        }
    }

    Ok(ParsedDaily {
        meta,
        bars,
        splits: splits_map
            .into_iter()
            .map(|(d, (n, den))| (d, n, den))
            .collect(),
        dividends: divs_map.into_iter().collect(),
        drift,
    })
}

/// Cumulative split factor of all splits strictly after `day`.
fn cumulative_split_factor(day: Date, splits: &[(Date, f64, f64)]) -> f64 {
    let mut f = 1.0_f64;
    for &(split_day, num, den) in splits {
        if split_day > day {
            f *= num / den;
        }
    }
    f
}

/// Parses a Yahoo daily chart payload into raw (split-unadjusted) [`RawOhlcvBar`]s and
/// separate [`CorporateActionEvent`]s (Rule D3).
///
/// - Bars are unadjusted using all splits in the payload strictly after each bar's trade date
///   (`raw_price = yahoo_price * factor`, `raw_volume = yahoo_volume / factor`).
/// - Window filtering (`[start, end]`) runs **after** unadjustment so historical backfills
///   still incorporate later splits when the request fetched through today.
/// - Every [`CorporateActionEvent`] receives `known_at = captured_at` (never earlier) and
///   is excluded when `known_at > as_of`.
#[allow(clippy::too_many_arguments)]
pub fn parse_chart_daily(
    body: &[u8],
    symbol: &str,
    figi: Figi,
    start: Option<Date>,
    end: Option<Date>,
    as_of: Timestamp,
    captured_at: Timestamp,
    provider_id: ProviderId,
) -> Result<YahooChartOutput, ProviderError> {
    let parsed = parse_daily_raw(body, symbol)?;
    let mut raw_bars = Vec::with_capacity(parsed.bars.len());
    let mut reconstructed = false;

    for (day, bar) in &parsed.bars {
        if let Some(s) = start {
            if *day < s {
                continue;
            }
        }
        if let Some(e) = end {
            if *day > e {
                continue;
            }
        }
        let factor = cumulative_split_factor(*day, &parsed.splits);
        if (factor - 1.0).abs() > f64::EPSILON {
            reconstructed = true;
        }
        let close = bar.close * factor;
        let open = bar.open.map_or(close, |v| v * factor);
        let high = bar
            .high
            .map_or(close.max(open), |v| v * factor)
            .max(open)
            .max(close);
        let low = bar
            .low
            .map_or(close.min(open), |v| v * factor)
            .min(open)
            .min(close);
        let volume = bar.volume.map_or(0.0, |v| (v / factor).max(0.0));
        if !(open.is_finite()
            && high.is_finite()
            && low.is_finite()
            && close.is_finite()
            && volume.is_finite())
        {
            return Err(ProviderError::parse(
                PROVIDER,
                "non-finite OHLCV after split unadjustment",
            ));
        }
        raw_bars.push(RawOhlcvBar {
            timestamp_ns: date_to_ns(*day)?,
            open,
            high,
            low,
            close,
            volume,
        });
    }

    let currency = parsed
        .meta
        .currency
        .as_deref()
        .and_then(|c| CurrencyCode::parse(c).ok())
        .or_else(|| CurrencyCode::parse("USD").ok())
        .ok_or_else(|| ProviderError::parse(PROVIDER, "invalid currency code"))?;

    let mut corporate_actions = Vec::new();
    // Point-in-time: Yahoo publishes no announcement timestamp, so `known_at = captured_at`,
    // never earlier. Exclude actions not yet knowable at `as_of`.
    if captured_at <= as_of {
        for &(ex_date, num, den) in &parsed.splits {
            if let Some(s) = start {
                if ex_date < s {
                    continue;
                }
            }
            if let Some(e) = end {
                if ex_date > e {
                    continue;
                }
            }
            let ratio = num / den;
            let kind = if ratio >= 1.0 {
                CorporateActionKind::Split
            } else {
                CorporateActionKind::ReverseSplit
            };
            corporate_actions.push(CorporateActionEvent {
                figi: figi.clone(),
                kind,
                ex_date,
                record_date: None,
                pay_date: None,
                known_at: captured_at,
                ratio_numerator: num,
                ratio_denominator: den,
                cash_amount: None,
                currency: currency.clone(),
                source_provider: provider_id.clone(),
            });
        }
        for &(ex_date, adj_amount) in &parsed.dividends {
            if let Some(s) = start {
                if ex_date < s {
                    continue;
                }
            }
            if let Some(e) = end {
                if ex_date > e {
                    continue;
                }
            }
            let factor = cumulative_split_factor(ex_date, &parsed.splits);
            corporate_actions.push(CorporateActionEvent {
                figi: figi.clone(),
                kind: CorporateActionKind::Dividend,
                ex_date,
                record_date: None,
                pay_date: None,
                known_at: captured_at,
                ratio_numerator: 1.0,
                ratio_denominator: 1.0,
                cash_amount: Some(adj_amount * factor),
                currency: currency.clone(),
                source_provider: provider_id.clone(),
            });
        }
    }

    Ok(YahooChartOutput {
        figi,
        bars: raw_bars,
        corporate_actions,
        meta: parsed.meta,
        price_basis: if reconstructed {
            PriceBasis::ReconstructedFromSplits
        } else {
            PriceBasis::UnmodifiedNoSplits
        },
        drift: parsed.drift,
        captured_at,
        freshness: FreshnessBadge::DelayedEod,
    })
}

/// Parses an intraday Yahoo chart payload (`1m`..`90m`, `60m`) into UTC-stamped bars.
pub fn parse_chart_intraday(
    body: &[u8],
    symbol: &str,
    captured_at: Timestamp,
) -> Result<YahooIntradayOutput, ProviderError> {
    let res = unwrap_chart_result(body, symbol)?;
    let meta = parse_meta(res.meta, symbol)?;
    let timestamps = res.timestamp.unwrap_or_default();

    let quote_cols = res
        .indicators
        .and_then(|ind| ind.quote)
        .and_then(|mut list| list.drain(..).next());
    if !timestamps.is_empty() && quote_cols.is_none() {
        return Err(ProviderError::parse(
            PROVIDER,
            "yahoo intraday schema drift: timestamps present but indicators.quote missing",
        ));
    }
    let q = quote_cols.unwrap_or_default();

    let mut by_ts: BTreeMap<i64, RawOhlcvBar> = BTreeMap::new();
    let mut drift = DriftReport {
        total_rows: timestamps.len(),
        null_close_rows: 0,
        partial_null_ohlc_rows: 0,
        missing_adjclose: true,
    };

    for (i, &ts) in timestamps.iter().enumerate() {
        let Some(close) = finite(q.close.get(i).copied().flatten()) else {
            drift.null_close_rows += 1;
            continue;
        };
        let open_opt = finite(q.open.get(i).copied().flatten());
        let high_opt = finite(q.high.get(i).copied().flatten());
        let low_opt = finite(q.low.get(i).copied().flatten());
        if open_opt.is_none() || high_opt.is_none() || low_opt.is_none() {
            drift.partial_null_ohlc_rows += 1;
        }
        let open = open_opt.unwrap_or(close);
        let high = high_opt.unwrap_or(close.max(open)).max(open).max(close);
        let low = low_opt.unwrap_or(close.min(open)).min(open).min(close);
        let volume = finite(q.volume.get(i).copied().flatten())
            .unwrap_or(0.0)
            .max(0.0);
        let timestamp_ns = ts
            .checked_mul(1_000_000_000)
            .ok_or_else(|| ProviderError::parse(PROVIDER, "intraday timestamp overflow"))?;
        by_ts.insert(
            ts,
            RawOhlcvBar {
                timestamp_ns,
                open,
                high,
                low,
                close,
                volume,
            },
        );
    }

    if !timestamps.is_empty() && by_ts.is_empty() {
        return Err(ProviderError::parse(
            PROVIDER,
            "yahoo intraday schema drift: all close values returned null",
        ));
    }

    Ok(YahooIntradayOutput {
        symbol: meta.symbol.clone(),
        bars: by_ts.into_values().collect(),
        meta,
        drift,
        captured_at,
        freshness: FreshnessBadge::DelayedShort,
    })
}

/// Parses a latest quote from a recent Yahoo chart payload (`range=5d` or `range=1d`).
pub fn parse_quote(
    body: &[u8],
    symbol: &str,
    captured_at: Timestamp,
) -> Result<YahooQuote, ProviderError> {
    let parsed = parse_daily_raw(body, symbol)?;
    let meta = parsed.meta;
    let last_bar = parsed.bars.iter().next_back();
    let price = meta
        .regular_market_price
        .or_else(|| last_bar.map(|(_, b)| b.close))
        .ok_or_else(|| {
            ProviderError::parse(PROVIDER, format!("{symbol}: no price in meta or bars"))
        })?;
    let day = meta
        .regular_market_date
        .or_else(|| last_bar.map(|(&d, _)| d));
    let prior_close =
        day.and_then(|today| parsed.bars.range(..today).next_back().map(|(_, b)| b.close));
    let prev_close = prior_close.or(meta.prev_close);
    let change_pct = prev_close
        .filter(|&p| p != 0.0 && p.is_finite())
        .map(|p| (price / p - 1.0) * 100.0);

    Ok(YahooQuote {
        symbol: meta.symbol,
        price,
        prev_close,
        change_pct,
        date: day,
        price_time: meta.regular_market_time,
        currency: meta.currency,
        name: meta.name,
        exchange: meta.exchange,
        instrument_type: meta.instrument_type,
        known_at: captured_at,
        freshness: FreshnessBadge::DelayedShort,
    })
}

/// Parses `/v1/finance/search` JSON into [`YahooSearchHit`]s.
pub fn parse_search(body: &[u8]) -> Result<Vec<YahooSearchHit>, ProviderError> {
    let env: SearchEnvelope =
        sonic_rs::from_slice(body).map_err(|e| json_error("yahoo search", &e))?;
    Ok(env
        .quotes
        .into_iter()
        .filter_map(|q| {
            let symbol = q.symbol?.trim().to_owned();
            if symbol.is_empty() {
                return None;
            }
            let short_name = q.shortname.or_else(|| q.longname.clone());
            Some(YahooSearchHit {
                symbol,
                short_name,
                long_name: q.longname,
                exchange: q.exchange,
                exchange_name: q.exch_disp,
                quote_type: q.quote_type,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn local_date_handles_dst_midnight_shift() {
        // 2025-06-15T23:00:00Z with gmtoffset=0 (London summer midnight seen in GMT): shifts to 2025-06-16.
        assert_eq!(
            local_date(1_750_028_400, 0).unwrap(),
            Date::new(2025, 6, 16).unwrap()
        );
        // 2025-06-16T04:00:00Z with gmtoffset=-18000 (NY EDT midnight seen in EST): shifts to 2025-06-16.
        assert_eq!(
            local_date(1_750_046_400, -18_000).unwrap(),
            Date::new(2025, 6, 16).unwrap()
        );
        // 2025-06-16T00:00:00Z with gmtoffset=+32400 (Tokyo 09:00): stays 2025-06-16.
        assert_eq!(
            local_date(1_750_032_000, 32_400).unwrap(),
            Date::new(2025, 6, 16).unwrap()
        );
    }
}
