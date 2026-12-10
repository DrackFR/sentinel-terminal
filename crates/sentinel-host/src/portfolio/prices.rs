//! Prices of the portfolio views: two years of daily closes and the last price of a
//! ticker, and the look-through holdings of a fund. Display references kept in memory
//! ([`Keyed`]), never persisted.
//!
//! | Ticker | Source |
//! |---|---|
//! | B3 code (`PETR4`, `BOVA11`, `PETR4.SA`) | brapi Pro `/api/quote/{t}?range=2y&interval=1d` (keyed, the vault's key) |
//! | anything else, or B3 without brapi | Yahoo daily chart (personal use, only while that setting is on) |
//! | fund holdings (`LOOK`) | brapi Pro `/api/v2/funds/holdings?view=lookthrough` |
//!
//! Rule D3: a close of day `D` counts as known from `D` 22:00 UTC (after the B3 and US
//! closes); the live last price is used only when it was captured at or before `as_of`.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{MISSING_CREDENTIAL, NO_SOURCE, STORAGE, VAULT_LOCKED};
use sentinel_core::ProviderId;
use sentinel_providers::brapi::v2::{BrapiV2, BRAPI_API};
use sentinel_providers::personal::yahoo::{Yahoo, YahooDailyRange};
use sentinel_providers::{HttpGateway, ProviderError, SecretString};
use serde_json::Value;

use crate::clock::{rfc3339, HostClock};
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::market::keyed::Keyed;
use crate::vault::VaultHost;

const EVERY: SignedDuration = SignedDuration::from_mins(30);
const HOLDINGS_EVERY: SignedDuration = SignedDuration::from_hours(6);
const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// The connectors (`None` = no source, e.g. a test).
#[derive(Default)]
pub struct PriceSources {
    /// The registry's brapi gateway (the key is read from the vault per fetch).
    pub brapi: Option<Arc<HttpGateway>>,
    /// brapi API root (tests point it at the fake transport's host).
    pub brapi_base: Option<String>,
    /// Personal-use Yahoo (`Some` only while that setting is on).
    pub yahoo: Option<Arc<Yahoo>>,
}

/// Daily history of one ticker.
#[derive(Debug, Clone, Default)]
pub struct Hist {
    /// Ascending (day, close).
    pub closes: Vec<(Date, f64)>,
    pub last: Option<f64>,
    pub last_day: Option<Date>,
    pub currency: Option<String>,
    pub name: Option<String>,
}

/// A ticker's prices as seen at a cutoff.
#[derive(Debug, Clone)]
pub struct Priced {
    pub ticker: String,
    /// Closes known at the cutoff.
    pub closes: Vec<(Date, f64)>,
    /// Last price known at the cutoff and its day.
    pub last: Option<(f64, Date)>,
    pub currency: String,
    pub name: Option<String>,
    /// `brapi` or `yahoo`.
    pub source: &'static str,
    pub personal_use: bool,
    pub known_at: Option<Timestamp>,
    /// Why there is no price.
    pub error: Option<&'static str>,
}

impl Priced {
    /// The close on or before `day`.
    #[must_use]
    pub fn close_on(&self, day: Date) -> Option<f64> {
        let i = self.closes.partition_point(|(d, _)| *d <= day);
        i.checked_sub(1).map(|i| self.closes[i].1)
    }
}

/// One final holding of a fund.
#[derive(Debug, Clone)]
pub struct Holding {
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub asset_class: Option<String>,
    pub sector: Option<String>,
    pub country: Option<String>,
    /// Fraction of the fund.
    pub weight: f64,
}

/// A fund opened to its final assets.
#[derive(Debug, Clone, Default)]
pub struct FundLook {
    pub name: Option<String>,
    pub reference_date: Option<String>,
    pub holdings: Vec<Holding>,
}

/// The price book.
pub struct PriceBook {
    clock: Arc<dyn HostClock>,
    src: PriceSources,
    vault: Arc<VaultHost>,
    brapi_hist: Arc<Keyed<Hist>>,
    yahoo_hist: Arc<Keyed<Hist>>,
    holdings: Arc<Keyed<FundLook>>,
}

impl std::fmt::Debug for PriceBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PriceBook")
            .field("brapi", &self.src.brapi.is_some())
            .field("yahoo", &self.src.yahoo.is_some())
            .finish_non_exhaustive()
    }
}

