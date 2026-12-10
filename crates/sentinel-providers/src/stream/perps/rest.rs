//! REST snapshots of the perps venues for the `CRYP` monitor (SPEC-0021 Amendment A4).
//!
//! The streaming adapters ([`super::binance`], [`super::hyperliquid`]) publish into a
//! DataHub the host does not run yet (SPEC-0026 M2), so the host polls these free,
//! public, keyless REST endpoints instead and serves one in-memory snapshot:
//!
//! | Venue       | Request                                                   | Weight |
//! |-------------|-----------------------------------------------------------|--------|
//! | Binance     | `GET /fapi/v1/premiumIndex` (every symbol: mark, index, funding) | 10 |
//! | Binance     | `GET /fapi/v1/fundingInfo` (non-8 h funding intervals)    | 1      |
//! | Binance     | `GET /fapi/v1/indexPriceKlines?pair=&interval=15m&limit=` | 1–5    |
//! | Binance     | `GET /fapi/v1/markPriceKlines?symbol=&interval=15m&limit=`| 1–5    |
//! | Binance     | `GET /fapi/v1/openInterest?symbol=`                       | 1      |
//! | Hyperliquid | `POST /info {"type":"metaAndAssetCtxs"}`                  | 20     |
//! | Hyperliquid | `POST /info {"type":"candleSnapshot",…}`                  | 20     |
//!
//! Every request goes through the venue's registry gateway (manifest limiter, breaker
//! and fetch gate). Bodies are parsed with `sonic-rs`; a malformed number fails the
//! whole response (never a guessed value).

use std::collections::HashMap;
use std::sync::Arc;

use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::stream::perps::binance::parse_funding_intervals;

/// Binance USD-M REST base.
pub const BINANCE_FAPI: &str = "https://fapi.binance.com";
/// Hyperliquid info API base.
pub const HYPERLIQUID_API: &str = "https://api.hyperliquid.xyz";
/// Provider id of Binance.
const BINANCE: &str = "binance";
/// Provider id of Hyperliquid.
const HYPERLIQUID: &str = "hyperliquid";
/// Most klines one request asks for (Binance caps at 1,500).
pub const MAX_KLINES: u32 = 1_000;

/// One `premiumIndex` row.
#[derive(Debug, Clone, PartialEq)]
pub struct PremiumIndex {
    /// Venue symbol (`BTCUSDT`).
    pub symbol: String,
    /// Mark price.
    pub mark: f64,
    /// Spot index price (composite of spot venues).
    pub index: f64,
    /// Last funding rate of one interval; `None` for a contract without funding.
    pub funding_rate: Option<f64>,
    /// Next funding time, ms since the epoch.
    pub next_funding_ms: Option<i64>,
    /// Venue time of the row, ms.
    pub time_ms: i64,
}

/// One kline (candle).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kline {
    /// Open time, ms since the epoch.
    pub open_ms: i64,
    /// Open.
    pub open: f64,
    /// High.
    pub high: f64,
    /// Low.
    pub low: f64,
    /// Close.
    pub close: f64,
    /// Close time, ms (inclusive end of the bar).
    pub close_ms: i64,
}

/// Open interest of one symbol.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenInterest {
    /// Venue symbol.
    pub symbol: String,
    /// Open interest in base-asset units.
    pub base: f64,
    /// Venue time, ms.
    pub time_ms: i64,
}

/// One Hyperliquid perp context of `metaAndAssetCtxs`.
#[derive(Debug, Clone, PartialEq)]
pub struct HlAssetCtx {
    /// Coin (`BTC`).
    pub coin: String,
    /// Mark price.
    pub mark: f64,
    /// Oracle (spot index) price.
    pub oracle: Option<f64>,
    /// Hourly funding rate.
    pub funding: Option<f64>,
    /// Open interest in base units.
    pub open_interest: Option<f64>,
    /// Price 24 hours ago.
    pub prev_day_px: Option<f64>,
    /// 24-hour notional volume (USD).
    pub day_notional_volume: Option<f64>,
    /// Premium of the mark over the oracle (fraction).
    pub premium: Option<f64>,
    /// Book mid price.
    pub mid: Option<f64>,
}

