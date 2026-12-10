//! `SHP1` wire DTOs of the derivatives / FX batch (SPEC-0021 Amendment A5): `OMON`,
//! `OVD` and `OVME` (`market.option_chain`), `FX` (`market.fx_snapshot`), `HYPE`, `DOM`
//! and `TAS` (`market.perp_detail`) and `ALLQ` (`market.all_quotes`).
//!
//! Every op is Desktop-only and answered from the host's in-memory display references
//! (never persisted). Every value carries its capture time (`known_at`, Rule D3); a
//! piece captured after the request's `as_of` is withheld. Re-exported by
//! [`crate::shp1`].

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::shp1::{IndexRowState, MonitorSourceDto};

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

fn all_finite(values: &[Option<f64>]) -> bool {
    values.iter().flatten().all(|v| v.is_finite())
}

/// A plain market symbol: 1–16 of `A-Z 0-9 . - ^ =`, starting with a letter, digit or `^`.
#[must_use]
pub fn is_plain_symbol(symbol: &str) -> bool {
    !symbol.is_empty()
        && symbol.len() <= 16
        && symbol
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"._-^=".contains(&b))
        && symbol
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'^')
}

// ------------------------------------------------------------------ options (OMON/OVD/OVME)

/// `market.option_chain`: a listed option chain (`OMON`, `OVD`, `OVME` prefill).
pub const OP_MARKET_OPTION_CHAIN: &str = "market.option_chain";
/// Most contracts one chain answer carries (both sides, one expiry).
pub const MAX_OPTION_CONTRACTS: usize = 1_000;
/// Most listed expiries one answer names.
pub const MAX_OPTION_EXPIRIES: usize = 256;
/// Most expiries an overview summarises.
pub const MAX_OVERVIEW_EXPIRIES: usize = 8;
/// Most smile points per summarised expiry.
pub const MAX_SMILE_POINTS: usize = 160;

/// What a chain request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionView {
    /// Every contract of one expiry (`expiry`, else the nearest).
    Chain,
    /// Per-expiry volume / open interest / smile summaries over spread expiries.
    Overview,
}

/// `market.option_chain` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionChainReq {
    /// Underlying symbol (`AAPL`, `SPY`, `PETR4.SA`).
    pub symbol: String,
    /// Expiry (unix seconds, the vendor's expiry stamp); `None` = nearest.
    pub expiry: Option<i64>,
    /// Chain or overview.
    pub view: OptionView,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl OptionChainReq {
    /// Checks the symbol and expiry and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !is_plain_symbol(&self.symbol) {
            return Err(wire_error("shp1 option_chain: bad symbol"));
        }
        if self.expiry.is_some_and(|e| e <= 0) {
            return Err(wire_error("shp1 option_chain: bad expiry"));
        }
        parse_as_of(&self.as_of, "shp1 option_chain: as_of must be RFC 3339")
    }
}

/// Call or put.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionSide {
    Call,
    Put,
}

/// One listed contract, as the vendor published it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionContractDto {
    /// Vendor contract symbol (OCC style).
    pub contract: String,
    pub side: OptionSide,
    pub strike: f64,
    /// `None` when there is no bid (the vendor's 0).
    pub bid: Option<f64>,
    /// `None` when there is no offer (the vendor's 0).
    pub ask: Option<f64>,
    pub last: Option<f64>,
    pub change: Option<f64>,
    pub volume: Option<f64>,
    pub open_interest: Option<f64>,
    /// Vendor implied volatility (fraction); `None` when absent or not positive.
    pub iv: Option<f64>,
    pub in_the_money: Option<bool>,
    /// Last trade time, RFC 3339.
    pub last_trade_at: Option<String>,
}

/// The underlying's quote carried by the chain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionUnderlyingDto {
    pub price: Option<f64>,
    pub prev_close: Option<f64>,
    pub currency: Option<String>,
    /// Venue time of `price`, RFC 3339.
    pub price_at: Option<String>,
    pub name: Option<String>,
}

