//! `SHP1` wire DTOs of the news / events batch G (SPEC-0021 Amendment A7): `KALSHI` and
//! `POLY` (`market.prediction`), `N` (`news.security`, answered with the
//! [`crate::shp1::NewsBacklogResp`] of `TOP`), and `IPO`, `HALT` and `TREND`
//! (`market.events`).
//!
//! Every op is Desktop-only and answered from the host's in-memory display references
//! (never persisted). Every value carries its capture time (`known_at`, Rule D3); a
//! piece captured after the request's `as_of` is withheld. Re-exported by
//! [`crate::shp1`].

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::shp1::MonitorSourceDto;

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

fn short(v: Option<&String>, max: usize) -> bool {
    v.is_none_or(|s| s.len() <= max)
}

// ------------------------------------------------------------- prediction markets

/// `market.prediction`: prediction-market listings, books and price history (`KALSHI`,
/// `POLY`).
pub const OP_MARKET_PREDICTION: &str = "market.prediction";
/// Venues of `market.prediction`.
pub const PREDICTION_VENUES: [&str; 2] = ["kalshi", "polymarket"];
/// The unified board's pseudo-venue (`PRED`, SPEC-0036): the `markets` view over every
/// venue at once, each row tagged with its venue.
pub const PREDICTION_ALL: &str = "all";
/// Views of `market.prediction`.
pub const PREDICTION_VIEWS: [&str; 3] = ["markets", "book", "history"];
/// Categories of the `markets` view (curated per venue, PersonalBB `predmkt.CATS`).
pub const PREDICTION_CATEGORIES: [&str; 8] = [
    "TOP", "FED", "INFL", "ECON", "BRAZIL", "POLITICS", "GEO", "CRYPTO",
];
/// Ranges of the `history` view.
pub const PREDICTION_RANGES: [&str; 4] = ["1D", "1W", "1M", "MAX"];
/// Most market (outcome) rows one listing carries.
pub const MAX_PREDICTION_MARKETS: usize = 600;
/// Most book levels per side.
pub const MAX_PREDICTION_LEVELS: usize = 100;
/// Most history points.
pub const MAX_PREDICTION_POINTS: usize = 2_000;

/// A venue key (Kalshi ticker, Polymarket CLOB token id): 1–100 of `A-Z a-z 0-9 . _ -`.
#[must_use]
pub fn is_prediction_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 100
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// `market.prediction` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PredictionReq {
    /// One of [`PREDICTION_VENUES`], or [`PREDICTION_ALL`] with the `markets` view.
    pub venue: String,
    /// One of [`PREDICTION_VIEWS`].
    pub view: String,
    /// `book` / `history`: the market's book key (Kalshi ticker, Polymarket YES token).
    #[serde(default)]
    pub key: Option<String>,
    /// `markets`: one of [`PREDICTION_CATEGORIES`] (default `TOP`).
    #[serde(default)]
    pub category: Option<String>,
    /// `markets`: folded words every row must hold; empty = no filter.
    #[serde(default)]
    pub query: Option<String>,
    /// `history`: one of [`PREDICTION_RANGES`] (default `1M`).
    #[serde(default)]
    pub range: Option<String>,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl PredictionReq {
    /// Checks the venue, view and arguments and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        let all = self.venue == PREDICTION_ALL && self.view == "markets";
        if !all && !PREDICTION_VENUES.contains(&self.venue.as_str()) {
            return Err(wire_error("shp1 prediction: unsupported venue"));
        }
        if !PREDICTION_VIEWS.contains(&self.view.as_str()) {
            return Err(wire_error("shp1 prediction: unsupported view"));
        }
        if self.view != "markets" && !self.key.as_deref().is_some_and(is_prediction_key) {
            return Err(wire_error("shp1 prediction: bad key"));
        }
        if let Some(c) = &self.category {
            if !c.is_empty() && !PREDICTION_CATEGORIES.contains(&c.as_str()) {
                return Err(wire_error("shp1 prediction: unsupported category"));
            }
        }
        if let Some(r) = &self.range {
            if !r.is_empty() && !PREDICTION_RANGES.contains(&r.as_str()) {
                return Err(wire_error("shp1 prediction: unsupported range"));
            }
        }
        if !short(self.query.as_ref(), 128) {
            return Err(wire_error("shp1 prediction: query too long"));
        }
        parse_as_of(&self.as_of, "shp1 prediction: as_of must be RFC 3339")
    }
}