/// One aggregated `l2Book` level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HlLevel {
    pub px: f64,
    pub sz: f64,
    pub n: u32,
}

/// A Hyperliquid `l2Book` snapshot (bids and asks best first).
#[derive(Debug, Clone, PartialEq)]
pub struct HlBook {
    pub coin: String,
    /// Venue time, ms.
    pub time_ms: i64,
    pub bids: Vec<HlLevel>,
    pub asks: Vec<HlLevel>,
}

/// One `fundingHistory` settlement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HlFunding {
    /// Settlement time, ms.
    pub time_ms: i64,
    /// Hourly rate.
    pub rate: f64,
    pub premium: Option<f64>,
}

/// One `recentTrades` trade (the counterparties are never parsed).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HlTrade {
    pub time_ms: i64,
    pub px: f64,
    pub sz: f64,
    /// `true` when the taker bought (`side` `B`).
    pub buy: bool,
}

fn num(venue: &'static str, text: &str) -> Result<f64, ProviderError> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| ProviderError::parse(venue, "malformed decimal"))
}

fn opt_num(venue: &'static str, text: Option<&str>) -> Result<Option<f64>, ProviderError> {
    match text.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => num(venue, t).map(Some),
        None => Ok(None),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PremiumRow<'a> {
    #[serde(borrow)]
    symbol: &'a str,
    #[serde(borrow)]
    mark_price: &'a str,
    #[serde(borrow)]
    index_price: &'a str,
    #[serde(borrow, default)]
    last_funding_rate: Option<&'a str>,
    #[serde(default)]
    next_funding_time: Option<i64>,
    time: i64,
}

/// Parses a `premiumIndex` body (array form, every symbol).
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body or number.
pub fn parse_premium_index(body: &[u8]) -> Result<Vec<PremiumIndex>, ProviderError> {
    let rows: Vec<PremiumRow<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(BINANCE, "malformed premiumIndex"))?;
    rows.into_iter()
        .map(|r| {
            Ok(PremiumIndex {
                symbol: r.symbol.to_owned(),
                mark: num(BINANCE, r.mark_price)?,
                index: num(BINANCE, r.index_price)?,
                funding_rate: opt_num(BINANCE, r.last_funding_rate)?,
                next_funding_ms: r.next_funding_time.filter(|t| *t > 0),
                time_ms: r.time,
            })
        })
        .collect()
}

/// Parses a Binance kline body: arrays of
/// `[openTime, "open", "high", "low", "close", "volume", closeTime, …]`.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body, number or bar (`high < low`).
pub fn parse_binance_klines(body: &[u8]) -> Result<Vec<Kline>, ProviderError> {
    let rows: Vec<Vec<sonic_rs::Value>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(BINANCE, "malformed klines"))?;
    let bad = || ProviderError::parse(BINANCE, "malformed kline");
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        use sonic_rs::JsonValueTrait;
        if row.len() < 7 {
            return Err(bad());
        }
        let text = |i: usize| row[i].as_str().ok_or_else(bad);
        let k = Kline {
            open_ms: row[0].as_i64().ok_or_else(bad)?,
            open: num(BINANCE, text(1)?)?,
            high: num(BINANCE, text(2)?)?,
            low: num(BINANCE, text(3)?)?,
            close: num(BINANCE, text(4)?)?,
            close_ms: row[6].as_i64().ok_or_else(bad)?,
        };
        if k.high < k.low || k.close_ms < k.open_ms {
            return Err(bad());
        }
        out.push(k);
    }
    out.sort_by_key(|k| k.open_ms);
    Ok(out)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OiRow<'a> {
    #[serde(borrow)]
    symbol: &'a str,
    #[serde(borrow)]
    open_interest: &'a str,
    time: i64,
}

