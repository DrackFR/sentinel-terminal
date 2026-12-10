//! Yahoo Finance JSON parsers (SIMD via `sonic-rs`), split unadjustment, and schema-drift guards.
//!
//! Ported from PersonalBB `yahoo.py`:
//! - `parse_chart_daily`: daily OHLCV bars, dividends, splits, meta, and schema-drift report.
//!   Yahoo's `close` is split-adjusted and `adjclose` is split+dividend adjusted (`adjclose` is
//!   deliberately ignored for raw bars per Rule D3). Pre-split OHLC and dividend amounts are
//!   reconstructed back to as-traded raw prices using `events.splits` (`raw = adj * factor`,
//!   `raw_vol = vol / factor`) where `factor` is the product of all split ratios strictly after
//!   the bar's trade date. Storage keeps the first bar captured per date, so the parser refuses
//!   rather than guesses: a split whose prices show history not yet re-scaled (or a recent one
//!   it cannot verify), a null OHLCV field inside the requested range, an absent volume
//!   column, or a range reaching the capture-day session all fail the parse.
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
    /// Kept rows where `open`, `high`, or `low` was null. [`parse_chart_daily`] refuses such a
    /// row inside the requested range; only [`parse_quote`] reads past it.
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
    /// Synthesized from `meta` for a live session whose row Yahoo lists with null OHLC.
    /// Never stored: [`parse_chart_daily`] skips it.
    from_meta: bool,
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
                from_meta: false,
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
                        from_meta: true,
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

/// Calendar days before the capture day within which a split whose continuity check is
/// inconclusive blocks storage (about five sessions plus a holiday). Yahoo re-scales history
/// around an ex-date with some lag, so a fresh split is trusted only when the prices prove it.
const RECENT_SPLIT_DAYS: i64 = 8;

/// The exchange-local date of `captured_at`, from Yahoo's `meta.gmtoffset` (no DST nudge: the
/// offset is today's, which is exactly the day being computed).
fn capture_local_date(captured_at: Timestamp, gmtoffset_secs: i64) -> Result<Date, ProviderError> {
    let secs = captured_at
        .as_second()
        .checked_add(gmtoffset_secs)
        .ok_or_else(|| ProviderError::parse(PROVIDER, "capture timestamp overflow"))?;
    Ok(Timestamp::from_second(secs)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid capture timestamp"))?
        .to_zoned_datetime(TimeZone::UTC)
        .date())
}

/// Whether Yahoo's prices around a split ex-date are already on the post-split scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SplitScale {
    /// The last close before the ex-date runs on into the ex-date prices: history adjusted.
    Adjusted,
    /// At least one valid ex-date price (open and/or close) shows the ratio jump, whatever the
    /// other price looks like: refused at any age.
    Unadjusted,
    /// No evidence (a missing bar or no usable price), or no price matching the ratio while
    /// not every price looks adjusted: refused only while recent.
    Inconclusive,
}

/// Compares, on Yahoo's scale, the last close before `ex_date` with the open and close of the
/// first session on or after it. Unadjusted history shows a jump of about `ratio`
/// (`num / den`); adjusted history shows about 1. A price counts toward one side only when its
/// log-distance to that side is within a quarter of `|ln ratio|` and smaller than to the other.
/// `Unadjusted` needs only one price matching the ratio, at any ratio, even when the other
/// price looks adjusted: for small ratios an intraday move of a few percent can make one price
/// of unadjusted history look continuous. A small-ratio split (11:10) on adjusted history with
/// an ex-date move of about the ratio therefore also reads `Unadjusted`: it stays refused
/// (blocking, never wrong data).
fn split_scale(bars: &BTreeMap<Date, SplitAdjBar>, ex_date: Date, ratio: f64) -> SplitScale {
    let ln_ratio = ratio.ln();
    if !ln_ratio.is_finite() {
        return SplitScale::Inconclusive;
    }
    if ln_ratio.abs() < 1e-9 {
        // A 1:1 split scales nothing.
        return SplitScale::Adjusted;
    }
    let (Some((_, before)), Some((_, on))) = (
        bars.range(..ex_date).next_back(),
        bars.range(ex_date..).next(),
    ) else {
        return SplitScale::Inconclusive;
    };
    if !(before.close.is_finite() && before.close > 0.0) {
        return SplitScale::Inconclusive;
    }
    let margin = ln_ratio.abs() / 4.0;
    let mut seen = false;
    let mut any_match = false;
    let mut all_adjusted = true;
    for price in [on.open, Some(on.close)].into_iter().flatten() {
        if !(price.is_finite() && price > 0.0) {
            continue;
        }
        seen = true;
        let jump = (before.close / price).ln();
        let to_one = jump.abs();
        let to_ratio = (jump - ln_ratio).abs();
        if to_ratio <= margin && to_ratio < to_one {
            any_match = true;
        }
        if !(to_one <= margin && to_one < to_ratio) {
            all_adjusted = false;
        }
    }
    // Wrong prices are worse than refused ones: "not re-scaled" (refused at any age) holds
    // whenever some price shows the ratio jump, even if the other looks adjusted. Only absent
    // or non-matching evidence is inconclusive and ages out after the recency window.
    if any_match {
        return SplitScale::Unadjusted;
    }
    if seen && all_adjusted {
        SplitScale::Adjusted
    } else {
        SplitScale::Inconclusive
    }
}