/// One tradable outcome (a YES contract) and its event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PredictionMarketDto {
    /// Event id (Kalshi event ticker, Polymarket event id).
    pub event_id: String,
    pub event_title: String,
    /// Market id (Kalshi market ticker, Polymarket market id).
    pub market_id: String,
    /// Outcome label (`yes_sub_title`, `groupItemTitle`, or the question).
    pub outcome: String,
    /// Venue category or tag label.
    pub category: Option<String>,
    /// Implied probability `0..=1`: the midpoint while the spread is at most 10 cents, else
    /// the last trade.
    pub probability: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    /// Probability change over 24 h (`0..=1` points).
    pub change_24h: Option<f64>,
    pub volume: Option<f64>,
    pub volume_24h: Option<f64>,
    pub liquidity: Option<f64>,
    pub open_interest: Option<f64>,
    /// `contracts` (Kalshi, US$1 notional) or `usd` (Polymarket).
    pub volume_unit: String,
    /// Close time, RFC 3339.
    pub close_time: Option<String>,
    /// Venue page of the event.
    pub url: Option<String>,
    /// Key of `book` / `history` (Kalshi ticker, Polymarket YES token); `None` = no book.
    pub book_key: Option<String>,
    /// The row's venue (always set by the host; additive, `PRED`).
    #[serde(default)]
    pub venue: Option<String>,
    /// 24 h volume in US$ notional: Polymarket's own figure, Kalshi contracts × the
    /// contract price (each contract pays US$1). Ranks the unified board (`PRED`).
    #[serde(default)]
    pub volume_24h_usd: Option<f64>,
}

/// One book level (probability price, size in contracts or shares).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PredictionLevelDto {
    pub price: f64,
    pub size: f64,
}

/// One history point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PredictionPointDto {
    /// Unix seconds.
    pub at: i64,
    /// Probability `0..=1`.
    pub probability: f64,
}

/// `market.prediction` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PredictionResp {
    pub venue: String,
    pub view: String,
    pub refreshing: bool,
    pub source: MonitorSourceDto,
    /// `markets`: the category served.
    pub category: Option<String>,
    /// `markets`: rows, by 24 h volume descending.
    pub markets: Vec<PredictionMarketDto>,
    /// `book`: YES bids, best first.
    pub bids: Vec<PredictionLevelDto>,
    /// `book`: YES asks, best first.
    pub asks: Vec<PredictionLevelDto>,
    /// `history`: oldest first.
    pub history: Vec<PredictionPointDto>,
    /// Venue [`PREDICTION_ALL`]: one source block per venue (`source` names it).
    #[serde(default)]
    pub venues: Vec<MonitorSourceDto>,
}

impl PredictionResp {
    /// Bounds and number checks (probabilities within `0..=1`).
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.markets.len() > MAX_PREDICTION_MARKETS
            || self.bids.len() > MAX_PREDICTION_LEVELS
            || self.asks.len() > MAX_PREDICTION_LEVELS
            || self.history.len() > MAX_PREDICTION_POINTS
        {
            return Err(wire_error("shp1 prediction: too many rows"));
        }
        let unit = |v: Option<f64>| v.is_none_or(|p| p.is_finite() && (0.0..=1.0).contains(&p));
        let ok = self.markets.iter().all(|m| {
            unit(m.probability)
                && unit(m.bid)
                && unit(m.ask)
                && unit(m.last)
                && all_finite(&[
                    m.change_24h,
                    m.volume,
                    m.volume_24h,
                    m.liquidity,
                    m.open_interest,
                ])
        }) && self
            .bids
            .iter()
            .chain(&self.asks)
            .all(|l| unit(Some(l.price)) && l.size.is_finite())
            && self.history.iter().all(|p| unit(Some(p.probability)));
        if !ok {
            return Err(wire_error("shp1 prediction: bad number"));
        }
        Ok(())
    }
}