/// Parses an `openInterest` body.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_open_interest(body: &[u8]) -> Result<OpenInterest, ProviderError> {
    let r: OiRow<'_> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(BINANCE, "malformed openInterest"))?;
    Ok(OpenInterest {
        symbol: r.symbol.to_owned(),
        base: num(BINANCE, r.open_interest)?,
        time_ms: r.time,
    })
}

#[derive(Deserialize)]
struct HlUniverse<'a> {
    #[serde(borrow)]
    name: &'a str,
}

#[derive(Deserialize)]
struct HlMeta<'a> {
    #[serde(borrow)]
    universe: Vec<HlUniverse<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HlCtx<'a> {
    #[serde(borrow, default)]
    funding: Option<&'a str>,
    #[serde(borrow, default)]
    open_interest: Option<&'a str>,
    #[serde(borrow, default)]
    prev_day_px: Option<&'a str>,
    #[serde(borrow, default)]
    mark_px: Option<&'a str>,
    #[serde(borrow, default)]
    oracle_px: Option<&'a str>,
    #[serde(borrow, default)]
    day_ntl_vlm: Option<&'a str>,
    #[serde(borrow, default)]
    premium: Option<&'a str>,
    #[serde(borrow, default)]
    mid_px: Option<&'a str>,
}

/// Parses a `metaAndAssetCtxs` body: `[meta, [ctx, …]]`, contexts in universe order.
/// A coin without a mark price is skipped (delisted or halted).
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body or a length mismatch.
pub fn parse_hl_meta_and_ctxs(body: &[u8]) -> Result<Vec<HlAssetCtx>, ProviderError> {
    let (meta, ctxs): (HlMeta<'_>, Vec<HlCtx<'_>>) = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(HYPERLIQUID, "malformed metaAndAssetCtxs"))?;
    if meta.universe.len() != ctxs.len() {
        return Err(ProviderError::parse(
            HYPERLIQUID,
            "metaAndAssetCtxs length mismatch",
        ));
    }
    let mut out = Vec::with_capacity(ctxs.len());
    for (asset, ctx) in meta.universe.iter().zip(ctxs) {
        let Some(mark) = opt_num(HYPERLIQUID, ctx.mark_px)? else {
            continue;
        };
        out.push(HlAssetCtx {
            coin: asset.name.to_owned(),
            mark,
            oracle: opt_num(HYPERLIQUID, ctx.oracle_px)?,
            funding: opt_num(HYPERLIQUID, ctx.funding)?,
            open_interest: opt_num(HYPERLIQUID, ctx.open_interest)?,
            prev_day_px: opt_num(HYPERLIQUID, ctx.prev_day_px)?,
            day_notional_volume: opt_num(HYPERLIQUID, ctx.day_ntl_vlm)?,
            premium: opt_num(HYPERLIQUID, ctx.premium)?,
            mid: opt_num(HYPERLIQUID, ctx.mid_px)?,
        });
    }
    Ok(out)
}

#[derive(Deserialize)]
struct HlWireLevel<'a> {
    #[serde(borrow)]
    px: &'a str,
    #[serde(borrow)]
    sz: &'a str,
    #[serde(default)]
    n: u32,
}

#[derive(Deserialize)]
struct HlWireBook<'a> {
    #[serde(borrow)]
    coin: &'a str,
    time: i64,
    #[serde(borrow)]
    levels: Vec<Vec<HlWireLevel<'a>>>,
}

