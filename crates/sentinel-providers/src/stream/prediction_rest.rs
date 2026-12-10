//! REST reads of the prediction-market venues for the `KALSHI` and `POLY` monitors
//! (SPEC-0021 Amendment A7), ported from PersonalBB `sources/kalshi.py` and
//! `sources/polymarket_gamma.py`.
//!
//! The streaming adapters ([`super::kalshi`], [`super::polymarket`]) publish into a
//! DataHub the host does not run yet (SPEC-0026 M2), so the host polls these public,
//! keyless, read-only endpoints instead (no account, no orders):
//!
//! | Venue      | Request                                                                 |
//! |------------|-------------------------------------------------------------------------|
//! | Kalshi     | `GET /events?series_ticker=&status=open&with_nested_markets=true&limit=` |
//! | Kalshi     | `GET /markets/{ticker}/orderbook?depth=`                                |
//! | Kalshi     | `GET /series/{s}/markets/{ticker}/candlesticks?start_ts=&end_ts=&period_interval=` |
//! | Polymarket | Gamma `GET /events?closed=false&active=true&order=volume24hr&ascending=false&limit=&tag_slug=` |
//! | Polymarket | Gamma `GET /public-search?q=&events_status=active&limit_per_type=`     |
//! | Polymarket | CLOB `GET /book?token_id=`                                              |
//! | Polymarket | CLOB `GET /prices-history?market=&interval=&fidelity=`                  |
//!
//! Every request goes through the venue's registry gateway (manifest limiter, breaker and
//! fetch gate). Prices are implied probabilities (`0..=1`); a value outside that range or
//! a malformed number is dropped, never guessed.

use std::sync::Arc;

use jiff::Timestamp;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Kalshi trade API v2 base (serves every category, not only elections).
pub const KALSHI_API: &str = "https://api.elections.kalshi.com/trade-api/v2";
/// Polymarket Gamma API base.
pub const POLYMARKET_GAMMA: &str = "https://gamma-api.polymarket.com";
/// Polymarket CLOB base.
pub const POLYMARKET_CLOB: &str = "https://clob.polymarket.com";
const KALSHI: &str = "kalshi";
const POLYMARKET: &str = "polymarket";
/// Token cost of one Kalshi read (200 tokens/s → 20 reads/s, the basic public tier).
const KALSHI_COST: u32 = 10;
/// Book depth asked for.
pub const BOOK_DEPTH: u32 = 25;
/// The widest spread at which the midpoint is the displayed probability.
const MID_SPREAD: f64 = 0.10;

/// Curated per-category Kalshi series (PersonalBB `predmkt.CATS`, tickers checked live
/// on 2026-11-09). Kalshi's public API has no category listing, so each category reads
/// these series.
#[must_use]
pub fn kalshi_series(category: &str) -> &'static [&'static str] {
    match category {
        "FED" => &[
            "KXFEDDECISION",
            "KXFED",
            "KXRATECUTCOUNT",
            "KXFEDCHGCOUNT",
            "KXFEDCUT",
            "KXFEDHIKE",
        ],
        "INFL" => &[
            "KXCPI",
            "KXCPIYOY",
            "KXCPICORE",
            "KXCPICOREYOY",
            "KXPCECORE",
        ],
        "ECON" => &["KXGDP", "KXPAYROLLS", "KXU3", "KXFEDDECISION", "KXCPIYOY"],
        "BRAZIL" => &[
            "KXCBDECISIONBRAZIL",
            "KXBRRATECUT",
            "KXBRAZILINF",
            "KXBRAZILGDP",
            "KXBRCHAMBERPRES",
            "KXBRSENATEPRES",
        ],
        "POLITICS" => &[
            "KXPRESPERSON",
            "KXPRESNOMD",
            "KXPRESNOMR",
            "KXCONTROLH",
            "KXCONTROLS",
        ],
        "GEO" => &[],
        "CRYPTO" => &["KXBTCMAXY", "KXBTCMINY", "KXETHMAXY"],
        _ => &[
            "KXFEDDECISION",
            "KXCPIYOY",
            "KXPRESPERSON",
            "KXCBDECISIONBRAZIL",
            "KXBTCMAXY",
        ],
    }
}