/// A B3 code (`PETR4`, `BOVA11`, `PETR4.SA`) without the `.SA` suffix.
#[must_use]
pub fn b3_code(ticker: &str) -> Option<&str> {
    let t = ticker.strip_suffix(".SA").unwrap_or(ticker);
    let b = t.as_bytes();
    ((5..=7).contains(&b.len())
        && b[..4].iter().all(u8::is_ascii_alphanumeric)
        && b[4..].iter().all(u8::is_ascii_digit))
    .then_some(t)
}

/// The instant a close of `day` is public (22:00 UTC).
#[must_use]
pub fn close_known_at(day: Date) -> Option<Timestamp> {
    day.at(22, 0, 0, 0).in_tz("UTC").ok().map(|z| z.timestamp())
}

fn upstream(e: &ProviderError) -> &'static str {
    match e {
        ProviderError::Status { status: 404, .. } => "NOT_FOUND",
        ProviderError::Status {
            status: 401 | 403, ..
        } => "UNAUTHORIZED",
        ProviderError::Parse { .. } => "BAD_PAYLOAD",
        _ => sentinel_core::shp1::UPSTREAM,
    }
}

fn day_of_secs(secs: i64) -> Option<Date> {
    Timestamp::from_second(secs).ok().map(|t| {
        t.to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::offset(-3)))
            .date()
    })
}

/// Parses a brapi `/api/quote` answer (first result).
fn parse_brapi_quote(body: &[u8]) -> Result<Hist, &'static str> {
    let v: Value = serde_json::from_slice(body).map_err(|_| "BAD_PAYLOAD")?;
    let r = v
        .get("results")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .ok_or("NOT_FOUND")?;
    let mut closes: Vec<(Date, f64)> = r
        .get("historicalDataPrice")
        .and_then(Value::as_array)
        .map(|bars| {
            bars.iter()
                .filter_map(|b| {
                    let day = day_of_secs(b.get("date")?.as_i64()?)?;
                    let c = b
                        .get("close")?
                        .as_f64()
                        .filter(|c| c.is_finite() && *c > 0.0)?;
                    Some((day, c))
                })
                .collect()
        })
        .unwrap_or_default();
    closes.sort_by_key(|(d, _)| *d);
    closes.dedup_by_key(|(d, _)| *d);
    let last = r
        .get("regularMarketPrice")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite() && *c > 0.0);
    let last_day = r
        .get("regularMarketTime")
        .and_then(Value::as_str)
        .and_then(|s| s.get(..10))
        .and_then(|s| s.parse::<Date>().ok());
    let text = |k: &str| {
        r.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(120).collect::<String>())
    };
    if closes.is_empty() && last.is_none() {
        return Err("NOT_FOUND");
    }
    Ok(Hist {
        closes,
        last,
        last_day,
        currency: text("currency"),
        name: text("longName").or_else(|| text("shortName")),
    })
}