/// Refuses a response whose history is not yet on the scale its `events.splits` implies.
///
/// Unadjustment multiplies every bar before an ex-date by the split ratio, which is right only
/// when Yahoo already re-scaled that history. Around an ex-date Yahoo can list the split before
/// re-scaling (or the reverse), and storage keeps the first bar captured per date, so a wrong
/// scale would stick. Each split is therefore checked for price continuity: a jump matching the
/// ratio (on either ex-date price) fails the parse at any age, and an inconclusive check fails it
/// while the ex-date is within
/// [`RECENT_SPLIT_DAYS`] of the capture day. A later sync retries.
///
/// Not detectable in-band: a response that silently omits the `events` block (or one split in
/// it) while history is already re-scaled. Its pre-split bars then look like ordinary prices.
fn check_split_scale(parsed: &ParsedDaily, capture_day: Date) -> Result<(), ProviderError> {
    let recent_floor = capture_day
        .checked_sub(jiff::Span::new().days(RECENT_SPLIT_DAYS))
        .unwrap_or(capture_day);
    for &(ex_date, num, den) in &parsed.splits {
        match split_scale(&parsed.bars, ex_date, num / den) {
            SplitScale::Adjusted => {}
            SplitScale::Unadjusted => {
                return Err(ProviderError::parse(
                    PROVIDER,
                    format!(
                        "yahoo split {num}:{den} on {ex_date} is listed but history is not \
                         re-scaled yet; nothing stored"
                    ),
                ));
            }
            SplitScale::Inconclusive if ex_date >= recent_floor => {
                return Err(ProviderError::parse(
                    PROVIDER,
                    format!(
                        "yahoo split {num}:{den} on {ex_date} is too recent to verify the \
                         price scale; nothing stored"
                    ),
                ));
            }
            SplitScale::Inconclusive => {}
        }
    }
    Ok(())
}