/// The Polymarket tag of a category (`None` = the top events by 24 h volume).
#[must_use]
pub fn polymarket_tag(category: &str) -> Option<&'static str> {
    match category {
        "FED" => Some("fed-rates"),
        "INFL" => Some("inflation"),
        "ECON" => Some("economy"),
        "BRAZIL" => Some("brazil"),
        "POLITICS" => Some("politics"),
        "GEO" => Some("geopolitics"),
        "CRYPTO" => Some("crypto"),
        _ => None,
    }
}

/// One tradable outcome (a YES contract) with its event.
#[derive(Debug, Clone, PartialEq)]
pub struct PredMarket {
    pub event_id: String,
    pub event_title: String,
    pub market_id: String,
    pub outcome: String,
    pub category: Option<String>,
    pub probability: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    pub change_24h: Option<f64>,
    pub volume: Option<f64>,
    pub volume_24h: Option<f64>,
    pub liquidity: Option<f64>,
    pub open_interest: Option<f64>,
    pub close_time: Option<Timestamp>,
    pub url: Option<String>,
    /// Kalshi market ticker or Polymarket CLOB token id.
    pub book_key: Option<String>,
}

/// A YES book, best first on both sides: `(price, size)`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PredBook {
    pub bids: Vec<(f64, f64)>,
    pub asks: Vec<(f64, f64)>,
}

/// One history point: `(unix seconds, probability)`.
pub type PredPoint = (i64, f64);

/// The displayed probability: the midpoint while the spread is at most 10 cents, else the
/// last trade, else the midpoint (the rule Polymarket uses on its own site).
#[must_use]
pub fn displayed_probability(bid: Option<f64>, ask: Option<f64>, last: Option<f64>) -> Option<f64> {
    let mid = match (bid, ask) {
        (Some(b), Some(a)) if a > 0.0 => Some(((b + a) / 2.0 * 10_000.0).round() / 10_000.0),
        _ => None,
    };
    if let (Some(b), Some(a), Some(m)) = (bid, ask, mid) {
        if a - b <= MID_SPREAD + 1e-12 {
            return Some(m);
        }
    }
    last.filter(|l| *l > 0.0).or(mid)
}

fn unit(v: Option<f64>) -> Option<f64> {
    v.filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
}

