//! One security across venues behind the Desktop-only `market.all_quotes` op (SPEC-0021
//! Amendment A5, `ALLQ`).
//!
//! * **Crypto** (free, keyless venue REST, the `CRYP` endpoints): the Binance spot index
//!   and USD-M perpetual of `<COIN>USDT` (`premiumIndex`, every symbol in one request) and
//!   the Hyperliquid perpetual (`metaAndAssetCtxs`), every 15 s.
//! * **Equities** (personal-use Yahoo, only while personal-use sources are on): the
//!   primary listing plus the cross-listings Sentinel knows (B3 shares ↔ NYSE ADRs with
//!   their ratio, US shares ↔ B3 BDRs without a ratio), one batched quote with `USDBRL=X`
//!   every 60 s.
//!
//! In memory only (display references, never persisted). Rule D3: every piece carries
//! its capture time and a piece captured after the request's `as_of` is withheld.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    AllQuotesReq, AllQuotesResp, IndexRowState, VenueQuoteDto, INVALID_ARGUMENT, NO_SOURCE,
};
use sentinel_providers::personal::yahoo::{Yahoo, YahooBatchQuote};
use sentinel_providers::stream::perps::rest::{
    BinanceRest, HlAssetCtx, HyperliquidRest, PremiumIndex,
};
use tokio::sync::watch;

use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

const CRYPTO_EVERY: SignedDuration = SignedDuration::from_secs(15);
const FUNDING_INFO_EVERY: SignedDuration = SignedDuration::from_hours(1);
const EQUITY_EVERY: SignedDuration = SignedDuration::from_secs(60);
const COLD_WAIT: Duration = Duration::from_secs(6);
const MAX_EQUITY_ENTRIES: usize = 16;
const DEFAULT_FUNDING_SECS: u32 = 8 * 3_600;
const USD_BRL: &str = "USDBRL=X";

/// One line of a cross-listing group.
#[derive(Debug, Clone, Copy)]
pub struct Listing {
    /// Yahoo symbol.
    pub symbol: &'static str,
    /// `B3`, `NYSE`, `NASDAQ`.
    pub venue: &'static str,
    /// `primary`, `adr` or `bdr`.
    pub kind: &'static str,
    /// Primary shares per unit (ADR ratio); `None` when unknown (BDRs).
    pub shares_per_unit: Option<f64>,
}

const fn line(
    symbol: &'static str,
    venue: &'static str,
    kind: &'static str,
    shares_per_unit: Option<f64>,
) -> Listing {
    Listing {
        symbol,
        venue,
        kind,
        shares_per_unit,
    }
}

/// Curated cross-listing groups (primary first). ADR ratios are the depositary ratios
/// (shares per ADR); BDR ratios change and are left unknown.
pub const CROSS_LISTINGS: [&[Listing]; 14] = [
    &[
        line("PETR4.SA", "B3", "primary", Some(1.0)),
        line("PBR-A", "NYSE", "adr", Some(2.0)),
    ],
    &[
        line("PETR3.SA", "B3", "primary", Some(1.0)),
        line("PBR", "NYSE", "adr", Some(2.0)),
    ],
    &[
        line("VALE3.SA", "B3", "primary", Some(1.0)),
        line("VALE", "NYSE", "adr", Some(1.0)),
    ],
    &[
        line("ITUB4.SA", "B3", "primary", Some(1.0)),
        line("ITUB", "NYSE", "adr", Some(1.0)),
    ],
    &[
        line("BBDC4.SA", "B3", "primary", Some(1.0)),
        line("BBD", "NYSE", "adr", Some(1.0)),
    ],
    &[
        line("ABEV3.SA", "B3", "primary", Some(1.0)),
        line("ABEV", "NYSE", "adr", Some(1.0)),
    ],
    &[
        line("GGBR4.SA", "B3", "primary", Some(1.0)),
        line("GGB", "NYSE", "adr", Some(1.0)),
    ],
    &[
        line("SBSP3.SA", "B3", "primary", Some(1.0)),
        line("SBS", "NYSE", "adr", Some(1.0)),
    ],
    &[
        line("AAPL", "NASDAQ", "primary", Some(1.0)),
        line("AAPL34.SA", "B3", "bdr", None),
    ],
    &[
        line("MSFT", "NASDAQ", "primary", Some(1.0)),
        line("MSFT34.SA", "B3", "bdr", None),
    ],
    &[
        line("NVDA", "NASDAQ", "primary", Some(1.0)),
        line("NVDC34.SA", "B3", "bdr", None),
    ],
    &[
        line("AMZN", "NASDAQ", "primary", Some(1.0)),
        line("AMZO34.SA", "B3", "bdr", None),
    ],
    &[
        line("GOOGL", "NASDAQ", "primary", Some(1.0)),
        line("GOGL34.SA", "B3", "bdr", None),
    ],
    &[
        line("TSLA", "NASDAQ", "primary", Some(1.0)),
        line("TSLA34.SA", "B3", "bdr", None),
    ],
];