/// One smile point: the vendor IV of the call and the put at a strike.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmilePointDto {
    pub strike: f64,
    pub call_iv: Option<f64>,
    pub put_iv: Option<f64>,
}

/// One expiry's summary (`OVD`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionExpirySummaryDto {
    /// Unix seconds.
    pub expiry: i64,
    pub call_volume: f64,
    pub put_volume: f64,
    pub call_open_interest: f64,
    pub put_open_interest: f64,
    /// Mean of the call and put vendor IV at the strike nearest the underlying.
    pub atm_iv: Option<f64>,
    /// Points within ±30 % of the underlying, ascending strike.
    pub smile: Vec<SmilePointDto>,
}

/// `market.option_chain` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionChainResp {
    pub symbol: String,
    pub view: OptionView,
    pub source: MonitorSourceDto,
    pub refreshing: bool,
    pub underlying: OptionUnderlyingDto,
    /// Every listed expiry (unix seconds, ascending).
    pub expiries: Vec<i64>,
    /// The expiry of `contracts` (chain view).
    pub expiry: Option<i64>,
    /// Calls then puts, ascending strike (chain view).
    pub contracts: Vec<OptionContractDto>,
    /// Overview view.
    pub summaries: Vec<OptionExpirySummaryDto>,
}

impl OptionChainResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.contracts.len() > MAX_OPTION_CONTRACTS
            || self.expiries.len() > MAX_OPTION_EXPIRIES
            || self.summaries.len() > MAX_OVERVIEW_EXPIRIES
            || self
                .summaries
                .iter()
                .any(|s| s.smile.len() > MAX_SMILE_POINTS)
        {
            return Err(wire_error("shp1 option_chain: too many rows"));
        }
        let u = &self.underlying;
        let ok = all_finite(&[u.price, u.prev_close])
            && self.contracts.iter().all(|c| {
                c.strike.is_finite()
                    && all_finite(&[
                        c.bid,
                        c.ask,
                        c.last,
                        c.change,
                        c.volume,
                        c.open_interest,
                        c.iv,
                    ])
            })
            && self.summaries.iter().all(|s| {
                [
                    s.call_volume,
                    s.put_volume,
                    s.call_open_interest,
                    s.put_open_interest,
                ]
                .iter()
                .all(|v| v.is_finite())
                    && all_finite(&[s.atm_iv])
                    && s.smile
                        .iter()
                        .all(|p| p.strike.is_finite() && all_finite(&[p.call_iv, p.put_iv]))
            });
        if !ok {
            return Err(wire_error("shp1 option_chain: non-finite number"));
        }
        Ok(())
    }
}

// --------------------------------------------------------------------------------- FX

/// `market.fx_snapshot`: the FX monitor (`FX`).
pub const OP_MARKET_FX_SNAPSHOT: &str = "market.fx_snapshot";
/// The one FX universe in v1.
pub const UNIVERSE_FX_DEFAULT: &str = "FX.DEFAULT";
/// Most rows one FX answer carries.
pub const MAX_FX_ROWS: usize = 64;

/// `market.fx_snapshot` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxSnapshotReq {
    /// [`UNIVERSE_FX_DEFAULT`].
    pub universe: String,
    pub as_of: String,
}

impl FxSnapshotReq {
    /// Checks the closed universe and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if self.universe != UNIVERSE_FX_DEFAULT {
            return Err(wire_error("shp1 fx_snapshot: unsupported universe"));
        }
        parse_as_of(&self.as_of, "shp1 fx_snapshot: as_of must be RFC 3339")
    }
}