/// Parses a Yahoo daily chart payload into raw (split-unadjusted) [`RawOhlcvBar`]s and
/// separate [`CorporateActionEvent`]s (Rule D3).
///
/// - Bars are unadjusted using all splits in the payload strictly after each bar's trade date
///   (`raw_price = yahoo_price * factor`, `raw_volume = yahoo_volume / factor`), after
///   [`check_split_scale`] confirmed Yahoo's history is on the post-split scale.
/// - Window filtering (`[start, end]`) runs **after** unadjustment so historical backfills
///   still incorporate later splits when the request fetched through today.
/// - Only completed sessions are returned: `end` must be before the exchange-local capture
///   day, bars on or after it are dropped, and the live-session row synthesized from `meta`
///   is never returned.
/// - Nothing is filled: a returned bar with a null open, high, low or volume fails the parse
///   (as does a volume column that is absent or all null), so no guessed value is stored.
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
    let capture_day = capture_local_date(captured_at, parsed.meta.gmtoffset_secs)?;
    if let Some(e) = end {
        if e >= capture_day {
            return Err(ProviderError::parse(
                PROVIDER,
                format!(
                    "requested range ends {e}, not before the capture-day session \
                     {capture_day}; a forming bar is never stored"
                ),
            ));
        }
    }
    check_split_scale(&parsed, capture_day)?;

    // The bars to return: completed sessions inside `[start, end]`, never the meta row.
    let kept: Vec<(Date, SplitAdjBar)> = parsed
        .bars
        .iter()
        .filter(|(day, bar)| {
            !bar.from_meta
                && **day < capture_day
                && start.is_none_or(|s| **day >= s)
                && end.is_none_or(|e| **day <= e)
        })
        .map(|(day, bar)| (*day, *bar))
        .collect();
    if !kept.is_empty() && kept.iter().all(|(_, bar)| bar.volume.is_none()) {
        return Err(ProviderError::parse(
            PROVIDER,
            "yahoo schema drift: volume column absent or all null",
        ));
    }

    let mut raw_bars = Vec::with_capacity(kept.len());
    let mut reconstructed = false;

    for (day, bar) in &kept {
        let (Some(open), Some(high), Some(low), Some(volume)) =
            (bar.open, bar.high, bar.low, bar.volume)
        else {
            return Err(ProviderError::parse(
                PROVIDER,
                format!("yahoo schema drift: null open/high/low/volume on {day}; nothing stored"),
            ));
        };
        let factor = cumulative_split_factor(*day, &parsed.splits);
        if (factor - 1.0).abs() > f64::EPSILON {
            reconstructed = true;
        }
        let close = bar.close * factor;
        let open = open * factor;
        let high = (high * factor).max(open).max(close);
        let low = (low * factor).min(open).min(close);
        let volume = (volume / factor).max(0.0);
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

// ------------------------------------------------------------------ Batch quote (`/v7`)

/// One row of the batched `/v7/finance/quote` endpoint (WEI, SPEC-0021 A2). Every value
/// is as Yahoo published it; `known_at` is the capture time (Rule D3).
#[derive(Debug, Clone, PartialEq)]
pub struct YahooBatchQuote {
    pub symbol: String,
    pub price: f64,
    /// `regularMarketTime`.
    pub price_time: Option<Timestamp>,
    /// Exchange-local session date of `price_time` (from `gmtOffSetMilliseconds`).
    pub session_date: Option<Date>,
    pub prev_close: Option<f64>,
    pub open: Option<f64>,
    pub day_high: Option<f64>,
    pub day_low: Option<f64>,
    /// `exchangeDataDelayedBy`, minutes.
    pub delay_minutes: Option<u32>,
    pub timezone: Option<String>,
    /// `fiftyTwoWeekHigh`.
    pub year_high: Option<f64>,
    /// `fiftyTwoWeekLow`.
    pub year_low: Option<f64>,
    /// `currency`.
    pub currency: Option<String>,
    /// `shortName`, else `longName`.
    pub name: Option<String>,
    /// `regularMarketVolume`.
    pub volume: Option<f64>,
    /// `marketCap`.
    pub market_cap: Option<f64>,
    pub known_at: Timestamp,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuoteEnvelope {
    quote_response: Option<QuoteResponseBody>,
}

#[derive(Deserialize)]
struct QuoteResponseBody {
    #[serde(default)]
    result: Option<Vec<WireBatchQuote>>,
    error: Option<ChartError>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireBatchQuote {
    symbol: Option<String>,
    regular_market_price: Option<f64>,
    regular_market_time: Option<i64>,
    regular_market_previous_close: Option<f64>,
    regular_market_open: Option<f64>,
    regular_market_day_high: Option<f64>,
    regular_market_day_low: Option<f64>,
    exchange_data_delayed_by: Option<i64>,
    fifty_two_week_high: Option<f64>,
    fifty_two_week_low: Option<f64>,
    currency: Option<String>,
    exchange_timezone_name: Option<String>,
    gmt_off_set_milliseconds: Option<i64>,
    short_name: Option<String>,
    long_name: Option<String>,
    regular_market_volume: Option<f64>,
    market_cap: Option<f64>,
}

/// Parses a `/v7/finance/quote` payload. A row without a symbol or a finite price is
/// skipped (Yahoo omits unknown symbols); an error object or a missing body fails.
pub fn parse_quote_batch(
    body: &[u8],
    captured_at: Timestamp,
) -> Result<Vec<YahooBatchQuote>, ProviderError> {
    let env: QuoteEnvelope =
        sonic_rs::from_slice(body).map_err(|e| json_error("yahoo quote", &e))?;
    let resp = env
        .quote_response
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing `quoteResponse` object"))?;
    if let Some(err) = resp.error {
        let detail = err
            .description
            .or(err.code)
            .unwrap_or_else(|| "unknown yahoo quote error".to_owned());
        let clipped: String = detail.chars().take(200).collect();
        return Err(ProviderError::parse(PROVIDER, clipped));
    }
    let mut out = Vec::new();
    for q in resp.result.unwrap_or_default() {
        let (Some(symbol), Some(price)) = (q.symbol, finite(q.regular_market_price)) else {
            continue;
        };
        let price_time = match q.regular_market_time {
            Some(t) => Some(
                Timestamp::from_second(t)
                    .map_err(|_| ProviderError::parse(PROVIDER, "bad regularMarketTime"))?,
            ),
            None => None,
        };
        let session_date = match q.regular_market_time {
            Some(t) => Some(local_date(
                t,
                q.gmt_off_set_milliseconds.unwrap_or(0) / 1_000,
            )?),
            None => None,
        };
        out.push(YahooBatchQuote {
            symbol,
            price,
            price_time,
            session_date,
            prev_close: finite(q.regular_market_previous_close),
            open: finite(q.regular_market_open),
            day_high: finite(q.regular_market_day_high),
            day_low: finite(q.regular_market_day_low),
            delay_minutes: q
                .exchange_data_delayed_by
                .and_then(|m| u32::try_from(m).ok()),
            timezone: q.exchange_timezone_name,
            year_high: finite(q.fifty_two_week_high),
            year_low: finite(q.fifty_two_week_low),
            currency: q.currency,
            name: q.short_name.or(q.long_name),
            volume: finite(q.regular_market_volume),
            market_cap: finite(q.market_cap),
            known_at: captured_at,
        });
    }
    Ok(out)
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

    // ---------------------------------------------------------- parse_chart_daily refusals

    #[derive(Clone, Copy)]
    struct Row {
        day: Date,
        open: Option<f64>,
        high: Option<f64>,
        low: Option<f64>,
        close: Option<f64>,
        volume: Option<f64>,
    }

    /// A complete row on Yahoo's scale: open = close - 0.1, high/low = close +/- 0.5.
    fn row(day: Date, close: f64) -> Row {
        Row {
            day,
            open: Some(close - 0.1),
            high: Some(close + 0.5),
            low: Some(close - 0.5),
            close: Some(close),
            volume: Some(1_000.0),
        }
    }

    fn day(m: i8, d: i8) -> Date {
        Date::new(2025, m, d).unwrap()
    }

    fn num(v: Option<f64>) -> String {
        v.map_or_else(|| "null".to_owned(), |x| x.to_string())
    }

    fn col(rows: &[Row], f: impl Fn(&Row) -> Option<f64>) -> String {
        rows.iter().map(|r| num(f(r))).collect::<Vec<_>>().join(",")
    }

    /// A synthetic chart at gmtoffset 0, rows stamped 14:00Z. `meta_extra` is spliced into
    /// `meta` (leading comma included); `volume_col = false` omits the volume column.
    fn chart(
        rows: &[Row],
        splits: &[(Date, f64, f64)],
        meta_extra: &str,
        volume_col: bool,
    ) -> String {
        let at = |d: Date| {
            d.to_zoned_datetime(TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
                + 14 * 3_600
        };
        let timestamps = rows
            .iter()
            .map(|r| at(r.day).to_string())
            .collect::<Vec<_>>()
            .join(",");
        let splits = splits
            .iter()
            .map(|(d, n, den)| {
                let t = at(*d);
                format!(r#""{t}": {{ "date": {t}, "numerator": {n}, "denominator": {den} }}"#)
            })
            .collect::<Vec<_>>()
            .join(",");
        let volume = if volume_col {
            format!(r#", "volume": [{}]"#, col(rows, |r| r.volume))
        } else {
            String::new()
        };
        format!(
            r#"{{ "chart": {{ "result": [{{
                "meta": {{ "currency": "USD", "symbol": "SYN", "gmtoffset": 0 {meta_extra} }},
                "timestamp": [{timestamps}],
                "indicators": {{ "quote": [{{
                    "open": [{}], "high": [{}], "low": [{}], "close": [{}] {volume}
                }}] }},
                "events": {{ "splits": {{ {splits} }} }}
            }}], "error": null }} }}"#,
            col(rows, |r| r.open),
            col(rows, |r| r.high),
            col(rows, |r| r.low),
            col(rows, |r| r.close),
        )
    }

    fn run(
        body: &str,
        start: Option<Date>,
        end: Option<Date>,
        captured: &str,
    ) -> Result<YahooChartOutput, ProviderError> {
        let captured_at: Timestamp = captured.parse().unwrap();
        parse_chart_daily(
            body.as_bytes(),
            "SYN",
            Figi::parse("BBG000B9XRY4").unwrap(),
            start,
            end,
            captured_at,
            captured_at,
            ProviderId::new("yahoo").unwrap(),
        )
    }

    fn assert_refused(res: Result<YahooChartOutput, ProviderError>, needle: &str) {
        match res {
            Err(ProviderError::Parse { reason, .. }) => {
                assert!(reason.contains(needle), "{reason:?} lacks {needle:?}");
            }
            other => panic!("expected a parse refusal containing {needle:?}, got {other:?}"),
        }
    }

    const CAPTURE: &str = "2025-03-20T18:00:00Z";

    #[test]
    fn split_listed_before_history_is_rescaled_is_refused() {
        // 4:1 on 03-17, but Yahoo still shows the pre-split bars at the old scale (~100).
        let rows = [
            row(day(3, 13), 99.0),
            row(day(3, 14), 100.0),
            row(day(3, 17), 25.0),
            row(day(3, 18), 25.5),
        ];
        let body = chart(&rows, &[(day(3, 17), 4.0, 1.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE),
            "not re-scaled",
        );
        // Same verdict for an old split: the jump proves the scale wrong at any age.
        assert_refused(
            run(
                &body,
                Some(day(3, 13)),
                Some(day(5, 30)),
                "2025-06-02T18:00:00Z",
            ),
            "not re-scaled",
        );
    }

    #[test]
    fn rescaled_split_yields_as_traded_prices() {
        let rows = [
            row(day(3, 13), 24.75),
            row(day(3, 14), 25.0),
            row(day(3, 17), 25.2),
            row(day(3, 18), 25.5),
        ];
        let body = chart(&rows, &[(day(3, 17), 4.0, 1.0)], "", true);
        let out = run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE).unwrap();
        assert_eq!(out.price_basis, PriceBasis::ReconstructedFromSplits);
        let closes: Vec<f64> = out.bars.iter().map(|b| b.close).collect();
        assert_eq!(closes, vec![99.0, 100.0, 25.2, 25.5]);
        assert!((out.bars[1].open - 99.6).abs() < 1e-9);
        assert!((out.bars[1].volume - 250.0).abs() < 1e-9);
        assert!((out.bars[2].volume - 1_000.0).abs() < 1e-9);
    }

    #[test]
    fn reverse_split_is_checked_both_ways() {
        // 1:10 reverse split on 03-17. Re-scaled: pre-split bars near 15 on Yahoo's scale.
        let adjusted = [
            row(day(3, 13), 14.0),
            row(day(3, 14), 14.5),
            row(day(3, 17), 15.0),
        ];
        let body = chart(&adjusted, &[(day(3, 17), 1.0, 10.0)], "", true);
        let out = run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE).unwrap();
        assert!((out.bars[1].close - 1.45).abs() < 1e-9);
        assert!((out.bars[1].volume - 10_000.0).abs() < 1e-6);
        assert!((out.bars[2].close - 15.0).abs() < 1e-9);
        // Not re-scaled: pre-split bars still near 1.45.
        let unadjusted = [
            row(day(3, 13), 1.4),
            row(day(3, 14), 1.45),
            row(day(3, 17), 15.0),
        ];
        let body = chart(&unadjusted, &[(day(3, 17), 1.0, 10.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE),
            "not re-scaled",
        );
    }

    #[test]
    fn small_ratio_split_with_an_ex_date_move_near_the_ratio_stays_refused() {
        // 11:10 bonus issue on 03-17; history IS re-scaled and the stock fell 9% that day,
        // about the ratio. That is indistinguishable from unadjusted history, so it is refused
        // at any age: blocking, never wrong data. Unblocking needs an independent cross-check
        // (out of scope).
        let rows = [
            row(day(3, 13), 99.0),
            row(day(3, 14), 100.0),
            row(day(3, 17), 91.0),
            row(day(3, 18), 91.5),
        ];
        let body = chart(&rows, &[(day(3, 17), 11.0, 10.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE),
            "not re-scaled",
        );
        assert_refused(
            run(
                &body,
                Some(day(3, 13)),
                Some(day(5, 30)),
                "2025-06-02T18:00:00Z",
            ),
            "not re-scaled",
        );
    }

    #[test]
    fn small_ratio_split_on_unadjusted_history_is_refused_at_any_age() {
        // 11:10 on 03-17 with history still on the old scale: storing it would multiply the
        // pre-split bars by 1.1 forever, so it is never stored.
        let rows = [
            row(day(3, 13), 109.0),
            row(day(3, 14), 110.0),
            row(day(3, 17), 100.0),
            row(day(3, 18), 100.5),
        ];
        let body = chart(&rows, &[(day(3, 17), 11.0, 10.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE),
            "not re-scaled",
        );
        assert_refused(
            run(
                &body,
                Some(day(3, 13)),
                Some(day(5, 30)),
                "2025-06-02T18:00:00Z",
            ),
            "not re-scaled",
        );
    }

    #[test]
    fn unadjusted_split_with_only_the_open_matching_is_refused_at_any_age() {
        // 2:1 on 03-17, history on the old scale: the open halves (100 -> 50) but the close
        // then fell a further 24% (38), which matches neither side.
        let mut ex = row(day(3, 17), 38.0);
        ex.open = Some(50.0);
        let rows = [
            row(day(3, 13), 99.0),
            row(day(3, 14), 100.0),
            ex,
            row(day(3, 18), 38.5),
        ];
        let body = chart(&rows, &[(day(3, 17), 2.0, 1.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE),
            "not re-scaled",
        );
        assert_refused(
            run(
                &body,
                Some(day(3, 13)),
                Some(day(5, 30)),
                "2025-06-02T18:00:00Z",
            ),
            "not re-scaled",
        );
    }

    #[test]
    fn unadjusted_split_with_a_null_ex_date_open_is_refused_at_any_age() {
        // 2:1 on 03-17, history on the old scale, ex-date open missing, close halved.
        let mut ex = row(day(3, 17), 50.0);
        ex.open = None;
        let rows = [
            row(day(3, 13), 99.0),
            row(day(3, 14), 100.0),
            ex,
            row(day(3, 18), 50.5),
        ];
        let body = chart(&rows, &[(day(3, 17), 2.0, 1.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE),
            "not re-scaled",
        );
        assert_refused(
            run(
                &body,
                Some(day(3, 13)),
                Some(day(5, 30)),
                "2025-06-02T18:00:00Z",
            ),
            "not re-scaled",
        );
    }

    #[test]
    fn mixed_ex_date_evidence_is_refused_at_any_age() {
        // 2:1 on 03-17: the open looks adjusted (continuous with 100) while the close halved.
        let mut ex = row(day(3, 17), 50.0);
        ex.open = Some(99.5);
        let rows = [
            row(day(3, 13), 99.0),
            row(day(3, 14), 100.0),
            ex,
            row(day(3, 18), 50.5),
        ];
        let body = chart(&rows, &[(day(3, 17), 2.0, 1.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 13)), Some(day(3, 19)), CAPTURE),
            "not re-scaled",
        );
        assert_refused(
            run(
                &body,
                Some(day(3, 13)),
                Some(day(5, 30)),
                "2025-06-02T18:00:00Z",
            ),
            "not re-scaled",
        );
    }

    #[test]
    fn small_ratio_split_with_one_price_drifted_is_refused_at_any_age() {
        // Unadjusted 21:20 history: prior close 105, ex-date open 100 matches the jump while
        // the close drifted back to 104 (looks adjusted). Storing would scale pre-split bars
        // by 1.05 forever, so it is refused even long after the ex-date.
        let mut ex = row(day(3, 17), 104.0);
        ex.open = Some(100.0);
        let rows = [
            row(day(3, 13), 104.0),
            row(day(3, 14), 105.0),
            ex,
            row(day(3, 18), 104.5),
        ];
        let body = chart(&rows, &[(day(3, 17), 21.0, 20.0)], "", true);
        assert_refused(
            run(
                &body,
                Some(day(3, 13)),
                Some(day(5, 30)),
                "2025-06-02T18:00:00Z",
            ),
            "not re-scaled",
        );
    }

    #[test]
    fn split_on_the_first_bar_cannot_be_verified_while_recent() {
        // No session before the ex-date in the response: the continuity check is inconclusive.
        let rows = [row(day(3, 17), 25.2), row(day(3, 18), 25.5)];
        let body = chart(&rows, &[(day(3, 17), 4.0, 1.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 17)), Some(day(3, 19)), CAPTURE),
            "too recent",
        );
        // Long after the ex-date the split is trusted (no bar before it is scaled anyway).
        let out = run(
            &body,
            Some(day(3, 17)),
            Some(day(5, 30)),
            "2025-06-02T18:00:00Z",
        )
        .unwrap();
        let closes: Vec<f64> = out.bars.iter().map(|b| b.close).collect();
        assert_eq!(closes, vec![25.2, 25.5]);
    }

    #[test]
    fn split_listed_ahead_of_its_ex_session_is_refused() {
        // Yahoo lists tomorrow's split while today's history is on the old scale.
        let rows = [row(day(3, 18), 100.0), row(day(3, 19), 101.0)];
        let body = chart(&rows, &[(day(3, 21), 4.0, 1.0)], "", true);
        assert_refused(
            run(&body, Some(day(3, 18)), Some(day(3, 19)), CAPTURE),
            "too recent",
        );
    }

    #[test]
    fn missing_or_all_null_volume_column_is_drift() {
        let rows = [row(day(3, 17), 25.0), row(day(3, 18), 25.5)];
        let body = chart(&rows, &[], "", false);
        assert_refused(
            run(&body, Some(day(3, 17)), Some(day(3, 19)), CAPTURE),
            "volume column",
        );
        let mut nulls = rows;
        for r in &mut nulls {
            r.volume = None;
        }
        let body = chart(&nulls, &[], "", true);
        assert_refused(
            run(&body, Some(day(3, 17)), Some(day(3, 19)), CAPTURE),
            "volume column",
        );
    }

    #[test]
    fn one_null_field_inside_the_range_is_refused_not_filled() {
        let mut rows = [row(day(3, 17), 25.0), row(day(3, 18), 25.5)];
        rows[1].open = None;
        let body = chart(&rows, &[], "", true);
        assert_refused(
            run(&body, Some(day(3, 17)), Some(day(3, 19)), CAPTURE),
            "null open/high/low/volume on 2025-03-18",
        );
        let mut rows = [row(day(3, 17), 25.0), row(day(3, 18), 25.5)];
        rows[0].volume = None;
        let body = chart(&rows, &[], "", true);
        assert_refused(
            run(&body, Some(day(3, 17)), Some(day(3, 19)), CAPTURE),
            "null open/high/low/volume on 2025-03-17",
        );
        // Outside the requested range the gap is never stored, so it does not block.
        let out = run(&body, Some(day(3, 18)), Some(day(3, 19)), CAPTURE).unwrap();
        assert_eq!(out.bars.len(), 1);
    }

    #[test]
    fn live_session_row_from_meta_is_read_but_never_returned() {
        // Today's (03-20) live row has null OHLC; meta carries the live price.
        let mut live = row(day(3, 20), 0.0);
        live.open = Some(25.6);
        live.high = None;
        live.low = None;
        live.close = None;
        live.volume = None;
        let rows = [row(day(3, 18), 25.0), row(day(3, 19), 25.5), live];
        let at = day(3, 20)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second()
            + 16 * 3_600;
        let meta = format!(
            r#", "regularMarketTime": {at}, "regularMarketPrice": 26.0,
                "regularMarketDayHigh": 26.2, "regularMarketDayLow": 25.4"#
        );
        let body = chart(&rows, &[], &meta, true);
        // The quote path still fills the live row from meta.
        let quote = parse_quote(body.as_bytes(), "SYN", CAPTURE.parse().unwrap()).unwrap();
        assert!((quote.price - 26.0).abs() < 1e-9);
        assert_eq!(quote.date, Some(day(3, 20)));
        // The stored path returns completed sessions only, with no end and with end = yesterday.
        for end in [None, Some(day(3, 19))] {
            let out = run(&body, Some(day(3, 18)), end, CAPTURE).unwrap();
            let days: Vec<i64> = out.bars.iter().map(|b| b.timestamp_ns).collect();
            assert_eq!(
                days,
                vec![
                    date_to_ns(day(3, 18)).unwrap(),
                    date_to_ns(day(3, 19)).unwrap()
                ]
            );
        }
    }

    #[test]
    fn a_range_reaching_the_capture_day_is_refused() {
        let rows = [row(day(3, 18), 25.0), row(day(3, 19), 25.5)];
        let body = chart(&rows, &[], "", true);
        assert_refused(
            run(&body, Some(day(3, 18)), Some(day(3, 20)), CAPTURE),
            "forming bar",
        );
        assert!(run(&body, Some(day(3, 18)), Some(day(3, 19)), CAPTURE).is_ok());
    }

    #[test]
    fn quote_batch_parses_rows_skips_unknown_and_stamps_capture_time() {
        let captured = Timestamp::from_second(1_765_300_000).unwrap();
        let body = br#"{"quoteResponse":{"result":[
            {"symbol":"^GSPC","regularMarketPrice":6900.5,"regularMarketTime":1765296000,
             "regularMarketPreviousClose":6880.25,"regularMarketOpen":6885.0,
             "regularMarketDayHigh":6910.0,"regularMarketDayLow":6870.0,
             "exchangeDataDelayedBy":0,"exchangeTimezoneName":"America/New_York",
             "gmtOffSetMilliseconds":-18000000},
            {"symbol":"^N225","regularMarketPrice":50100.0,"regularMarketTime":1765265400,
             "gmtOffSetMilliseconds":32400000,"exchangeDataDelayedBy":20},
            {"symbol":"^NOPE"}
        ],"error":null}}"#;
        let rows = parse_quote_batch(body, captured).unwrap();
        assert_eq!(rows.len(), 2);
        let spx = &rows[0];
        assert_eq!(spx.symbol, "^GSPC");
        assert_eq!(spx.price, 6900.5);
        assert_eq!(spx.prev_close, Some(6880.25));
        assert_eq!(spx.day_high, Some(6910.0));
        assert_eq!(spx.delay_minutes, Some(0));
        assert_eq!(spx.known_at, captured);
        // 2025-12-09T16:00Z is 11:00 in New York.
        assert_eq!(spx.session_date, Some(Date::constant(2025, 12, 9)));
        let nikkei = &rows[1];
        assert_eq!(nikkei.delay_minutes, Some(20));
        assert_eq!(nikkei.prev_close, None);
        // 2025-12-09T07:30Z is 16:30 in Tokyo.
        assert_eq!(nikkei.session_date, Some(Date::constant(2025, 12, 9)));
    }

    #[test]
    fn quote_batch_refuses_an_error_object_or_a_missing_body() {
        let at = Timestamp::from_second(1_765_300_000).unwrap();
        assert!(parse_quote_batch(
            br#"{"quoteResponse":{"result":null,"error":{"code":"Unauthorized","description":"Invalid Crumb"}}}"#,
            at
        )
        .is_err());
        assert!(parse_quote_batch(br#"{"finance":{}}"#, at).is_err());
        assert!(parse_quote_batch(b"<html>", at).is_err());
    }
}