/// The curated cross-listing group of `symbol` (any of its lines, with or without
/// `.SA`); empty when Sentinel knows none.
#[must_use]
pub fn listings_of(symbol: &str) -> Vec<Listing> {
    let bare = symbol.trim_end_matches(".SA");
    CROSS_LISTINGS
        .iter()
        .find(|group| {
            group
                .iter()
                .any(|l| l.symbol.trim_end_matches(".SA") == bare)
        })
        .map(|group| group.to_vec())
        .unwrap_or_default()
}

#[derive(Debug, Default)]
struct CryptoCache {
    premium: Option<Result<(Vec<PremiumIndex>, Timestamp), &'static str>>,
    hl: Option<Result<(Vec<HlAssetCtx>, Timestamp), &'static str>>,
    funding_secs: HashMap<String, u32>,
    next: Option<Timestamp>,
    next_funding_info: Option<Timestamp>,
    refreshing: bool,
}

#[derive(Debug)]
struct EquityEntry {
    quotes: Option<Result<(Vec<YahooBatchQuote>, Timestamp), &'static str>>,
    next: Option<Timestamp>,
    refreshing: bool,
}

#[derive(Debug, Default)]
struct Cache {
    crypto: CryptoCache,
    equity: HashMap<String, EquityEntry>,
}

/// The `market.all_quotes` service.
pub struct AllQuotesService {
    clock: Arc<dyn HostClock>,
    binance: Option<BinanceRest>,
    hyperliquid: Option<HyperliquidRest>,
    yahoo: Option<Arc<Yahoo>>,
    cache: Mutex<Cache>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for AllQuotesService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AllQuotesService")
            .field("binance", &self.binance.is_some())
            .field("hyperliquid", &self.hyperliquid.is_some())
            .field("yahoo", &self.yahoo.is_some())
            .finish_non_exhaustive()
    }
}

fn blank(venue: &str, instrument: &str, kind: &str) -> VenueQuoteDto {
    VenueQuoteDto {
        venue: venue.to_owned(),
        instrument: instrument.to_owned(),
        kind: kind.to_owned(),
        currency: None,
        state: IndexRowState::Unavailable,
        reason: None,
        source: None,
        personal_use: false,
        last: None,
        prev_close: None,
        mark: None,
        index_price: None,
        funding_8h: None,
        open_interest_usd: None,
        shares_per_unit: None,
        price_at: None,
        known_at: None,
        delay_minutes: None,
    }
}

/// The equity lines of a request: the curated group, else the symbol alone.
fn equity_lines(symbol: &str) -> Vec<(String, &'static str, &'static str, Option<f64>)> {
    let group = listings_of(symbol);
    if !group.is_empty() {
        return group
            .into_iter()
            .map(|l| (l.symbol.to_owned(), l.venue, l.kind, l.shares_per_unit))
            .collect();
    }
    let bare = symbol.trim_end_matches(".SA");
    let b3 = bare.len() >= 5
        && bare.len() <= 6
        && bare.bytes().take(4).all(|b| b.is_ascii_uppercase())
        && bare.bytes().skip(4).all(|b| b.is_ascii_digit());
    if b3 {
        vec![(format!("{bare}.SA"), "B3", "primary", Some(1.0))]
    } else {
        vec![(symbol.to_owned(), "US", "primary", Some(1.0))]
    }
}

