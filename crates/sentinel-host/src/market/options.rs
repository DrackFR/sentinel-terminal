//! Listed option chains behind the Desktop-only `market.option_chain` op (SPEC-0021
//! Amendment A5): `OMON` (one expiry's calls and puts), `OVD` (per-expiry volume, open
//! interest and smile over spread expiries) and the `OVME` prefill.
//!
//! Source: personal-use Yahoo `/v7/finance/options` (US-listed underlyings), only while
//! personal-use sources are on; otherwise every answer is `NO_SOURCE` and no request is
//! made. B3 underlyings (`.SA`) are routed by the dispatcher to the brapi Pro path of
//! `market.board` (batch K, `BoardService::b3_option_chain`); this service answers them
//! `NOT_COVERED` if called directly.
//!
//! Each `(symbol, view, expiry)` answer is cached in memory (display references, never
//! persisted): a request is answered from the cache at once and spawns one background
//! refresh when the entry is due (chain 60 s, overview 5 min); a cold entry waits a
//! bounded moment. Rule D3: the answer carries its capture time and an entry captured
//! after the request's `as_of` is withheld (`NOT_KNOWN_AS_OF`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    IndexRowState, MonitorSourceDto, OptionChainReq, OptionChainResp, OptionContractDto,
    OptionExpirySummaryDto, OptionSide, OptionUnderlyingDto, OptionView, SmilePointDto,
    INVALID_ARGUMENT, MAX_OPTION_CONTRACTS, MAX_OPTION_EXPIRIES, MAX_OVERVIEW_EXPIRIES,
    MAX_SMILE_POINTS, NO_SOURCE,
};
use sentinel_providers::personal::yahoo::{Yahoo, YahooOptionChain, YahooOptionContract};
use tokio::sync::watch;

use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

/// Reason of an underlying no wired source covers (B3 options).
pub const NOT_COVERED: &str = "NOT_COVERED";
/// Chain refresh cadence.
const CHAIN_EVERY: SignedDuration = SignedDuration::from_secs(60);
/// Overview refresh cadence.
const OVERVIEW_EVERY: SignedDuration = SignedDuration::from_secs(5 * 60);
/// Retry delay after a failed fetch.
const RETRY_EVERY: SignedDuration = SignedDuration::from_secs(30);
/// How long a cold request waits.
const COLD_WAIT: Duration = Duration::from_secs(8);
/// Most cached answers.
const MAX_ENTRIES: usize = 24;
/// Smile band around the underlying.
const SMILE_BAND: f64 = 0.30;
/// Target maturities (days) of the overview's spread expiries (PersonalBB `spread_expiries`).
const SPREAD_DAYS: [i64; 7] = [7, 14, 30, 60, 90, 180, 365];

type Key = (String, OptionView, Option<i64>);

#[derive(Debug, Clone)]
struct Answer {
    underlying: OptionUnderlyingDto,
    expiries: Vec<i64>,
    expiry: Option<i64>,
    contracts: Vec<OptionContractDto>,
    summaries: Vec<OptionExpirySummaryDto>,
}

#[derive(Debug)]
struct Entry {
    answer: Option<(Answer, Timestamp)>,
    error: Option<&'static str>,
    next_due: Timestamp,
}

#[derive(Debug, Default)]
struct Cache {
    entries: HashMap<Key, Entry>,
    refreshing: HashSet<Key>,
}

/// The `market.option_chain` service.
pub struct OptionsService {
    clock: Arc<dyn HostClock>,
    yahoo: Option<Arc<Yahoo>>,
    cache: Mutex<Cache>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for OptionsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OptionsService")
            .field("yahoo", &self.yahoo.is_some())
            .finish_non_exhaustive()
    }
}

fn ts_rfc(seconds: Option<Timestamp>) -> Option<String> {
    seconds.map(rfc3339)
}

fn contract_dto(side: OptionSide, c: &YahooOptionContract) -> OptionContractDto {
    OptionContractDto {
        contract: c.contract_symbol.clone(),
        side,
        strike: c.strike,
        bid: c.bid,
        ask: c.ask,
        last: c.last_price,
        change: c.change,
        volume: c.volume,
        open_interest: c.open_interest,
        iv: c.implied_volatility,
        in_the_money: c.in_the_money,
        last_trade_at: ts_rfc(c.last_trade),
    }
}

fn underlying_dto(chain: &YahooOptionChain) -> OptionUnderlyingDto {
    OptionUnderlyingDto {
        price: chain.quote.price,
        prev_close: chain.quote.prev_close,
        currency: chain.quote.currency.clone(),
        price_at: ts_rfc(chain.quote.price_time),
        name: chain.quote.name.clone(),
    }
}