// ------------------------------------------------------------------- security news

/// `news.security`: news of one security (`N`), answered with a `NewsBacklogResp`.
pub const OP_NEWS_SECURITY: &str = "news.security";

/// `news.security` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsSecurityReq {
    /// Plain symbol (`AAPL`, `PETR4.SA`).
    pub symbol: String,
    /// The panel's canonical FIGI, stamped on every item when present.
    #[serde(default)]
    pub figi: Option<String>,
    /// `1..=500`.
    pub limit: u32,
    pub as_of: String,
}

impl NewsSecurityReq {
    /// Checks the symbol and limit and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !crate::derivs_wire::is_plain_symbol(&self.symbol) {
            return Err(wire_error("shp1 news_security: bad symbol"));
        }
        if self.limit == 0 || self.limit > crate::shp1::MAX_NEWS_BACKLOG_LIMIT {
            return Err(wire_error("shp1 news_security: limit must be 1..=500"));
        }
        if !short(self.figi.as_ref(), 32) {
            return Err(wire_error("shp1 news_security: bad figi"));
        }
        parse_as_of(&self.as_of, "shp1 news_security: as_of must be RFC 3339")
    }
}

// ------------------------------------------------------------ IPO / HALT / TREND

/// `market.events`: the IPO calendar (`IPO`), trading halts (`HALT`) and trending
/// tickers (`TREND`).
pub const OP_MARKET_EVENTS: &str = "market.events";
/// Kinds of `market.events`.
pub const EVENT_KINDS: [&str; 3] = ["ipo", "halts", "trending"];
/// Most rows of one answer.
pub const MAX_EVENT_ROWS: usize = 1_000;

/// `market.events` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsReq {
    /// One of [`EVENT_KINDS`].
    pub kind: String,
    pub as_of: String,
}

impl EventsReq {
    /// Checks the kind and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !EVENT_KINDS.contains(&self.kind.as_str()) {
            return Err(wire_error("shp1 events: unsupported kind"));
        }
        parse_as_of(&self.as_of, "shp1 events: as_of must be RFC 3339")
    }
}

/// One IPO deal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IpoDto {
    /// `priced`, `upcoming`, `filed` or `withdrawn`.
    pub status: String,
    pub symbol: Option<String>,
    pub company: String,
    pub exchange: Option<String>,
    /// Price, or the midpoint of a price range.
    pub price: Option<f64>,
    /// The price range text as published (`"14.00-16.00"`).
    pub price_range: Option<String>,
    pub shares: Option<f64>,
    /// Offer amount (US$).
    pub amount: Option<f64>,
    /// The status date (priced, expected, filed or withdrawn), `YYYY-MM-DD`.
    pub date: Option<String>,
}

/// One trading halt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HaltDto {
    pub symbol: String,
    pub name: Option<String>,
    pub market: Option<String>,
    /// Halt reason code (`T1`, `LUDP`, `H10`, ...).
    pub reason: String,
    /// Halt instant, RFC 3339 (New York wall clock converted with DST).
    pub halted_at: Option<String>,
    /// Resumption trade instant, RFC 3339 (`None` while not scheduled).
    pub resumed_at: Option<String>,
    /// Resumption quote instant, RFC 3339.
    pub resume_quote_at: Option<String>,
}

/// One trending ticker with its quote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrendDto {
    /// Rank, 1 = most trending.
    pub rank: u32,
    pub symbol: String,
    pub name: Option<String>,
    pub price: Option<f64>,
    /// Day change (fraction).
    pub change_pct: Option<f64>,
    pub volume: Option<f64>,
    pub market_cap: Option<f64>,
    pub currency: Option<String>,
}