/// One currency pair: units of `quote` per one `base`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxRowDto {
    /// `EURUSD`.
    pub pair: String,
    pub base: String,
    pub quote: String,
    /// `major`, `em` or `brl`.
    pub group: String,
    pub state: IndexRowState,
    pub reason: Option<String>,
    /// Provider id of the values (`yahoo`, `bcb`).
    pub source: Option<String>,
    pub personal_use: bool,
    pub last: Option<f64>,
    pub prev_close: Option<f64>,
    pub open: Option<f64>,
    pub day_high: Option<f64>,
    pub day_low: Option<f64>,
    pub year_high: Option<f64>,
    pub year_low: Option<f64>,
    /// Venue time of `last`, RFC 3339.
    pub price_at: Option<String>,
    /// Reference date of an official fixing (`YYYY-MM-DD`, PTAX).
    pub ref_date: Option<String>,
    /// Capture time, RFC 3339.
    pub known_at: Option<String>,
    pub delay_minutes: Option<u32>,
}

/// `market.fx_snapshot` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxSnapshotResp {
    pub universe: String,
    pub refreshing: bool,
    pub rows: Vec<FxRowDto>,
}

impl FxSnapshotResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.rows.len() > MAX_FX_ROWS {
            return Err(wire_error("shp1 fx_snapshot: too many rows"));
        }
        if !self.rows.iter().all(|r| {
            all_finite(&[
                r.last,
                r.prev_close,
                r.open,
                r.day_high,
                r.day_low,
                r.year_high,
                r.year_low,
            ])
        }) {
            return Err(wire_error("shp1 fx_snapshot: non-finite number"));
        }
        Ok(())
    }
}

// ------------------------------------------------------------- perps (HYPE / DOM / TAS)

/// `market.perp_detail`: one perpetual's context, book, funding history and trades.
pub const OP_MARKET_PERP_DETAIL: &str = "market.perp_detail";
/// The venues of `market.perp_detail` in v1.
pub const PERP_DETAIL_VENUES: [&str; 1] = ["hyperliquid"];
/// Most book levels per side.
pub const MAX_BOOK_LEVELS: usize = 100;
/// Most funding points.
pub const MAX_FUNDING_POINTS: usize = 500;
/// Most trades.
pub const MAX_PERP_TRADES: usize = 200;

/// `market.perp_detail` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerpDetailReq {
    /// One of [`PERP_DETAIL_VENUES`].
    pub venue: String,
    /// Venue coin (`BTC`).
    pub coin: String,
    pub as_of: String,
}

impl PerpDetailReq {
    /// Checks the venue and coin and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !PERP_DETAIL_VENUES.contains(&self.venue.as_str()) {
            return Err(wire_error("shp1 perp_detail: unsupported venue"));
        }
        let plain = !self.coin.is_empty()
            && self.coin.len() <= 16
            && self.coin.bytes().all(|b| b.is_ascii_alphanumeric());
        if !plain {
            return Err(wire_error("shp1 perp_detail: bad coin"));
        }
        parse_as_of(&self.as_of, "shp1 perp_detail: as_of must be RFC 3339")
    }
}

/// One aggregated book level.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerpBookLevelDto {
    pub px: f64,
    /// Size in base units.
    pub sz: f64,
    /// Number of orders.
    pub n: Option<u32>,
}

/// One funding settlement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FundingPointDto {
    /// Unix milliseconds.
    pub at_ms: i64,
    /// Rate of one interval (fraction).
    pub rate: f64,
    pub premium: Option<f64>,
}

/// One public trade.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerpTradeDto {
    /// Unix milliseconds.
    pub at_ms: i64,
    pub px: f64,
    pub sz: f64,
    /// `true` when the taker bought.
    pub buy: bool,
}