/// Parses a brapi `/api/v2/funds/holdings` answer (first fund).
fn parse_holdings(body: &[u8]) -> Result<FundLook, &'static str> {
    let v: Value = serde_json::from_slice(body).map_err(|_| "BAD_PAYLOAD")?;
    let f = v
        .get("funds")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .ok_or("NOT_FOUND")?;
    let text = |x: &Value, k: &str| {
        x.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(120).collect::<String>())
    };
    let holdings: Vec<Holding> = f
        .get("holdings")
        .and_then(Value::as_array)
        .map(|hs| {
            hs.iter()
                .filter_map(|h| {
                    let w = h.get("weightPercent")?.as_f64().filter(|w| w.is_finite())?;
                    Some(Holding {
                        symbol: text(h, "symbol").map(|s| s.to_ascii_uppercase()),
                        name: text(h, "name"),
                        asset_class: text(h, "assetClass"),
                        sector: text(h, "sector"),
                        country: text(h, "country"),
                        weight: w / 100.0,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if holdings.is_empty() {
        return Err("NOT_FOUND");
    }
    Ok(FundLook {
        name: text(f, "name"),
        reference_date: text(f, "referenceDate").map(|s| s.chars().take(10).collect()),
        holdings,
    })
}

impl PriceBook {
    pub(crate) fn new(clock: Arc<dyn HostClock>, src: PriceSources, vault: Arc<VaultHost>) -> Self {
        Self {
            brapi_hist: Keyed::new(Arc::clone(&clock), EVERY, RETRY, 256),
            yahoo_hist: Keyed::new(Arc::clone(&clock), EVERY, RETRY, 256),
            holdings: Keyed::new(Arc::clone(&clock), HOLDINGS_EVERY, RETRY, 64),
            clock,
            src,
            vault,
        }
    }

    /// `true` while the personal-use Yahoo source is on.
    #[must_use]
    pub fn has_yahoo(&self) -> bool {
        self.src.yahoo.is_some()
    }

    async fn brapi(&self) -> Result<BrapiV2, &'static str> {
        let Some(gateway) = &self.src.brapi else {
            return Err(NO_SOURCE);
        };
        let pid = ProviderId::new("brapi").map_err(|_| STORAGE)?;
        let key = match self.vault.get_secret_internal(&pid, API_KEY).await {
            Ok(Some(key)) => key,
            Ok(None) => return Err(MISSING_CREDENTIAL),
            Err(HostError::VaultLocked) => return Err(VAULT_LOCKED),
            Err(_) => return Err(STORAGE),
        };
        let trimmed = key.expose_secret().trim();
        if trimmed.is_empty() {
            return Err(MISSING_CREDENTIAL);
        }
        Ok(BrapiV2::new(
            Arc::clone(gateway),
            SecretString::new(trimmed),
            self.src.brapi_base.as_deref().unwrap_or(BRAPI_API),
        ))
    }

    /// The prices of `ticker` as known at `as_of`.
    pub async fn priced(&self, ticker: &str, as_of: Timestamp) -> Priced {
        let mut out = Priced {
            ticker: ticker.to_owned(),
            closes: Vec::new(),
            last: None,
            currency: "BRL".to_owned(),
            name: None,
            source: "brapi",
            personal_use: false,
            known_at: None,
            error: None,
        };
        let b3 = b3_code(ticker);
        let mut brapi_error = None;
        if let Some(code) = b3 {
            match self.brapi().await {
                Ok(client) => {
                    let owned = code.to_owned();
                    let snap = self
                        .brapi_hist
                        .get(code, move || async move {
                            let body = client
                                .get(
                                    &format!("quote/{owned}"),
                                    &[("range", "2y".to_owned()), ("interval", "1d".to_owned())],
                                )
                                .await
                                .map_err(|e| upstream(&e))?;
                            parse_brapi_quote(&body)
                        })
                        .await;
                    match &snap.value {
                        Some((h, at)) => {
                            self.fill(&mut out, h, *at, as_of);
                            return out;
                        }
                        None => brapi_error = Some(snap.error.unwrap_or("PENDING")),
                    }
                }
                Err(code) => brapi_error = Some(code),
            }
        }
        if let Some(yahoo) = self.src.yahoo.clone() {
            let symbol = match b3 {
                Some(code) => format!("{code}.SA"),
                None => ticker.strip_suffix(".US").unwrap_or(ticker).to_owned(),
            };
            let key = symbol.clone();
            let snap = self
                .yahoo_hist
                .get(&key, move || async move {
                    let o = yahoo
                        .fetch_daily_chart(&symbol, YahooDailyRange::Year2)
                        .await
                        .map_err(|e| upstream(&e))?;
                    let mut closes: Vec<(Date, f64)> = o
                        .bars
                        .iter()
                        .filter(|b| b.close.is_finite() && b.close > 0.0)
                        .filter_map(|b| {
                            let ts = Timestamp::from_nanosecond(i128::from(b.timestamp_ns)).ok()?;
                            Some((
                                ts.to_zoned_datetime(jiff::tz::TimeZone::UTC).date(),
                                b.close,
                            ))
                        })
                        .collect();
                    closes.sort_by_key(|(d, _)| *d);
                    closes.dedup_by_key(|(d, _)| *d);
                    Ok(Hist {
                        closes,
                        last: o.meta.regular_market_price,
                        last_day: o.meta.regular_market_date,
                        currency: o.meta.currency.clone(),
                        name: Some(o.meta.name.clone()).filter(|n| !n.is_empty()),
                    })
                })
                .await;
            out.source = "yahoo";
            out.personal_use = true;
            match &snap.value {
                Some((h, at)) => self.fill(&mut out, h, *at, as_of),
                None => out.error = Some(snap.error.unwrap_or("PENDING")),
            }
            return out;
        }
        out.error = Some(brapi_error.unwrap_or(NO_SOURCE));
        out
    }

    fn fill(&self, out: &mut Priced, h: &Hist, captured: Timestamp, as_of: Timestamp) {
        out.closes = h
            .closes
            .iter()
            .copied()
            .filter(|(d, _)| close_known_at(*d).is_some_and(|k| k <= as_of))
            .collect();
        let live = (captured <= as_of)
            .then(|| {
                h.last.map(|p| {
                    (
                        p,
                        h.last_day.unwrap_or_else(|| {
                            captured.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()
                        }),
                    )
                })
            })
            .flatten();
        out.last = live.or_else(|| out.closes.last().map(|(d, c)| (*c, *d)));
        out.currency = h
            .currency
            .clone()
            .map(|c| c.to_ascii_uppercase())
            .unwrap_or_else(|| "BRL".to_owned());
        out.name = h.name.clone();
        out.known_at = Some(captured.min(as_of));
        if out.last.is_none() {
            out.error = Some(crate::market::NOT_KNOWN_AS_OF);
        }
    }

    /// Prices of many tickers, fetched concurrently.
    pub async fn priced_many(
        self: &Arc<Self>,
        tickers: &[String],
        as_of: Timestamp,
    ) -> Vec<Priced> {
        let mut set = tokio::task::JoinSet::new();
        for (i, t) in tickers.iter().enumerate() {
            let this = Arc::clone(self);
            let t = t.clone();
            set.spawn(async move { (i, this.priced(&t, as_of).await) });
        }
        let mut out: Vec<Option<Priced>> = vec![None; tickers.len()];
        while let Some(done) = set.join_next().await {
            if let Ok((i, p)) = done {
                out[i] = Some(p);
            }
        }
        out.into_iter()
            .zip(tickers)
            .map(|(p, t)| {
                p.unwrap_or_else(|| Priced {
                    ticker: t.clone(),
                    closes: Vec::new(),
                    last: None,
                    currency: "BRL".to_owned(),
                    name: None,
                    source: "brapi",
                    personal_use: false,
                    known_at: None,
                    error: Some(STORAGE),
                })
            })
            .collect()
    }

    /// The BRL value of one unit of `currency` at `as_of` (Yahoo `XXXBRL=X`, personal use),
    /// or the reason there is none.
    pub async fn fx_to_brl(
        &self,
        currency: &str,
        as_of: Timestamp,
    ) -> Result<(f64, Date), &'static str> {
        if currency == "BRL" {
            return Ok((
                1.0,
                self.clock
                    .now()
                    .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                    .date(),
            ));
        }
        if self.src.yahoo.is_none() {
            return Err(NO_SOURCE);
        }
        let p = self.priced(&format!("{currency}BRL=X"), as_of).await;
        p.last.ok_or(p.error.unwrap_or(NO_SOURCE))
    }

    /// A fund opened to its final assets (brapi look-through), the capture time, or why
    /// not.
    pub async fn fund_look(
        &self,
        symbol: &str,
        as_of: Timestamp,
    ) -> Result<(Arc<FundLook>, Timestamp), &'static str> {
        let client = self.brapi().await?;
        let owned = symbol.to_owned();
        let snap = self
            .holdings
            .get(symbol, move || async move {
                let body = client
                    .get(
                        "v2/funds/holdings",
                        &[
                            ("symbols", owned),
                            ("view", "lookthrough".to_owned()),
                            ("limit", "500".to_owned()),
                        ],
                    )
                    .await
                    .map_err(|e| upstream(&e))?;
                parse_holdings(&body)
            })
            .await;
        match snap.value {
            Some((v, at)) if at <= as_of => Ok((v, at)),
            Some(_) => Err(crate::market::NOT_KNOWN_AS_OF),
            None => Err(snap.error.unwrap_or("PENDING")),
        }
    }

    /// RFC 3339 of now (record times).
    #[must_use]
    pub fn now_text(&self) -> String {
        rfc3339(self.clock.now())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn b3_codes_and_close_times() {
        assert_eq!(b3_code("PETR4"), Some("PETR4"));
        assert_eq!(b3_code("BOVA11.SA"), Some("BOVA11"));
        assert_eq!(b3_code("AAPL"), None);
        let d: Date = "2026-12-09".parse().unwrap();
        assert_eq!(
            close_known_at(d).unwrap().to_string(),
            "2026-12-09T22:00:00Z"
        );
    }

    #[test]
    fn brapi_quote_parses_history() {
        let body = serde_json::json!({ "results": [{
            "symbol": "PETR4", "currency": "BRL", "longName": "Petro",
            "regularMarketPrice": 31.0, "regularMarketTime": "2026-12-10T15:00:00.000Z",
            "historicalDataPrice": [
                { "date": 1_765_400_400, "close": 30.0 },
                { "date": 1_765_314_000, "close": 29.0 }
            ]
        }]});
        let h = parse_brapi_quote(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert_eq!(h.closes.len(), 2);
        assert!(h.closes[0].0 < h.closes[1].0);
        assert_eq!(h.last, Some(31.0));
        assert!(parse_brapi_quote(b"{\"results\":[]}").is_err());
    }
}