/// Parses an `l2Book` body: `{coin, time, levels: [bids, asks]}`. A crossed book
/// (best bid above best ask) is refused.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_hl_book(body: &[u8]) -> Result<HlBook, ProviderError> {
    let wire: HlWireBook<'_> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(HYPERLIQUID, "malformed l2Book"))?;
    if wire.levels.len() != 2 {
        return Err(ProviderError::parse(HYPERLIQUID, "malformed l2Book sides"));
    }
    let side = |rows: &[HlWireLevel<'_>]| -> Result<Vec<HlLevel>, ProviderError> {
        rows.iter()
            .map(|l| {
                Ok(HlLevel {
                    px: num(HYPERLIQUID, l.px)?,
                    sz: num(HYPERLIQUID, l.sz)?,
                    n: l.n,
                })
            })
            .collect()
    };
    let bids = side(&wire.levels[0])?;
    let asks = side(&wire.levels[1])?;
    if let (Some(b), Some(a)) = (bids.first(), asks.first()) {
        if b.px > a.px {
            return Err(ProviderError::parse(HYPERLIQUID, "crossed l2Book"));
        }
    }
    Ok(HlBook {
        coin: wire.coin.to_owned(),
        time_ms: wire.time,
        bids,
        asks,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HlWireFunding<'a> {
    #[serde(borrow)]
    funding_rate: &'a str,
    #[serde(borrow, default)]
    premium: Option<&'a str>,
    time: i64,
}

/// Parses a `fundingHistory` body (oldest first).
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_hl_funding(body: &[u8]) -> Result<Vec<HlFunding>, ProviderError> {
    let rows: Vec<HlWireFunding<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(HYPERLIQUID, "malformed fundingHistory"))?;
    let mut out = rows
        .into_iter()
        .map(|r| {
            Ok(HlFunding {
                time_ms: r.time,
                rate: num(HYPERLIQUID, r.funding_rate)?,
                premium: opt_num(HYPERLIQUID, r.premium)?,
            })
        })
        .collect::<Result<Vec<_>, ProviderError>>()?;
    out.sort_by_key(|f| f.time_ms);
    Ok(out)
}

#[derive(Deserialize)]
struct HlWireTrade<'a> {
    #[serde(borrow)]
    side: &'a str,
    #[serde(borrow)]
    px: &'a str,
    #[serde(borrow)]
    sz: &'a str,
    time: i64,
}

/// Parses a `recentTrades` body (newest first). Counterparty fields are ignored.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body, number or side.
pub fn parse_hl_trades(body: &[u8]) -> Result<Vec<HlTrade>, ProviderError> {
    let rows: Vec<HlWireTrade<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(HYPERLIQUID, "malformed recentTrades"))?;
    let mut out = rows
        .into_iter()
        .map(|r| {
            let buy = match r.side {
                "B" => true,
                "A" => false,
                _ => return Err(ProviderError::parse(HYPERLIQUID, "malformed trade side")),
            };
            Ok(HlTrade {
                time_ms: r.time,
                px: num(HYPERLIQUID, r.px)?,
                sz: num(HYPERLIQUID, r.sz)?,
                buy,
            })
        })
        .collect::<Result<Vec<_>, ProviderError>>()?;
    out.sort_by_key(|t| std::cmp::Reverse(t.time_ms));
    Ok(out)
}

fn plain_coin(coin: &str) -> Result<(), ProviderError> {
    if !coin.is_empty() && coin.len() <= 16 && coin.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(())
    } else {
        Err(ProviderError::Unsupported("hyperliquid coin".into()))
    }
}

#[derive(Deserialize)]
struct HlCandle<'a> {
    t: i64,
    #[serde(rename = "T")]
    close_ms: i64,
    #[serde(borrow)]
    o: &'a str,
    #[serde(borrow)]
    h: &'a str,
    #[serde(borrow)]
    l: &'a str,
    #[serde(borrow)]
    c: &'a str,
}