/// `market.perp_detail` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerpDetailResp {
    pub venue: String,
    pub coin: String,
    pub refreshing: bool,
    /// Context state (`live`, `pending`, `unavailable`).
    pub state: IndexRowState,
    pub reason: Option<String>,
    pub mark: Option<f64>,
    pub oracle: Option<f64>,
    pub mid: Option<f64>,
    /// Raw funding rate of one interval.
    pub funding_rate: Option<f64>,
    pub funding_interval_hours: Option<f64>,
    pub funding_8h: Option<f64>,
    pub funding_apr: Option<f64>,
    pub premium: Option<f64>,
    pub open_interest_base: Option<f64>,
    pub open_interest_usd: Option<f64>,
    pub prev_day_px: Option<f64>,
    pub day_notional_volume: Option<f64>,
    /// Capture time of the context, RFC 3339.
    pub known_at: Option<String>,
    /// Venue time of the book, RFC 3339.
    pub book_at: Option<String>,
    /// Capture time of the book, RFC 3339.
    pub book_known_at: Option<String>,
    /// Best first.
    pub bids: Vec<PerpBookLevelDto>,
    /// Best first.
    pub asks: Vec<PerpBookLevelDto>,
    /// Oldest first.
    pub funding: Vec<FundingPointDto>,
    pub funding_known_at: Option<String>,
    /// Newest first.
    pub trades: Vec<PerpTradeDto>,
    pub trades_known_at: Option<String>,
}

impl PerpDetailResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.bids.len() > MAX_BOOK_LEVELS
            || self.asks.len() > MAX_BOOK_LEVELS
            || self.funding.len() > MAX_FUNDING_POINTS
            || self.trades.len() > MAX_PERP_TRADES
        {
            return Err(wire_error("shp1 perp_detail: too many rows"));
        }
        let ok = all_finite(&[
            self.mark,
            self.oracle,
            self.mid,
            self.funding_rate,
            self.funding_interval_hours,
            self.funding_8h,
            self.funding_apr,
            self.premium,
            self.open_interest_base,
            self.open_interest_usd,
            self.prev_day_px,
            self.day_notional_volume,
        ]) && self
            .bids
            .iter()
            .chain(&self.asks)
            .all(|l| l.px.is_finite() && l.sz.is_finite())
            && self
                .funding
                .iter()
                .all(|f| f.rate.is_finite() && all_finite(&[f.premium]))
            && self
                .trades
                .iter()
                .all(|t| t.px.is_finite() && t.sz.is_finite());
        if !ok {
            return Err(wire_error("shp1 perp_detail: non-finite number"));
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------- ALLQ

/// `market.all_quotes`: one security across venues (`ALLQ`).
pub const OP_MARKET_ALL_QUOTES: &str = "market.all_quotes";
/// Asset classes of `market.all_quotes`.
pub const ALL_QUOTES_CLASSES: [&str; 2] = ["crypto", "equity"];
/// Most venue rows.
pub const MAX_ALL_QUOTES_ROWS: usize = 16;

/// `market.all_quotes` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllQuotesReq {
    /// Coin (`BTC`) or equity symbol (`PETR4`, `AAPL`, `PBR`).
    pub symbol: String,
    /// One of [`ALL_QUOTES_CLASSES`].
    pub asset_class: String,
    pub as_of: String,
}

impl AllQuotesReq {
    /// Checks the symbol and class and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !ALL_QUOTES_CLASSES.contains(&self.asset_class.as_str()) {
            return Err(wire_error("shp1 all_quotes: unsupported asset class"));
        }
        if !is_plain_symbol(&self.symbol) {
            return Err(wire_error("shp1 all_quotes: bad symbol"));
        }
        parse_as_of(&self.as_of, "shp1 all_quotes: as_of must be RFC 3339")
    }
}

/// One venue's quote of the security.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VenueQuoteDto {
    /// `binance`, `hyperliquid`, `B3`, `NYSE`…
    pub venue: String,
    /// Venue instrument (`BTCUSDT`, `PETR4.SA`, `PBR`).
    pub instrument: String,
    /// `spot_index`, `perp`, `primary`, `adr`, `bdr`.
    pub kind: String,
    pub currency: Option<String>,
    pub state: IndexRowState,
    pub reason: Option<String>,
    pub source: Option<String>,
    pub personal_use: bool,
    pub last: Option<f64>,
    pub prev_close: Option<f64>,
    pub mark: Option<f64>,
    pub index_price: Option<f64>,
    pub funding_8h: Option<f64>,
    pub open_interest_usd: Option<f64>,
    /// Primary shares one unit of this line represents (ADR ratio); `None` when unknown.
    pub shares_per_unit: Option<f64>,
    pub price_at: Option<String>,
    pub known_at: Option<String>,
    pub delay_minutes: Option<u32>,
}