impl AllQuotesService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        binance: Option<BinanceRest>,
        hyperliquid: Option<HyperliquidRest>,
        yahoo: Option<Arc<Yahoo>>,
    ) -> Self {
        Self {
            clock,
            binance,
            hyperliquid,
            yahoo,
            cache: Mutex::new(Cache::default()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump(&self) {
        self.progress.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Answers `market.all_quotes`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn quotes(
        self: &Arc<Self>,
        req: AllQuotesReq,
    ) -> Result<AllQuotesResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad symbol, class or as_of"))?;
        let crypto = req.asset_class == "crypto";
        if crypto && !req.symbol.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err((INVALID_ARGUMENT, "a coin is alphanumeric"));
        }
        let mut progress = self.progress.subscribe();
        let spawned = if crypto {
            self.maybe_refresh_crypto()
        } else {
            self.maybe_refresh_equity(&req.symbol)
        };
        if spawned && self.is_cold(crypto, &req.symbol) {
            let wait = async {
                while progress.changed().await.is_ok() {
                    if !self.is_cold(crypto, &req.symbol) {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(COLD_WAIT, wait).await;
        }
        Ok(if crypto {
            self.crypto_rows(&req.symbol, as_of)
        } else {
            self.equity_rows(&req.symbol, as_of)
        })
    }

    fn is_cold(&self, crypto: bool, symbol: &str) -> bool {
        let cache = self.lock();
        if crypto {
            let c = &cache.crypto;
            c.refreshing && c.premium.is_none() && c.hl.is_none()
        } else {
            cache
                .equity
                .get(symbol)
                .is_some_and(|e| e.refreshing && e.quotes.is_none())
        }
    }

    fn maybe_refresh_crypto(self: &Arc<Self>) -> bool {
        if self.binance.is_none() && self.hyperliquid.is_none() {
            return false;
        }
        let now = self.clock.now();
        let funding_info = {
            let mut cache = self.lock();
            let c = &mut cache.crypto;
            if c.refreshing || c.next.is_some_and(|n| now < n) {
                return false;
            }
            c.refreshing = true;
            self.binance.is_some() && c.next_funding_info.is_none_or(|n| now >= n)
        };
        let this = Arc::clone(self);
        tokio::spawn(async move {
            if funding_info {
                if let Some(b) = &this.binance {
                    let result = b.funding_intervals().await;
                    let now = this.clock.now();
                    let mut cache = this.lock();
                    cache.crypto.next_funding_info = Some(now + FUNDING_INFO_EVERY);
                    if let Ok(map) = result {
                        cache.crypto.funding_secs = map;
                    }
                }
            }
            let premium = match &this.binance {
                Some(b) => Some(b.premium_index().await),
                None => None,
            };
            let at_premium = this.clock.now();
            let hl = match &this.hyperliquid {
                Some(h) => Some(h.meta_and_asset_ctxs().await),
                None => None,
            };
            let at_hl = this.clock.now();
            {
                let mut cache = this.lock();
                let c = &mut cache.crypto;
                if let Some(r) = premium {
                    c.premium = Some(
                        r.map(|rows| (rows, at_premium))
                            .map_err(|e| provider_error_code(&e)),
                    );
                }
                if let Some(r) = hl {
                    c.hl = Some(r.map(|rows| (rows, at_hl)).map_err(|e| provider_error_code(&e)));
                }
                c.next = Some(this.clock.now() + CRYPTO_EVERY);
                c.refreshing = false;
            }
            this.bump();
        });
        true
    }

    fn maybe_refresh_equity(self: &Arc<Self>, symbol: &str) -> bool {
        let Some(yahoo) = self.yahoo.clone() else {
            return false;
        };
        let now = self.clock.now();
        {
            let mut cache = self.lock();
            if !cache.equity.contains_key(symbol) && cache.equity.len() >= MAX_EQUITY_ENTRIES {
                let stale = cache
                    .equity
                    .iter()
                    .filter(|(_, e)| !e.refreshing)
                    .min_by_key(|(_, e)| e.next)
                    .map(|(k, _)| k.clone());
                if let Some(k) = stale {
                    cache.equity.remove(&k);
                }
            }
            let e = cache
                .equity
                .entry(symbol.to_owned())
                .or_insert(EquityEntry {
                    quotes: None,
                    next: None,
                    refreshing: false,
                });
            if e.refreshing || e.next.is_some_and(|n| now < n) {
                return false;
            }
            e.refreshing = true;
        }
        let this = Arc::clone(self);
        let symbol = symbol.to_owned();
        tokio::spawn(async move {
            let mut symbols: Vec<String> = equity_lines(&symbol)
                .into_iter()
                .map(|(s, ..)| s)
                .collect();
            symbols.push(USD_BRL.to_owned());
            let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
            let result = yahoo.fetch_quote_batch(&refs).await;
            let now = this.clock.now();
            {
                let mut cache = this.lock();
                if let Some(e) = cache.equity.get_mut(&symbol) {
                    e.quotes = Some(
                        result
                            .map(|q| (q, now))
                            .map_err(|err| provider_error_code(&err)),
                    );
                    e.next = Some(now + EQUITY_EVERY);
                    e.refreshing = false;
                }
            }
            this.bump();
        });
        true
    }

    fn crypto_rows(&self, coin: &str, as_of: Timestamp) -> AllQuotesResp {
        let cache = self.lock();
        let c = &cache.crypto;
        let pair = format!("{coin}USDT");
        let mut rows = Vec::new();
        // Binance spot index and perpetual.
        for perp in [false, true] {
            let mut dto = blank(
                "binance",
                &pair,
                if perp { "perp" } else { "spot_index" },
            );
            dto.currency = Some("USDT".to_owned());
            match (&self.binance, &c.premium) {
                (None, _) => dto.reason = Some(NO_SOURCE.to_owned()),
                (Some(_), None) => dto.state = IndexRowState::Pending,
                (Some(_), Some(Err(code))) => dto.reason = Some((*code).to_owned()),
                (Some(_), Some(Ok((_, at)))) if *at > as_of => {
                    dto.reason = Some(NOT_KNOWN_AS_OF.to_owned());
                }
                (Some(_), Some(Ok((rows, at)))) => match rows.iter().find(|r| r.symbol == pair) {
                    None => dto.reason = Some("NOT_LISTED".to_owned()),
                    Some(p) => {
                        dto.state = IndexRowState::Live;
                        dto.source = Some("binance".to_owned());
                        dto.index_price = Some(p.index);
                        dto.known_at = Some(rfc3339(*at));
                        dto.price_at = Timestamp::from_millisecond(p.time_ms).ok().map(rfc3339);
                        if perp {
                            dto.last = Some(p.mark);
                            dto.mark = Some(p.mark);
                            let secs = c
                                .funding_secs
                                .get(&pair)
                                .copied()
                                .unwrap_or(DEFAULT_FUNDING_SECS);
                            dto.funding_8h = p
                                .funding_rate
                                .map(|r| r * 8.0 * 3_600.0 / f64::from(secs.max(1)));
                        } else {
                            dto.last = Some(p.index);
                        }
                    }
                },
            }
            rows.push(dto);
        }
        let mut dto = blank("hyperliquid", coin, "perp");
        dto.currency = Some("USD".to_owned());
        match (&self.hyperliquid, &c.hl) {
            (None, _) => dto.reason = Some(NO_SOURCE.to_owned()),
            (Some(_), None) => dto.state = IndexRowState::Pending,
            (Some(_), Some(Err(code))) => dto.reason = Some((*code).to_owned()),
            (Some(_), Some(Ok((_, at)))) if *at > as_of => {
                dto.reason = Some(NOT_KNOWN_AS_OF.to_owned());
            }
            (Some(_), Some(Ok((ctxs, at)))) => match ctxs.iter().find(|x| x.coin == coin) {
                None => dto.reason = Some("NOT_LISTED".to_owned()),
                Some(x) => {
                    dto.state = IndexRowState::Live;
                    dto.source = Some("hyperliquid".to_owned());
                    dto.last = Some(x.mark);
                    dto.mark = Some(x.mark);
                    dto.index_price = x.oracle;
                    dto.prev_close = x.prev_day_px;
                    dto.funding_8h = x.funding.map(|r| r * 8.0);
                    dto.open_interest_usd = x.open_interest.map(|oi| oi * x.mark);
                    dto.known_at = Some(rfc3339(*at));
                }
            },
        }
        rows.push(dto);
        AllQuotesResp {
            symbol: coin.to_owned(),
            asset_class: "crypto".to_owned(),
            refreshing: c.refreshing,
            rows,
            usd_brl: None,
        }
    }

    fn equity_rows(&self, symbol: &str, as_of: Timestamp) -> AllQuotesResp {
        let cache = self.lock();
        let entry = cache.equity.get(symbol);
        let quotes = entry.and_then(|e| e.quotes.as_ref());
        let visible: Option<&Vec<YahooBatchQuote>> = match quotes {
            Some(Ok((q, at))) if *at <= as_of => Some(q),
            _ => None,
        };
        let by: HashMap<&str, &YahooBatchQuote> = visible
            .map(|q| q.iter().map(|x| (x.symbol.as_str(), x)).collect())
            .unwrap_or_default();
        let rows = equity_lines(symbol)
            .into_iter()
            .map(|(sym, venue, kind, ratio)| {
                let mut dto = blank(venue, &sym, kind);
                dto.shares_per_unit = ratio;
                if self.yahoo.is_none() {
                    dto.reason = Some(NO_SOURCE.to_owned());
                    return dto;
                }
                match (quotes, by.get(sym.as_str())) {
                    (_, Some(q)) => {
                        dto.state = IndexRowState::Live;
                        dto.source = Some("yahoo".to_owned());
                        dto.personal_use = true;
                        dto.currency.clone_from(&q.currency);
                        dto.last = Some(q.price);
                        dto.prev_close = q.prev_close;
                        dto.price_at = q.price_time.map(rfc3339);
                        dto.known_at = Some(rfc3339(q.known_at));
                        dto.delay_minutes = q.delay_minutes;
                    }
                    (None, None) => dto.state = IndexRowState::Pending,
                    (Some(Err(code)), None) => dto.reason = Some((*code).to_owned()),
                    (Some(Ok((_, at))), None) if *at > as_of => {
                        dto.reason = Some(NOT_KNOWN_AS_OF.to_owned());
                    }
                    (Some(Ok(_)), None) => dto.reason = Some("NO_DATA".to_owned()),
                }
                dto
            })
            .collect();
        AllQuotesResp {
            symbol: symbol.to_owned(),
            asset_class: "equity".to_owned(),
            refreshing: entry.is_some_and(|e| e.refreshing),
            rows,
            usd_brl: by.get(USD_BRL).map(|q| q.price),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_listings_resolve_from_either_line() {
        let g = listings_of("PETR4");
        assert_eq!(g.len(), 2);
        assert_eq!(g[1].symbol, "PBR-A");
        assert_eq!(listings_of("PBR-A")[0].symbol, "PETR4.SA");
        assert_eq!(listings_of("AAPL")[1].symbol, "AAPL34.SA");
        assert!(listings_of("WEGE3").is_empty());
        assert_eq!(equity_lines("WEGE3")[0].0, "WEGE3.SA");
        assert_eq!(equity_lines("IBM")[0].0, "IBM");
    }
}