/// Parses a `candleSnapshot` body.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_hl_candles(body: &[u8]) -> Result<Vec<Kline>, ProviderError> {
    let rows: Vec<HlCandle<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(HYPERLIQUID, "malformed candleSnapshot"))?;
    let mut out = rows
        .into_iter()
        .map(|r| {
            let k = Kline {
                open_ms: r.t,
                open: num(HYPERLIQUID, r.o)?,
                high: num(HYPERLIQUID, r.h)?,
                low: num(HYPERLIQUID, r.l)?,
                close: num(HYPERLIQUID, r.c)?,
                close_ms: r.close_ms,
            };
            if k.high < k.low {
                return Err(ProviderError::parse(HYPERLIQUID, "malformed candle"));
            }
            Ok(k)
        })
        .collect::<Result<Vec<_>, _>>()?;
    out.sort_by_key(|k| k.open_ms);
    Ok(out)
}

fn ok_body(resp: crate::http::RawResponse) -> Vec<u8> {
    // The gateway returns only `2xx` responses; anything else is already an error.
    resp.body
}

/// Binance kline weight by `limit` (USD-M rules).
const fn kline_weight(limit: u32) -> u32 {
    match limit {
        0..=99 => 1,
        100..=499 => 2,
        500..=1_000 => 5,
        _ => 10,
    }
}

/// Binance USD-M public REST client.
#[derive(Debug, Clone)]
pub struct BinanceRest {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl BinanceRest {
    /// Client over the venue's registry gateway; `base` is [`BINANCE_FAPI`] in
    /// production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    async fn get(
        &self,
        path: &str,
        query: &[(&str, String)],
        cost: u32,
    ) -> Result<Vec<u8>, ProviderError> {
        let mut req =
            GatewayRequest::new(BINANCE, &format!("{}{path}", self.base))?.with_cost(cost);
        for (k, v) in query {
            req = req.with_query(k, v.clone());
        }
        Ok(ok_body(self.gateway.get(&req).await?))
    }

    /// Every symbol's mark, index and funding.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn premium_index(&self) -> Result<Vec<PremiumIndex>, ProviderError> {
        parse_premium_index(&self.get("/fapi/v1/premiumIndex", &[], 10).await?)
    }

    /// `symbol → funding interval (s)` for symbols that are not on 8 h.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn funding_intervals(&self) -> Result<HashMap<String, u32>, ProviderError> {
        let body = self.get("/fapi/v1/fundingInfo", &[], 1).await?;
        let text = std::str::from_utf8(&body)
            .map_err(|_| ProviderError::parse(BINANCE, "fundingInfo is not UTF-8"))?;
        parse_funding_intervals(text)
            .map_err(|_| ProviderError::parse(BINANCE, "malformed fundingInfo"))
    }

    /// Spot index klines of a pair.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn index_klines(
        &self,
        pair: &str,
        interval: &str,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        let limit = limit.clamp(1, MAX_KLINES);
        let query = [
            ("pair", pair.to_owned()),
            ("interval", interval.to_owned()),
            ("limit", limit.to_string()),
        ];
        parse_binance_klines(
            &self
                .get("/fapi/v1/indexPriceKlines", &query, kline_weight(limit))
                .await?,
        )
    }

    /// Mark-price klines of a perpetual.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn mark_klines(
        &self,
        symbol: &str,
        interval: &str,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        let limit = limit.clamp(1, MAX_KLINES);
        let query = [
            ("symbol", symbol.to_owned()),
            ("interval", interval.to_owned()),
            ("limit", limit.to_string()),
        ];
        parse_binance_klines(
            &self
                .get("/fapi/v1/markPriceKlines", &query, kline_weight(limit))
                .await?,
        )
    }

    /// Open interest of a perpetual (base units).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn open_interest(&self, symbol: &str) -> Result<OpenInterest, ProviderError> {
        parse_open_interest(
            &self
                .get("/fapi/v1/openInterest", &[("symbol", symbol.to_owned())], 1)
                .await?,
        )
    }
}