/// `market.all_quotes` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllQuotesResp {
    pub symbol: String,
    pub asset_class: String,
    pub refreshing: bool,
    pub rows: Vec<VenueQuoteDto>,
    /// BRL per USD used for cross-listing parity (personal-use Yahoo), when known.
    pub usd_brl: Option<f64>,
}

impl AllQuotesResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.rows.len() > MAX_ALL_QUOTES_ROWS {
            return Err(wire_error("shp1 all_quotes: too many rows"));
        }
        let ok = all_finite(&[self.usd_brl])
            && self.rows.iter().all(|r| {
                all_finite(&[
                    r.last,
                    r.prev_close,
                    r.mark,
                    r.index_price,
                    r.funding_8h,
                    r.open_interest_usd,
                    r.shares_per_unit,
                ])
            });
        if !ok {
            return Err(wire_error("shp1 all_quotes: non-finite number"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const AT: &str = "2026-12-09T15:00:00Z";

    #[test]
    fn requests_validate_symbols_venues_and_cutoffs() {
        let chain = |s: &str, e: Option<i64>| OptionChainReq {
            symbol: s.to_owned(),
            expiry: e,
            view: OptionView::Chain,
            as_of: AT.to_owned(),
        };
        assert!(chain("AAPL", None).validate().is_ok());
        assert!(chain("PETR4.SA", Some(1_766_102_400)).validate().is_ok());
        assert!(chain("^SPX", None).validate().is_ok());
        for bad in ["", "aapl", "A B", "AAPL/X", "AAAAAAAAAAAAAAAAA"] {
            assert!(chain(bad, None).validate().is_err(), "{bad}");
        }
        assert!(chain("AAPL", Some(0)).validate().is_err());
        let fx = |u: &str, a: &str| FxSnapshotReq {
            universe: u.to_owned(),
            as_of: a.to_owned(),
        };
        assert!(fx(UNIVERSE_FX_DEFAULT, AT).validate().is_ok());
        assert!(fx("FX.ALL", AT).validate().is_err());
        assert!(fx(UNIVERSE_FX_DEFAULT, "today").validate().is_err());
        let perp = |v: &str, c: &str| PerpDetailReq {
            venue: v.to_owned(),
            coin: c.to_owned(),
            as_of: AT.to_owned(),
        };
        assert!(perp("hyperliquid", "BTC").validate().is_ok());
        assert!(perp("binance", "BTC").validate().is_err());
        assert!(perp("hyperliquid", "BTC\"").validate().is_err());
        let allq = |s: &str, c: &str| AllQuotesReq {
            symbol: s.to_owned(),
            asset_class: c.to_owned(),
            as_of: AT.to_owned(),
        };
        assert!(allq("BTC", "crypto").validate().is_ok());
        assert!(allq("PETR4", "equity").validate().is_ok());
        assert!(allq("PETR4", "bond").validate().is_err());
    }

    #[test]
    fn responses_refuse_non_finite_numbers() {
        let mut resp = FxSnapshotResp {
            universe: UNIVERSE_FX_DEFAULT.to_owned(),
            refreshing: false,
            rows: vec![FxRowDto {
                pair: "EURUSD".into(),
                base: "EUR".into(),
                quote: "USD".into(),
                group: "major".into(),
                state: IndexRowState::Live,
                reason: None,
                source: Some("yahoo".into()),
                personal_use: true,
                last: Some(1.1),
                prev_close: None,
                open: None,
                day_high: None,
                day_low: None,
                year_high: None,
                year_low: None,
                price_at: None,
                ref_date: None,
                known_at: None,
                delay_minutes: None,
            }],
        };
        assert!(resp.validate().is_ok());
        resp.rows[0].last = Some(f64::NAN);
        assert!(resp.validate().is_err());
    }
}