/// `market.events` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsResp {
    pub kind: String,
    pub refreshing: bool,
    pub source: MonitorSourceDto,
    pub ipos: Vec<IpoDto>,
    pub halts: Vec<HaltDto>,
    pub trending: Vec<TrendDto>,
}

impl EventsResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.ipos.len() > MAX_EVENT_ROWS
            || self.halts.len() > MAX_EVENT_ROWS
            || self.trending.len() > MAX_EVENT_ROWS
        {
            return Err(wire_error("shp1 events: too many rows"));
        }
        let ok = self
            .ipos
            .iter()
            .all(|r| all_finite(&[r.price, r.shares, r.amount]))
            && self
                .trending
                .iter()
                .all(|r| all_finite(&[r.price, r.change_pct, r.volume, r.market_cap]));
        if !ok {
            return Err(wire_error("shp1 events: non-finite number"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const AS_OF: &str = "2026-12-08T18:00:00Z";

    fn pred(venue: &str, view: &str, key: Option<&str>) -> PredictionReq {
        PredictionReq {
            venue: venue.into(),
            view: view.into(),
            key: key.map(str::to_owned),
            category: None,
            query: None,
            range: None,
            as_of: AS_OF.into(),
        }
    }

    #[test]
    fn prediction_requests_validate() {
        assert!(pred("kalshi", "markets", None).validate().is_ok());
        assert!(pred("polymarket", "book", Some("123456"))
            .validate()
            .is_ok());
        assert!(pred("kalshi", "history", Some("KXFED-25DEC-T4.25"))
            .validate()
            .is_ok());
        assert!(pred("other", "markets", None).validate().is_err());
        // The unified board (PRED): `all` takes the markets view only.
        assert!(pred("all", "markets", None).validate().is_ok());
        assert!(pred("all", "book", Some("123456")).validate().is_err());
        assert!(pred("kalshi", "trades", None).validate().is_err());
        assert!(pred("kalshi", "book", None).validate().is_err());
        assert!(pred("kalshi", "book", Some("a/b")).validate().is_err());
        let mut bad = pred("kalshi", "markets", None);
        bad.category = Some("SPORTS".into());
        assert!(bad.validate().is_err());
        bad.category = Some("FED".into());
        bad.range = Some("5Y".into());
        assert!(bad.validate().is_err());
    }

    #[test]
    fn prediction_response_rejects_probabilities_outside_unit_interval() {
        let mut resp = PredictionResp {
            venue: "kalshi".into(),
            view: "book".into(),
            refreshing: false,
            source: MonitorSourceDto {
                state: crate::shp1::IndexRowState::Live,
                reason: None,
                source: Some("kalshi".into()),
                personal_use: true,
                known_at: Some(AS_OF.into()),
                delay_minutes: None,
            },
            category: None,
            markets: Vec::new(),
            bids: vec![PredictionLevelDto {
                price: 0.4,
                size: 10.0,
            }],
            asks: Vec::new(),
            history: Vec::new(),
            venues: Vec::new(),
        };
        assert!(resp.validate().is_ok());
        resp.bids[0].price = 1.2;
        assert!(resp.validate().is_err());
    }

    #[test]
    fn security_and_events_requests_validate() {
        let n = NewsSecurityReq {
            symbol: "PETR4.SA".into(),
            figi: None,
            limit: 100,
            as_of: AS_OF.into(),
        };
        assert!(n.validate().is_ok());
        assert!(NewsSecurityReq {
            symbol: "bad sym".into(),
            ..n.clone()
        }
        .validate()
        .is_err());
        assert!(NewsSecurityReq { limit: 0, ..n }.validate().is_err());
        for kind in EVENT_KINDS {
            let req = EventsReq {
                kind: kind.into(),
                as_of: AS_OF.into(),
            };
            assert!(req.validate().is_ok());
        }
        let bad = EventsReq {
            kind: "spacs".into(),
            as_of: AS_OF.into(),
        };
        assert!(bad.validate().is_err());
    }
}