/// Hyperliquid public info client (POST-only API).
#[derive(Debug, Clone)]
pub struct HyperliquidRest {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl HyperliquidRest {
    /// Client over the venue's registry gateway; `base` is [`HYPERLIQUID_API`] in
    /// production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    async fn info(&self, body: String, cost: u32) -> Result<Vec<u8>, ProviderError> {
        // A read of public info: safe to retry and de-duplicate.
        let req = GatewayRequest::new(HYPERLIQUID, &format!("{}/info", self.base))?
            .with_cost(cost)
            .with_json_body(body.into_bytes())
            .with_idempotent(true);
        Ok(ok_body(self.gateway.post(&req).await?))
    }

    /// Every perp's mark, oracle, funding, open interest and 24 h reference.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn meta_and_asset_ctxs(&self) -> Result<Vec<HlAssetCtx>, ProviderError> {
        parse_hl_meta_and_ctxs(
            &self
                .info(r#"{"type":"metaAndAssetCtxs"}"#.to_owned(), 20)
                .await?,
        )
    }

    /// The aggregated book of a coin (`l2Book`, weight 2).
    ///
    /// # Errors
    /// Gateway or parse errors; [`ProviderError::Unsupported`] for a non-alphanumeric coin.
    pub async fn l2_book(&self, coin: &str) -> Result<HlBook, ProviderError> {
        plain_coin(coin)?;
        let body = format!(r#"{{"type":"l2Book","coin":"{coin}"}}"#);
        parse_hl_book(&self.info(body, 2).await?)
    }

    /// Funding settlements of a coin since `start_ms` (`fundingHistory`, at most 500).
    ///
    /// # Errors
    /// Gateway or parse errors; [`ProviderError::Unsupported`] for a non-alphanumeric coin.
    pub async fn funding_history(
        &self,
        coin: &str,
        start_ms: i64,
    ) -> Result<Vec<HlFunding>, ProviderError> {
        plain_coin(coin)?;
        let body = format!(r#"{{"type":"fundingHistory","coin":"{coin}","startTime":{start_ms}}}"#);
        parse_hl_funding(&self.info(body, 20).await?)
    }

    /// The latest public trades of a coin (`recentTrades`).
    ///
    /// # Errors
    /// Gateway or parse errors; [`ProviderError::Unsupported`] for a non-alphanumeric coin.
    pub async fn recent_trades(&self, coin: &str) -> Result<Vec<HlTrade>, ProviderError> {
        plain_coin(coin)?;
        let body = format!(r#"{{"type":"recentTrades","coin":"{coin}"}}"#);
        parse_hl_trades(&self.info(body, 20).await?)
    }

    /// Candles of a coin between two instants (ms).
    ///
    /// # Errors
    /// Gateway or parse errors; [`ProviderError::Unsupported`] for a coin name that is
    /// not plain alphanumeric (it is embedded in the JSON body).
    pub async fn candles(
        &self,
        coin: &str,
        interval: &str,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let plain = |s: &str| {
            !s.is_empty() && s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric())
        };
        if !plain(coin) || !plain(interval) {
            return Err(ProviderError::Unsupported("hyperliquid coin".into()));
        }
        let body = format!(
            r#"{{"type":"candleSnapshot","req":{{"coin":"{coin}","interval":"{interval}","startTime":{start_ms},"endTime":{end_ms}}}}}"#
        );
        parse_hl_candles(&self.info(body, 20).await?)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn premium_index_parses_every_symbol_and_rejects_bad_numbers() {
        let body = br#"[{"symbol":"BTCUSDT","markPrice":"100.5","indexPrice":"100.4","estimatedSettlePrice":"1","lastFundingRate":"0.0001","interestRate":"0.0001","nextFundingTime":1765296000000,"time":1765292400000},
            {"symbol":"XUSDT","markPrice":"2","indexPrice":"2.1","lastFundingRate":"","nextFundingTime":0,"time":1}]"#;
        let rows = parse_premium_index(body).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].mark, 100.5);
        assert_eq!(rows[0].index, 100.4);
        assert_eq!(rows[0].funding_rate, Some(0.0001));
        assert_eq!(rows[1].funding_rate, None);
        assert_eq!(rows[1].next_funding_ms, None);
        assert!(parse_premium_index(
            br#"[{"symbol":"A","markPrice":"x","indexPrice":"1","time":1}]"#
        )
        .is_err());
    }