/// The contracts of one expiry, calls then puts, trimmed to the strikes nearest the
/// underlying when the chain exceeds [`MAX_OPTION_CONTRACTS`].
pub fn chain_contracts(chain: &YahooOptionChain) -> Vec<OptionContractDto> {
    let total = chain.calls.len() + chain.puts.len();
    let keep: Option<Vec<f64>> = match (total > MAX_OPTION_CONTRACTS, chain.quote.price) {
        (true, spot) => {
            let spot = spot.unwrap_or_else(|| {
                let mid = chain.calls.len() / 2;
                chain.calls.get(mid).map_or(0.0, |c| c.strike)
            });
            let mut strikes: Vec<f64> = chain
                .calls
                .iter()
                .chain(&chain.puts)
                .map(|c| c.strike)
                .collect();
            strikes.sort_by(|a, b| a.total_cmp(b));
            strikes.dedup();
            strikes.sort_by(|a, b| (a - spot).abs().total_cmp(&(b - spot).abs()));
            let mut kept = Vec::new();
            let mut count = 0usize;
            for k in strikes {
                let n = chain.calls.iter().filter(|c| c.strike == k).count()
                    + chain.puts.iter().filter(|c| c.strike == k).count();
                if count + n > MAX_OPTION_CONTRACTS {
                    break;
                }
                count += n;
                kept.push(k);
            }
            Some(kept)
        }
        (false, _) => None,
    };
    let allowed = |c: &&YahooOptionContract| keep.as_ref().is_none_or(|k| k.contains(&c.strike));
    chain
        .calls
        .iter()
        .filter(allowed)
        .map(|c| contract_dto(OptionSide::Call, c))
        .chain(
            chain
                .puts
                .iter()
                .filter(allowed)
                .map(|c| contract_dto(OptionSide::Put, c)),
        )
        .collect()
}

/// One expiry's summary: volumes, open interest, ATM IV and the smile within ±30 %.
pub fn summarize(expiry: i64, chain: &YahooOptionChain) -> OptionExpirySummaryDto {
    let sum = |rows: &[YahooOptionContract], f: fn(&YahooOptionContract) -> Option<f64>| {
        rows.iter().filter_map(f).sum::<f64>()
    };
    let mut strikes: Vec<f64> = chain
        .calls
        .iter()
        .chain(&chain.puts)
        .map(|c| c.strike)
        .collect();
    strikes.sort_by(|a, b| a.total_cmp(b));
    strikes.dedup();
    let iv_at = |rows: &[YahooOptionContract], k: f64| {
        rows.iter()
            .find(|c| c.strike == k)
            .and_then(|c| c.implied_volatility)
    };
    let spot = chain.quote.price;
    let atm_iv = spot.and_then(|s| {
        let k = strikes
            .iter()
            .copied()
            .min_by(|a, b| (a - s).abs().total_cmp(&(b - s).abs()))?;
        let ivs: Vec<f64> = [iv_at(&chain.calls, k), iv_at(&chain.puts, k)]
            .into_iter()
            .flatten()
            .collect();
        (!ivs.is_empty()).then(|| ivs.iter().sum::<f64>() / ivs.len() as f64)
    });
    let mut smile: Vec<SmilePointDto> = strikes
        .iter()
        .filter(|k| spot.is_none_or(|s| (*k - s).abs() <= SMILE_BAND * s))
        .map(|k| SmilePointDto {
            strike: *k,
            call_iv: iv_at(&chain.calls, *k),
            put_iv: iv_at(&chain.puts, *k),
        })
        .filter(|p| p.call_iv.is_some() || p.put_iv.is_some())
        .collect();
    if smile.len() > MAX_SMILE_POINTS {
        if let Some(s) = spot {
            smile.sort_by(|a, b| (a.strike - s).abs().total_cmp(&(b.strike - s).abs()));
        }
        smile.truncate(MAX_SMILE_POINTS);
        smile.sort_by(|a, b| a.strike.total_cmp(&b.strike));
    }
    OptionExpirySummaryDto {
        expiry,
        call_volume: sum(&chain.calls, |c| c.volume),
        put_volume: sum(&chain.puts, |c| c.volume),
        call_open_interest: sum(&chain.calls, |c| c.open_interest),
        put_open_interest: sum(&chain.puts, |c| c.open_interest),
        atm_iv,
        smile,
    }
}