/// A finite number from a JSON number or a numeric string.
fn num(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    let n = match v.as_str() {
        Some(s) => s.trim().parse::<f64>().ok(),
        None => v.as_f64(),
    }?;
    n.is_finite().then_some(n)
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn instant(v: Option<&Value>) -> Option<Timestamp> {
    v.and_then(|v| v.as_str())
        .and_then(|s| s.parse::<Timestamp>().ok())
}

fn parse_doc(body: &[u8], venue: &'static str) -> Result<Value, ProviderError> {
    sonic_rs::from_slice(body).map_err(|_| ProviderError::parse(venue, "malformed JSON"))
}

// ------------------------------------------------------------------------- Kalshi

fn kalshi_market(event: &Value, m: &Value, series: &str) -> Option<PredMarket> {
    if text(m.get("status")).is_some_and(|s| s != "active") {
        return None;
    }
    let ticker = text(m.get("ticker"))?;
    let bid = unit(num(m.get("yes_bid_dollars")));
    let ask = unit(num(m.get("yes_ask_dollars"))).filter(|a| *a > 0.0);
    let last = unit(num(m.get("last_price_dollars")));
    let prev = unit(num(m.get("previous_price_dollars"))).filter(|p| *p > 0.0);
    let title = text(event.get("title")).unwrap_or_else(|| ticker.clone());
    let outcome = text(m.get("yes_sub_title"))
        .or_else(|| text(m.get("subtitle")))
        .or_else(|| text(m.get("title")))
        .unwrap_or_else(|| ticker.clone());
    Some(PredMarket {
        event_id: text(event.get("event_ticker")).unwrap_or_else(|| ticker.clone()),
        event_title: title,
        market_id: ticker.clone(),
        outcome,
        category: text(event.get("category")),
        probability: unit(displayed_probability(bid, ask, last)),
        bid,
        ask,
        last,
        change_24h: match (last, prev) {
            (Some(l), Some(p)) => Some(((l - p) * 10_000.0).round() / 10_000.0),
            _ => None,
        },
        volume: num(m.get("volume_fp")).or_else(|| num(m.get("volume"))),
        volume_24h: num(m.get("volume_24h_fp")).or_else(|| num(m.get("volume_24h"))),
        liquidity: num(m.get("liquidity_dollars")),
        open_interest: num(m.get("open_interest_fp")).or_else(|| num(m.get("open_interest"))),
        close_time: instant(m.get("close_time")),
        url: (!series.is_empty())
            .then(|| format!("https://kalshi.com/markets/{}", series.to_ascii_lowercase())),
        book_key: Some(ticker),
    })
}

/// Parses a Kalshi `/events?with_nested_markets=true` body into active outcomes.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body.
pub fn parse_kalshi_events(body: &[u8]) -> Result<Vec<PredMarket>, ProviderError> {
    let doc = parse_doc(body, KALSHI)?;
    let events = doc
        .get("events")
        .and_then(|e| e.as_array())
        .ok_or_else(|| ProviderError::parse(KALSHI, "missing events"))?;
    let mut out = Vec::new();
    for e in events.iter() {
        let series = text(e.get("series_ticker")).unwrap_or_else(|| {
            text(e.get("event_ticker"))
                .and_then(|t| t.split('-').next().map(str::to_owned))
                .unwrap_or_default()
        });
        if let Some(markets) = e.get("markets").and_then(|m| m.as_array()) {
            out.extend(markets.iter().filter_map(|m| kalshi_market(e, m, &series)));
        }
    }
    Ok(out)
}

fn levels(list: Option<&Value>, scale: f64) -> Vec<(f64, f64)> {
    list.and_then(|l| l.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|lvl| {
                    let pair = lvl.as_array()?;
                    let price = num(pair.first())? * scale;
                    let size = num(pair.get(1))?;
                    (size > 0.0).then_some((price, size))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses a Kalshi orderbook (`orderbook_fp` dollars, or the legacy `orderbook` cents):
/// YES bids, and YES asks from the NO bids (a NO bid at `p` is a YES ask at `1 − p`).
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body.
pub fn parse_kalshi_orderbook(body: &[u8]) -> Result<PredBook, ProviderError> {
    let doc = parse_doc(body, KALSHI)?;
    let (yes, no) = if let Some(fp) = doc.get("orderbook_fp") {
        (
            levels(fp.get("yes_dollars"), 1.0),
            levels(fp.get("no_dollars"), 1.0),
        )
    } else if let Some(ob) = doc.get("orderbook") {
        (levels(ob.get("yes"), 0.01), levels(ob.get("no"), 0.01))
    } else {
        return Err(ProviderError::parse(KALSHI, "missing orderbook"));
    };
    let round = |p: f64| (p * 10_000.0).round() / 10_000.0;
    let mut bids: Vec<(f64, f64)> = yes
        .into_iter()
        .map(|(p, s)| (round(p), s))
        .filter(|(p, _)| (0.0..=1.0).contains(p))
        .collect();
    let mut asks: Vec<(f64, f64)> = no
        .into_iter()
        .map(|(p, s)| (round(1.0 - p), s))
        .filter(|(p, _)| (0.0..=1.0).contains(p))
        .collect();
    bids.sort_by(|a, b| b.0.total_cmp(&a.0));
    asks.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(PredBook { bids, asks })
}

/// Parses Kalshi candlesticks into `(end of period, probability)`: the period's close
/// trade, else the bid/ask midpoint of its close.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body.
pub fn parse_kalshi_candles(body: &[u8]) -> Result<Vec<PredPoint>, ProviderError> {
    let doc = parse_doc(body, KALSHI)?;
    let candles = doc
        .get("candlesticks")
        .and_then(|c| c.as_array())
        .ok_or_else(|| ProviderError::parse(KALSHI, "missing candlesticks"))?;
    let close = |c: &Value, k: &str| num(c.get(k).and_then(|o| o.get("close_dollars")));
    let mut out: Vec<PredPoint> = candles
        .iter()
        .filter_map(|c| {
            let at = c.get("end_period_ts").and_then(|t| t.as_i64())?;
            let p =
                close(c, "price").or_else(|| match (close(c, "yes_bid"), close(c, "yes_ask")) {
                    (Some(b), Some(a)) if a > 0.0 => Some((b + a) / 2.0),
                    _ => None,
                });
            unit(p).map(|p| (at, p))
        })
        .collect();
    out.sort_by_key(|(at, _)| *at);
    Ok(out)
}

/// Kalshi `(period minutes, lookback seconds)` of a history range.
#[must_use]
pub const fn kalshi_range(range: &str) -> (u32, i64) {
    match range.as_bytes() {
        b"1D" => (1, 86_400),
        b"1W" => (60, 7 * 86_400),
        b"MAX" => (1_440, 4 * 365 * 86_400),
        _ => (60, 30 * 86_400),
    }
}

/// Kalshi public market-data client.
#[derive(Debug, Clone)]
pub struct KalshiRest {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl KalshiRest {
    /// Client over the venue's registry gateway; `base` is [`KALSHI_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Vec<u8>, ProviderError> {
        let mut req = GatewayRequest::new(KALSHI, &format!("{}{path}", self.base))?
            .with_cost(KALSHI_COST)
            .with_idempotent(true);
        for (k, v) in query {
            req = req.with_query(k, v.clone());
        }
        Ok(self.gateway.get(&req).await?.body)
    }

    /// Open events (with their markets) of one series.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn series_events(&self, series: &str) -> Result<Vec<PredMarket>, ProviderError> {
        plain(KALSHI, series)?;
        let query = [
            ("series_ticker", series.to_owned()),
            ("status", "open".to_owned()),
            ("with_nested_markets", "true".to_owned()),
            ("limit", "50".to_owned()),
        ];
        parse_kalshi_events(&self.get("/events", &query).await?)
    }

    /// The YES book of a market.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn orderbook(&self, ticker: &str) -> Result<PredBook, ProviderError> {
        plain(KALSHI, ticker)?;
        let body = self
            .get(
                &format!("/markets/{ticker}/orderbook"),
                &[("depth", BOOK_DEPTH.to_string())],
            )
            .await?;
        parse_kalshi_orderbook(&body)
    }

    /// Price history of a market over `range` ending at `now` (the series is the ticker's
    /// first `-` segment).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn history(
        &self,
        ticker: &str,
        range: &str,
        now: Timestamp,
    ) -> Result<Vec<PredPoint>, ProviderError> {
        plain(KALSHI, ticker)?;
        let series = ticker.split('-').next().unwrap_or(ticker);
        let (period, span) = kalshi_range(range);
        let end = now.as_second();
        let query = [
            ("start_ts", (end - span).to_string()),
            ("end_ts", end.to_string()),
            ("period_interval", period.to_string()),
        ];
        let body = self
            .get(
                &format!("/series/{series}/markets/{ticker}/candlesticks"),
                &query,
            )
            .await?;
        parse_kalshi_candles(&body)
    }
}

fn plain(venue: &'static str, key: &str) -> Result<(), ProviderError> {
    let ok = !key.is_empty()
        && key.len() <= 100
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if ok {
        Ok(())
    } else {
        Err(ProviderError::Unsupported(format!("{venue}: bad key")))
    }
}

// --------------------------------------------------------------------- Polymarket

/// Gamma's list-in-a-string fields (`'["Yes", "No"]'`).
fn string_list(v: Option<&Value>) -> Vec<String> {
    let Some(v) = v else { return Vec::new() };
    let parsed: Option<Value> = match v.as_str() {
        Some(s) => sonic_rs::from_str(s).ok(),
        None => Some(v.clone()),
    };
    parsed
        .as_ref()
        .and_then(|p| p.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    x.as_str()
                        .map(str::to_owned)
                        .or_else(|| x.as_f64().map(|f| f.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn poly_category(e: &Value) -> Option<String> {
    text(e.get("category")).or_else(|| {
        e.get("tags")
            .and_then(|t| t.as_array())
            .and_then(|t| t.iter().find_map(|tag| text(tag.get("label"))))
    })
}

fn poly_rows(e: &Value, out: &mut Vec<PredMarket>) {
    let Some(event_id) = text(e.get("id")) else {
        return;
    };
    let title = text(e.get("title")).unwrap_or_else(|| event_id.clone());
    let category = poly_category(e);
    let url = text(e.get("slug")).map(|s| format!("https://polymarket.com/event/{s}"));
    let Some(markets) = e.get("markets").and_then(|m| m.as_array()) else {
        return;
    };
    let single = markets.len() == 1;
    for m in markets.iter() {
        let closed = m.get("closed").and_then(|c| c.as_bool()).unwrap_or(false);
        let active = m.get("active").and_then(|c| c.as_bool()).unwrap_or(true);
        if closed || !active {
            continue;
        }
        let Some(market_id) = text(m.get("id")) else {
            continue;
        };
        let outcomes = string_list(m.get("outcomes"));
        let prices: Vec<Option<f64>> = string_list(m.get("outcomePrices"))
            .iter()
            .map(|p| unit(p.parse::<f64>().ok()))
            .collect();
        let tokens = string_list(m.get("clobTokenIds"));
        let question = text(m.get("question")).unwrap_or_else(|| title.clone());
        let label = text(m.get("groupItemTitle")).filter(|_| !single);
        let bid = unit(num(m.get("bestBid")));
        let ask = unit(num(m.get("bestAsk"))).filter(|a| *a > 0.0);
        let last = unit(num(m.get("lastTradePrice")));
        let base = PredMarket {
            event_id: event_id.clone(),
            event_title: title.clone(),
            market_id: market_id.clone(),
            outcome: String::new(),
            category: category.clone(),
            probability: None,
            bid: None,
            ask: None,
            last: None,
            change_24h: None,
            volume: num(m.get("volumeNum")).or_else(|| num(m.get("volume"))),
            volume_24h: num(m.get("volume24hr")),
            liquidity: num(m.get("liquidityNum")).or_else(|| num(m.get("liquidity"))),
            open_interest: None,
            close_time: instant(m.get("endDate")).or_else(|| instant(e.get("endDate"))),
            url: url.clone(),
            book_key: None,
        };
        let yes_no = outcomes.len() == 2
            && outcomes[0].eq_ignore_ascii_case("yes")
            && outcomes[1].eq_ignore_ascii_case("no");
        if yes_no || outcomes.is_empty() {
            out.push(PredMarket {
                outcome: label.unwrap_or(question),
                probability: unit(displayed_probability(bid, ask, last))
                    .or_else(|| prices.first().copied().flatten()),
                bid,
                ask,
                last,
                change_24h: num(m.get("oneDayPriceChange")),
                book_key: tokens.first().cloned(),
                ..base
            });
            continue;
        }
        // Named outcomes (`Team A` / `Team B`): one row each; the quotes refer to the
        // first token, so the second side's book is the complement.
        let prefix = label.or_else(|| (!single).then(|| question.clone()));
        for (i, name) in outcomes.iter().enumerate() {
            let (b, a, l) = if i == 0 {
                (bid, ask, last)
            } else {
                (
                    ask.map(|x| 1.0 - x),
                    bid.map(|x| 1.0 - x).filter(|x| *x > 0.0),
                    None,
                )
            };
            let outcome = match &prefix {
                Some(l) => format!("{l}: {name}"),
                None => name.clone(),
            };
            out.push(PredMarket {
                market_id: format!("{market_id}:{i}"),
                outcome,
                probability: prices.get(i).copied().flatten(),
                bid: unit(b),
                ask: unit(a),
                last: l,
                change_24h: (i == 0).then(|| num(m.get("oneDayPriceChange"))).flatten(),
                book_key: tokens.get(i).cloned(),
                ..base.clone()
            });
        }
    }
}

/// Parses Gamma events (a top-level array, or `{"events": [...]}` from `/public-search`)
/// into open outcomes.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body.
pub fn parse_polymarket_events(body: &[u8]) -> Result<Vec<PredMarket>, ProviderError> {
    let doc = parse_doc(body, POLYMARKET)?;
    let events = doc
        .as_array()
        .or_else(|| doc.get("events").and_then(|e| e.as_array()))
        .ok_or_else(|| ProviderError::parse(POLYMARKET, "missing events"))?;
    let mut out = Vec::new();
    for e in events.iter() {
        poly_rows(e, &mut out);
    }
    Ok(out)
}

fn poly_levels(list: Option<&Value>) -> Vec<(f64, f64)> {
    list.and_then(|l| l.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|lvl| {
                    let p = unit(num(lvl.get("price")))?;
                    let s = num(lvl.get("size")).filter(|s| *s > 0.0)?;
                    Some((p, s))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses a CLOB `/book` body (bids ascending, asks descending) best first.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body.
pub fn parse_polymarket_book(body: &[u8]) -> Result<PredBook, ProviderError> {
    let doc = parse_doc(body, POLYMARKET)?;
    if doc.get("bids").is_none() && doc.get("asks").is_none() {
        return Err(ProviderError::parse(POLYMARKET, "missing book"));
    }
    let mut bids = poly_levels(doc.get("bids"));
    let mut asks = poly_levels(doc.get("asks"));
    bids.sort_by(|a, b| b.0.total_cmp(&a.0));
    asks.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(PredBook { bids, asks })
}

/// Parses a CLOB `/prices-history` body.
///
/// # Errors
/// [`ProviderError::Parse`] for a malformed body.
pub fn parse_polymarket_history(body: &[u8]) -> Result<Vec<PredPoint>, ProviderError> {
    let doc = parse_doc(body, POLYMARKET)?;
    let history = doc
        .get("history")
        .and_then(|h| h.as_array())
        .ok_or_else(|| ProviderError::parse(POLYMARKET, "missing history"))?;
    let mut out: Vec<PredPoint> = history
        .iter()
        .filter_map(|p| Some((p.get("t")?.as_i64()?, unit(num(p.get("p")))?)))
        .collect();
    out.sort_by_key(|(at, _)| *at);
    Ok(out)
}

/// CLOB `(interval, fidelity minutes)` of a history range.
#[must_use]
pub const fn polymarket_range(range: &str) -> (&'static str, u32) {
    match range.as_bytes() {
        b"1D" => ("1d", 5),
        b"1W" => ("1w", 60),
        b"MAX" => ("max", 1_440),
        _ => ("1m", 240),
    }
}

/// Polymarket public read client (Gamma listings, CLOB books and history).
#[derive(Debug, Clone)]
pub struct PolymarketRest {
    gateway: Arc<HttpGateway>,
    gamma: String,
    clob: String,
}

impl PolymarketRest {
    /// Client over the venue's registry gateway; production bases are
    /// [`POLYMARKET_GAMMA`] and [`POLYMARKET_CLOB`].
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, gamma: &str, clob: &str) -> Self {
        Self {
            gateway,
            gamma: gamma.trim_end_matches('/').to_owned(),
            clob: clob.trim_end_matches('/').to_owned(),
        }
    }

    async fn get(&self, url: String, query: &[(&str, String)]) -> Result<Vec<u8>, ProviderError> {
        let mut req = GatewayRequest::new(POLYMARKET, &url)?.with_idempotent(true);
        for (k, v) in query {
            req = req.with_query(k, v.clone());
        }
        Ok(self.gateway.get(&req).await?.body)
    }

    /// Open events by 24 h volume, optionally of one tag.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn top_events(
        &self,
        tag: Option<&str>,
        limit: u32,
    ) -> Result<Vec<PredMarket>, ProviderError> {
        let mut query = vec![
            ("closed", "false".to_owned()),
            ("active", "true".to_owned()),
            ("order", "volume24hr".to_owned()),
            ("ascending", "false".to_owned()),
            ("limit", limit.clamp(1, 100).to_string()),
        ];
        if let Some(tag) = tag {
            query.push(("tag_slug", tag.to_owned()));
        }
        parse_polymarket_events(&self.get(format!("{}/events", self.gamma), &query).await?)
    }

    /// Open events matching a text search.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn search(&self, q: &str, limit: u32) -> Result<Vec<PredMarket>, ProviderError> {
        let query = [
            ("q", q.to_owned()),
            ("events_status", "active".to_owned()),
            ("limit_per_type", limit.clamp(1, 50).to_string()),
        ];
        parse_polymarket_events(
            &self
                .get(format!("{}/public-search", self.gamma), &query)
                .await?,
        )
    }

    /// The book of a CLOB token.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn book(&self, token: &str) -> Result<PredBook, ProviderError> {
        plain(POLYMARKET, token)?;
        parse_polymarket_book(
            &self
                .get(
                    format!("{}/book", self.clob),
                    &[("token_id", token.to_owned())],
                )
                .await?,
        )
    }

    /// Price history of a CLOB token over `range`.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn history(&self, token: &str, range: &str) -> Result<Vec<PredPoint>, ProviderError> {
        plain(POLYMARKET, token)?;
        let (interval, fidelity) = polymarket_range(range);
        let query = [
            ("market", token.to_owned()),
            ("interval", interval.to_owned()),
            ("fidelity", fidelity.to_string()),
        ];
        parse_polymarket_history(
            &self
                .get(format!("{}/prices-history", self.clob), &query)
                .await?,
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    // Synthetic shapes only (never vendor captures).
    const KALSHI_EVENTS: &str = r#"{"cursor":"","events":[{"event_ticker":"KXSYN-26DEC",
      "series_ticker":"KXSYN","title":"Synthetic rate decision","category":"Economics",
      "markets":[
        {"ticker":"KXSYN-26DEC-H0","status":"active","yes_sub_title":"Hold",
         "yes_bid_dollars":"0.6100","yes_ask_dollars":"0.6300","last_price_dollars":"0.6200",
         "previous_price_dollars":"0.5800","volume_fp":"1000.00","volume_24h_fp":"120.50",
         "open_interest_fp":"800.00","close_time":"2026-12-17T19:00:00Z"},
        {"ticker":"KXSYN-26DEC-C25","status":"active","yes_sub_title":"Cut 25",
         "yes_bid_dollars":"0.1000","yes_ask_dollars":"0.4000","last_price_dollars":"0.3000",
         "volume_fp":"10","volume_24h_fp":"0"},
        {"ticker":"KXSYN-26DEC-X","status":"finalized","yes_sub_title":"Gone"}]}]}"#;

    #[test]
    fn kalshi_events_become_active_outcomes_with_displayed_probability() {
        let rows = parse_kalshi_events(KALSHI_EVENTS.as_bytes()).unwrap();
        assert_eq!(rows.len(), 2);
        let hold = &rows[0];
        assert_eq!(hold.outcome, "Hold");
        assert_eq!(hold.event_title, "Synthetic rate decision");
        assert_eq!(hold.probability, Some(0.62));
        assert_eq!(hold.change_24h, Some(0.04));
        assert_eq!(hold.volume_24h, Some(120.5));
        assert_eq!(
            hold.url.as_deref(),
            Some("https://kalshi.com/markets/kxsyn")
        );
        assert_eq!(hold.book_key.as_deref(), Some("KXSYN-26DEC-H0"));
        // A 30-cent spread shows the last trade, not the midpoint.
        assert_eq!(rows[1].probability, Some(0.3));
        assert!(parse_kalshi_events(b"{}").is_err());
    }

    #[test]
    fn kalshi_book_turns_no_bids_into_yes_asks() {
        let body = br#"{"orderbook_fp":{"yes_dollars":[["0.5800","10"],["0.6000","5"]],
            "no_dollars":[["0.3500","7"],["0.3800","2"]]}}"#;
        let book = parse_kalshi_orderbook(body).unwrap();
        assert_eq!(book.bids, vec![(0.6, 5.0), (0.58, 10.0)]);
        assert_eq!(book.asks, vec![(0.62, 2.0), (0.65, 7.0)]);
        let legacy = br#"{"orderbook":{"yes":[[40,3]],"no":[[55,4]]}}"#;
        let book = parse_kalshi_orderbook(legacy).unwrap();
        assert_eq!(book.bids, vec![(0.4, 3.0)]);
        assert_eq!(book.asks, vec![(0.45, 4.0)]);
    }

    #[test]
    fn kalshi_candles_fall_back_to_the_midpoint() {
        let body = br#"{"candlesticks":[
            {"end_period_ts":200,"price":{},"yes_bid":{"close_dollars":"0.40"},"yes_ask":{"close_dollars":"0.50"}},
            {"end_period_ts":100,"price":{"close_dollars":"0.42"}},
            {"end_period_ts":300,"price":{}}]}"#;
        assert_eq!(
            parse_kalshi_candles(body).unwrap(),
            vec![(100, 0.42), (200, 0.45)]
        );
    }

    #[test]
    fn polymarket_events_split_yes_no_and_named_outcomes() {
        let body = br#"[{"id":"9001","slug":"synthetic-event","title":"Synthetic election",
          "tags":[{"slug":"politics","label":"Politics"}],"endDate":"2027-01-01T00:00:00Z",
          "markets":[
            {"id":"1","question":"Will A win?","groupItemTitle":"A","outcomes":"[\"Yes\", \"No\"]",
             "outcomePrices":"[\"0.7\", \"0.3\"]","clobTokenIds":"[\"111\", \"112\"]",
             "bestBid":0.69,"bestAsk":0.71,"lastTradePrice":0.7,"oneDayPriceChange":0.02,
             "volumeNum":5000.5,"volume24hr":300,"liquidityNum":1200,"active":true,"closed":false},
            {"id":"2","question":"Will B win?","groupItemTitle":"B","outcomes":"[\"Yes\", \"No\"]",
             "outcomePrices":"[\"0.2\", \"0.8\"]","clobTokenIds":"[\"221\", \"222\"]","closed":true},
            {"id":"3","question":"Match winner","outcomes":"[\"Red\", \"Blue\"]",
             "outcomePrices":"[\"0.55\", \"0.45\"]","clobTokenIds":"[\"331\", \"332\"]",
             "bestBid":0.54,"bestAsk":0.56,"active":true,"closed":false}]}]"#;
        let rows = parse_polymarket_events(body).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].outcome, "A");
        assert_eq!(rows[0].probability, Some(0.7));
        assert_eq!(rows[0].category.as_deref(), Some("Politics"));
        assert_eq!(rows[0].book_key.as_deref(), Some("111"));
        assert_eq!(
            rows[0].url.as_deref(),
            Some("https://polymarket.com/event/synthetic-event")
        );
        assert_eq!(rows[1].outcome, "Match winner: Red");
        assert_eq!(rows[2].outcome, "Match winner: Blue");
        assert_eq!(rows[2].probability, Some(0.45));
        assert_eq!(rows[2].book_key.as_deref(), Some("332"));
        let searched = br#"{"events":[],"pagination":{}}"#;
        assert!(parse_polymarket_events(searched).unwrap().is_empty());
    }

    #[test]
    fn polymarket_book_and_history_sort_best_first_and_oldest_first() {
        let book = br#"{"bids":[{"price":"0.40","size":"10"},{"price":"0.45","size":"3"}],
            "asks":[{"price":"0.60","size":"1"},{"price":"0.50","size":"2"},{"price":"1.5","size":"1"}]}"#;
        let b = parse_polymarket_book(book).unwrap();
        assert_eq!(b.bids, vec![(0.45, 3.0), (0.4, 10.0)]);
        assert_eq!(b.asks, vec![(0.5, 2.0), (0.6, 1.0)]);
        let hist = br#"{"history":[{"t":20,"p":0.5},{"t":10,"p":0.4},{"t":30,"p":2}]}"#;
        assert_eq!(
            parse_polymarket_history(hist).unwrap(),
            vec![(10, 0.4), (20, 0.5)]
        );
    }

    #[test]
    fn displayed_probability_rule() {
        assert_eq!(
            displayed_probability(Some(0.4), Some(0.5), Some(0.1)),
            Some(0.45)
        );
        assert_eq!(
            displayed_probability(Some(0.1), Some(0.5), Some(0.2)),
            Some(0.2)
        );
        assert_eq!(displayed_probability(Some(0.1), Some(0.5), None), Some(0.3));
        assert_eq!(displayed_probability(None, None, None), None);
    }
}