    #[test]
    fn klines_parse_sorted_and_reject_an_inverted_bar() {
        let body = br#"[[2000,"1","3","0.5","2","0",2999,"0",0,"0","0","0"],[1000,"1","2","1","1.5","0",1999,"0",0,"0","0","0"]]"#;
        let k = parse_binance_klines(body).unwrap();
        assert_eq!(k[0].open_ms, 1000);
        assert_eq!(k[1].close, 2.0);
        assert!(parse_binance_klines(br#"[[1,"1","1","2","1","0",2]]"#).is_err());
        assert!(parse_binance_klines(br#"[[1,"1"]]"#).is_err());
    }

    #[test]
    fn hyperliquid_contexts_follow_the_universe_and_skip_unmarked_coins() {
        let body = br#"[{"universe":[{"name":"BTC","szDecimals":5},{"name":"OLD","szDecimals":0},{"name":"ETH","szDecimals":4}]},
            [{"funding":"0.0000125","openInterest":"10.5","prevDayPx":"99","markPx":"100","oraclePx":"100.1"},
             {"funding":"0","openInterest":"0","prevDayPx":"1"},
             {"funding":"-0.00001","openInterest":"200","prevDayPx":"3000","markPx":"3010","oraclePx":"3011"}]]"#;
        let ctxs = parse_hl_meta_and_ctxs(body).unwrap();
        assert_eq!(ctxs.len(), 2);
        assert_eq!(ctxs[0].coin, "BTC");
        assert_eq!(ctxs[0].funding, Some(0.000_012_5));
        assert_eq!(ctxs[1].coin, "ETH");
        assert_eq!(ctxs[1].oracle, Some(3011.0));
        assert!(parse_hl_meta_and_ctxs(br#"[{"universe":[{"name":"BTC"}]},[]]"#).is_err());
        let book = parse_hl_book(
            br#"{"coin":"BTC","time":5,"levels":[[{"px":"99","sz":"1.5","n":3},{"px":"98","sz":"2","n":1}],[{"px":"101","sz":"0.5","n":2}]]}"#,
        )
        .unwrap();
        assert_eq!(book.bids.len(), 2);
        assert_eq!(book.asks[0].px, 101.0);
        assert!(parse_hl_book(
            br#"{"coin":"BTC","time":5,"levels":[[{"px":"102","sz":"1","n":1}],[{"px":"101","sz":"1","n":1}]]}"#
        )
        .is_err());
        let funding = parse_hl_funding(
            br#"[{"coin":"BTC","fundingRate":"0.0000125","premium":"-0.0001","time":7200000},{"coin":"BTC","fundingRate":"0.00001","premium":"0","time":3600000}]"#,
        )
        .unwrap();
        assert_eq!(funding[0].time_ms, 3_600_000);
        let trades = parse_hl_trades(
            br#"[{"coin":"BTC","side":"A","px":"100","sz":"0.1","time":1,"hash":"0x","tid":1,"users":["0xa","0xb"]},{"coin":"BTC","side":"B","px":"101","sz":"0.2","time":2,"hash":"0x","tid":2,"users":["0xa","0xb"]}]"#,
        )
        .unwrap();
        assert!(trades[0].buy && trades[0].time_ms == 2);
        assert!(parse_hl_trades(br#"[{"side":"X","px":"1","sz":"1","time":1}]"#).is_err());
        let candles =
            parse_hl_candles(br#"[{"t":0,"T":899999,"s":"BTC","i":"15m","o":"1","c":"2","h":"2","l":"1","v":"0","n":1}]"#)
                .unwrap();
        assert_eq!(candles[0].close, 2.0);
    }
}