/// At most [`MAX_OVERVIEW_EXPIRIES`] future expiries spread over the curve: the nearest,
/// then the one nearest each target maturity.
pub fn spread_expiries(expiries: &[i64], now: Timestamp) -> Vec<i64> {
    let now_s = now.as_second();
    let ahead: Vec<i64> = expiries.iter().copied().filter(|t| *t > now_s).collect();
    let mut out: Vec<i64> = ahead.first().copied().into_iter().collect();
    for days in SPREAD_DAYS {
        let target = now_s + days * 86_400;
        if let Some(t) = ahead.iter().copied().min_by_key(|t| (t - target).abs()) {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out.sort_unstable();
    out.truncate(MAX_OVERVIEW_EXPIRIES);
    out
}

impl OptionsService {
    pub(crate) fn new(clock: Arc<dyn HostClock>, yahoo: Option<Arc<Yahoo>>) -> Self {
        Self {
            clock,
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

    /// Answers `market.option_chain`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn chain(
        self: &Arc<Self>,
        req: OptionChainReq,
    ) -> Result<OptionChainResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad symbol, expiry or as_of"))?;
        let mut resp = OptionChainResp {
            symbol: req.symbol.clone(),
            view: req.view,
            source: MonitorSourceDto {
                state: IndexRowState::Unavailable,
                reason: None,
                source: None,
                personal_use: false,
                known_at: None,
                delay_minutes: None,
            },
            refreshing: false,
            underlying: OptionUnderlyingDto::default(),
            expiries: Vec::new(),
            expiry: req.expiry,
            contracts: Vec::new(),
            summaries: Vec::new(),
        };
        if req.symbol.ends_with(".SA") {
            resp.source.reason = Some(NOT_COVERED.to_owned());
            return Ok(resp);
        }
        if self.yahoo.is_none() {
            resp.source.reason = Some(NO_SOURCE.to_owned());
            return Ok(resp);
        }
        resp.source.source = Some("yahoo".to_owned());
        resp.source.personal_use = true;
        let expiry = match req.view {
            OptionView::Chain => req.expiry,
            OptionView::Overview => None,
        };
        let key: Key = (req.symbol.clone(), req.view, expiry);
        let mut progress = self.progress.subscribe();
        let spawned = self.maybe_refresh(&key);
        if spawned && self.is_cold(&key) {
            let wait = async {
                while progress.changed().await.is_ok() {
                    if !self.is_cold(&key) {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(COLD_WAIT, wait).await;
        }
        let cache = self.lock();
        resp.refreshing = cache.refreshing.contains(&key);
        let Some(entry) = cache.entries.get(&key) else {
            resp.source.state = IndexRowState::Pending;
            return Ok(resp);
        };
        match &entry.answer {
            Some((answer, known_at)) if *known_at <= as_of => {
                resp.source.state = IndexRowState::Live;
                resp.source.known_at = Some(rfc3339(*known_at));
                resp.underlying = answer.underlying.clone();
                resp.expiries = answer.expiries.clone();
                resp.expiry = answer.expiry;
                resp.contracts = answer.contracts.clone();
                resp.summaries = answer.summaries.clone();
            }
            Some(_) => resp.source.reason = Some(NOT_KNOWN_AS_OF.to_owned()),
            None => {
                if let Some(code) = entry.error {
                    resp.source.reason = Some(code.to_owned());
                } else {
                    resp.source.state = IndexRowState::Pending;
                }
            }
        }
        Ok(resp)
    }

    fn is_cold(&self, key: &Key) -> bool {
        let cache = self.lock();
        cache.refreshing.contains(key)
            && cache
                .entries
                .get(key)
                .is_none_or(|e| e.answer.is_none() && e.error.is_none())
    }

    fn maybe_refresh(self: &Arc<Self>, key: &Key) -> bool {
        let now = self.clock.now();
        {
            let mut cache = self.lock();
            if cache.refreshing.contains(key) {
                return false;
            }
            if cache.entries.get(key).is_some_and(|e| now < e.next_due) {
                return false;
            }
            cache.refreshing.insert(key.clone());
        }
        let this = Arc::clone(self);
        let key = key.clone();
        tokio::spawn(async move {
            let result = this.fetch(&key).await;
            let now = this.clock.now();
            {
                let mut cache = this.lock();
                cache.refreshing.remove(&key);
                let every = match key.1 {
                    OptionView::Chain => CHAIN_EVERY,
                    OptionView::Overview => OVERVIEW_EVERY,
                };
                let entry = cache.entries.entry(key.clone()).or_insert(Entry {
                    answer: None,
                    error: None,
                    next_due: now,
                });
                match result {
                    Ok(answer) => {
                        entry.answer = Some((answer, now));
                        entry.error = None;
                        entry.next_due = now + every;
                    }
                    Err(code) => {
                        // A failed refresh keeps the last good answer (display reference).
                        entry.error = Some(code);
                        entry.next_due = now + RETRY_EVERY;
                    }
                }
                if cache.entries.len() > MAX_ENTRIES {
                    let busy = cache.refreshing.clone();
                    let oldest = cache
                        .entries
                        .iter()
                        .filter(|(k, _)| !busy.contains(*k) && **k != key)
                        .min_by_key(|(_, e)| e.next_due)
                        .map(|(k, _)| k.clone());
                    if let Some(k) = oldest {
                        cache.entries.remove(&k);
                    }
                }
            }
            this.bump();
        });
        true
    }

    async fn fetch(&self, key: &Key) -> Result<Answer, &'static str> {
        let Some(yahoo) = &self.yahoo else {
            return Err(NO_SOURCE);
        };
        let (symbol, view, expiry) = key;
        let first = yahoo
            .fetch_options(symbol, *expiry)
            .await
            .map_err(|e| provider_error_code(&e))?;
        let mut expiries = first.expirations.clone();
        expiries.truncate(MAX_OPTION_EXPIRIES);
        let underlying = underlying_dto(&first);
        match view {
            OptionView::Chain => Ok(Answer {
                underlying,
                expiries,
                expiry: first.expiration,
                contracts: chain_contracts(&first),
                summaries: Vec::new(),
            }),
            OptionView::Overview => {
                let picks = spread_expiries(&first.expirations, self.clock.now());
                let mut summaries = Vec::with_capacity(picks.len());
                let mut failures = 0usize;
                for e in picks {
                    if first.expiration == Some(e) {
                        summaries.push(summarize(e, &first));
                        continue;
                    }
                    match yahoo.fetch_options(symbol, Some(e)).await {
                        Ok(chain) => summaries.push(summarize(e, &chain)),
                        Err(_) => failures += 1,
                    }
                }
                if failures > 0 {
                    tracing::warn!(failures, "options: overview expiries failed");
                }
                Ok(Answer {
                    underlying,
                    expiries,
                    expiry: None,
                    contracts: Vec::new(),
                    summaries,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;
    use sentinel_providers::personal::yahoo::YahooOptionQuote;

    fn contract(k: f64, iv: Option<f64>, vol: f64) -> YahooOptionContract {
        YahooOptionContract {
            contract_symbol: format!("X{k}"),
            strike: k,
            bid: Some(1.0),
            ask: Some(1.1),
            last_price: Some(1.05),
            change: None,
            volume: Some(vol),
            open_interest: Some(vol * 10.0),
            implied_volatility: iv,
            in_the_money: None,
            last_trade: None,
        }
    }

    fn chain(n: usize, spot: f64) -> YahooOptionChain {
        let calls: Vec<_> = (0..n)
            .map(|i| contract(50.0 + i as f64, Some(0.2 + i as f64 / 1000.0), 1.0))
            .collect();
        let puts: Vec<_> = (0..n)
            .map(|i| contract(50.0 + i as f64, Some(0.25), 2.0))
            .collect();
        YahooOptionChain {
            underlying: "X".into(),
            expirations: vec![1, 2],
            quote: YahooOptionQuote {
                price: Some(spot),
                ..YahooOptionQuote::default()
            },
            expiration: Some(1),
            calls,
            puts,
            known_at: Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn a_large_chain_keeps_the_strikes_nearest_the_spot() {
        let c = chain(700, 400.0);
        let rows = chain_contracts(&c);
        assert_eq!(rows.len(), MAX_OPTION_CONTRACTS);
        assert!(rows.iter().all(|r| (r.strike - 400.0).abs() <= 250.0));
        assert_eq!(rows[0].side, OptionSide::Call);
        let small = chain(10, 55.0);
        assert_eq!(chain_contracts(&small).len(), 20);
    }

    #[test]
    fn summaries_add_volumes_and_take_the_atm_iv() {
        let c = chain(21, 60.0);
        let s = summarize(1, &c);
        assert_eq!(s.call_volume, 21.0);
        assert_eq!(s.put_volume, 42.0);
        assert_eq!(s.put_open_interest, 420.0);
        // Strike 60 is the 11th: call IV 0.21, put IV 0.25.
        assert!((s.atm_iv.unwrap() - 0.23).abs() < 1e-12);
        assert!(s.smile.iter().all(|p| (p.strike - 60.0).abs() <= 18.0));
    }

    #[test]
    fn spread_expiries_pick_the_nearest_to_each_maturity() {
        let now = Timestamp::from_second(1_000_000).unwrap();
        let day = 86_400;
        let listed: Vec<i64> = [-1, 2, 9, 16, 31, 62, 95, 200, 400, 800]
            .iter()
            .map(|d| 1_000_000 + d * day)
            .collect();
        let picks = spread_expiries(&listed, now);
        assert_eq!(picks.first(), Some(&(1_000_000 + 2 * day)));
        assert!(!picks.contains(&(1_000_000 - day)));
        assert!(picks.len() <= MAX_OVERVIEW_EXPIRIES);
        assert!(picks.contains(&(1_000_000 + 31 * day)));
        assert!(picks.contains(&(1_000_000 + 400 * day)));
    }
}
