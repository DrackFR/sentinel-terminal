//! Security-scoped equity views and the equity screener served by the host (equities
//! batch C): the Desktop-only `equity.summary` op (`ANR`, `EE`/`EEG`, `ERN`, `DVD`, `HDS`,
//! `SI`) and `equity.screen` op (`EQS`).
//!
//! Sources (personal use only, off by default, ported from PersonalBB):
//! * Yahoo `quoteSummary`: **one** request per listing serves every section (14 modules),
//!   refreshed every 6 h (PersonalBB `SUMMARY_TTL`); `DVD` adds one `range=max` chart with
//!   `events=div,splits` per listing every 12 h (dividends rebuilt as traded).
//! * The TradingView screener: one scan of a market's listed stocks every 5 min; the host
//!   filters, sorts and pages it in memory, so changing a filter costs no request.
//!
//! Personal-use sources **off**: no request at all, every answer is `unavailable` with
//! `NO_SOURCE`. Short interest is published for US listings only: elsewhere `SI` answers
//! `NOT_COVERED` without a request.
//!
//! Like the monitors, everything lives in memory (display references, never persisted):
//! an answer comes from the cache, a due key refreshes in the background (one flight per
//! key) and a cold key waits a bounded moment. Rule D3: a value captured after the
//! request's `as_of` is withheld (`NOT_KNOWN_AS_OF`); the consensus is "as of capture"
//! and is never copied into the reported quarters.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::equity::{
    DividendDto, EquityScreenReq, EquityScreenResp, EquitySummaryReq, EquitySummaryResp,
    ScreenRowDto, SectorGroupDto, SplitDto, MAX_SCREEN_GROUPS, MAX_SUMMARY_ROWS, NOT_COVERED,
    SECTION_ANALYST, SECTION_DIVIDENDS, SECTION_EARNINGS, SECTION_ESTIMATES, SECTION_EVENTS,
    SECTION_HOLDERS, SECTION_MODEL, SECTION_SHORT,
};
use sentinel_core::shp1::{
    IndexRowState, MonitorSourceDto, INVALID_ARGUMENT, NO_SOURCE, OPT_IN_REQUIRED,
};
use sentinel_providers::personal::tradingview::{
    Cell, FilterValue, ScanFilter, ScanRequest, TradingViewScanner, QUOTE_COLUMNS,
};
use sentinel_providers::personal::yahoo::{exchange_suffix, to_yahoo_symbol, Yahoo, YahooSummary};
use sentinel_providers::ProviderError;
use tokio::sync::watch;

use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

const YAHOO: &str = "yahoo";
const TRADINGVIEW: &str = "tradingview";
/// The source has no data for the listing (HTTP 404 or an empty result).
pub const NO_DATA: &str = "NO_DATA";
/// `quoteSummary` cadence (PersonalBB `SUMMARY_TTL`: the consensus moves at most daily).
const SUMMARY_EVERY: SignedDuration = SignedDuration::from_hours(6);
/// Dividend history cadence.
const DIVIDENDS_EVERY: SignedDuration = SignedDuration::from_hours(12);
/// Screener cadence (PersonalBB `geqs.TTL`).
const SCREEN_EVERY: SignedDuration = SignedDuration::from_secs(300);
/// Retry after a failed fetch.
const RETRY_EVERY: SignedDuration = SignedDuration::from_secs(120);
/// How long a cold request waits for the first answer.
const COLD_WAIT: Duration = Duration::from_secs(8);
/// Listings kept in memory (the least recently refreshed are dropped beyond).
const MAX_KEYS: usize = 96;
/// Dividend and split history rows of an `EVT` answer.
const MAX_EVENT_HISTORY: usize = 120;
/// Extra screener columns beyond the quote columns.
const PE: &str = "price_earnings_ttm";
const DIV_YIELD: &str = "dividends_yield_current";

/// One cached answer.
#[derive(Debug)]
enum Payload {
    Summary(YahooSummary),
    Dividends(Vec<DividendDto>, Vec<SplitDto>),
    Screen(Vec<ScreenRowDto>),
}

#[derive(Debug)]
struct Snapshot {
    payload: Payload,
    known_at: Timestamp,
}

#[derive(Debug, Default)]
struct Entry {
    snapshot: Option<Arc<Snapshot>>,
    error: Option<&'static str>,
    next: Option<Timestamp>,
    refreshing: bool,
}

/// What a key fetches.
#[derive(Debug, Clone)]
enum Key {
    Summary(String),
    Dividends(String),
    Screen(&'static str),
}

impl Key {
    fn name(&self) -> String {
        match self {
            Self::Summary(s) => format!("summary:{s}"),
            Self::Dividends(s) => format!("div:{s}"),
            Self::Screen(m) => format!("screen:{m}"),
        }
    }

    const fn every(&self) -> SignedDuration {
        match self {
            Self::Summary(_) => SUMMARY_EVERY,
            Self::Dividends(_) => DIVIDENDS_EVERY,
            Self::Screen(_) => SCREEN_EVERY,
        }
    }
}

/// The `equity.summary` / `equity.screen` service.
pub struct EquityService {
    clock: Arc<dyn HostClock>,
    yahoo: Option<Arc<Yahoo>>,
    scanner: Option<Arc<TradingViewScanner>>,
    cache: Mutex<HashMap<String, Entry>>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for EquityService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EquityService")
            .field("yahoo", &self.yahoo.is_some())
            .field("scanner", &self.scanner.is_some())
            .finish_non_exhaustive()
    }
}

fn error_code(err: &ProviderError) -> &'static str {
    match err {
        ProviderError::Status { status: 404, .. } => NO_DATA,
        ProviderError::OptInRequired { .. } => OPT_IN_REQUIRED,
        other => provider_error_code(other),
    }
}

fn empty_source() -> MonitorSourceDto {
    MonitorSourceDto {
        state: IndexRowState::Unavailable,
        reason: None,
        source: None,
        personal_use: false,
        known_at: None,
        delay_minutes: None,
    }
}

impl EquityService {
    /// `yahoo` and `scanner` are `Some` only when personal-use sources are on.
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        yahoo: Option<Arc<Yahoo>>,
        scanner: Option<Arc<TradingViewScanner>>,
    ) -> Self {
        Self {
            clock,
            yahoo,
            scanner,
            cache: Mutex::new(HashMap::new()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `equity.summary`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request or a listing with no vendor symbol.
    pub async fn summary(
        self: &Arc<Self>,
        req: EquitySummaryReq,
    ) -> Result<EquitySummaryResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad ticker, exchange, section or as_of"))?;
        let started = self.clock.now();
        let suffix =
            exchange_suffix(&req.exchange).ok_or((INVALID_ARGUMENT, "unsupported exchange"))?;
        let symbol = to_yahoo_symbol(&req.ticker, Some(&req.exchange))
            .map_err(|_| (INVALID_ARGUMENT, "unsupported listing"))?;
        let mut resp = EquitySummaryResp {
            ticker: req.ticker.clone(),
            exchange: req.exchange.clone(),
            section: req.section.clone(),
            symbol: Some(symbol.clone()),
            name: None,
            currency: None,
            financial_currency: None,
            refreshing: false,
            source: empty_source(),
            analyst: None,
            estimates: None,
            earnings: None,
            dividends: None,
            holders: None,
            short: None,
            model: None,
            events: None,
        };
        if self.yahoo.is_none() {
            resp.source.reason = Some(NO_SOURCE.to_owned());
            return Ok(resp);
        }
        // Short interest is a US (FINRA) publication: other markets have none.
        if req.section == SECTION_SHORT && !suffix.is_empty() {
            resp.source.reason = Some(NOT_COVERED.to_owned());
            return Ok(resp);
        }
        let summary_key = Key::Summary(symbol.clone());
        let div_key = Key::Dividends(symbol);
        if req.section == SECTION_DIVIDENDS || req.section == SECTION_EVENTS {
            tokio::join!(self.ensure(&summary_key), self.ensure(&div_key));
        } else {
            self.ensure(&summary_key).await;
        }
        let cache = self.lock();
        let summary_entry = cache.get(&summary_key.name());
        let (summary_source, summary_snap) = self.source_of(summary_entry, as_of, YAHOO);
        let summary = summary_snap.and_then(|s| match &s.payload {
            Payload::Summary(v) => Some(v),
            _ => None,
        });
        resp.refreshing = summary_entry.is_some_and(|e| e.refreshing);
        resp.source = summary_source;
        if let Some(s) = summary {
            resp.name = s.name();
            resp.currency = s.currency();
            resp.financial_currency = s.financial_currency();
        }
        match req.section.as_str() {
            SECTION_ANALYST => resp.analyst = summary.map(YahooSummary::analyst),
            SECTION_ESTIMATES => resp.estimates = summary.map(YahooSummary::estimates),
            SECTION_EARNINGS => resp.earnings = summary.map(YahooSummary::earnings),
            SECTION_HOLDERS => resp.holders = summary.map(YahooSummary::holders),
            SECTION_SHORT => resp.short = summary.map(YahooSummary::short_interest),
            SECTION_MODEL => resp.model = summary.map(YahooSummary::earnings_model),
            SECTION_EVENTS => {
                let div_entry = cache.get(&div_key.name());
                let (_, div_snap) = self.source_of(div_entry, as_of, YAHOO);
                let (divs, splits) = match div_snap.map(|s| &s.payload) {
                    Some(Payload::Dividends(d, s)) => (d.as_slice(), s.as_slice()),
                    _ => (&[][..], &[][..]),
                };
                resp.refreshing |= div_entry.is_some_and(|e| e.refreshing)
                    || captured_during(div_entry, as_of, started);
                resp.events = summary.map(|s| s.events(divs, splits, MAX_EVENT_HISTORY));
            }
            _ => {
                let div_entry = cache.get(&div_key.name());
                let (div_source, div_snap) = self.source_of(div_entry, as_of, YAHOO);
                let mut history = match div_snap.map(|s| &s.payload) {
                    Some(Payload::Dividends(rows, _)) => rows.clone(),
                    _ => Vec::new(),
                };
                // Newest MAX_SUMMARY_ROWS (oldest first on the wire).
                if history.len() > MAX_SUMMARY_ROWS {
                    history.drain(..history.len() - MAX_SUMMARY_ROWS);
                }
                resp.refreshing |= div_entry.is_some_and(|e| e.refreshing)
                    || captured_during(div_entry, as_of, started);
                // The history alone is an answer when the summary has none (and vice versa);
                // the capture time shown is the later of the two.
                if div_snap.is_some() {
                    let summary_known = resp.source.known_at.clone();
                    resp.source = MonitorSourceDto {
                        known_at: match (summary_known, div_source.known_at.clone()) {
                            (Some(a), Some(b)) => Some(a.max(b)),
                            (a, b) => a.or(b),
                        },
                        ..div_source
                    };
                }
                if summary.is_some() || div_snap.is_some() {
                    resp.dividends = Some(match summary {
                        Some(s) => s.dividends(history),
                        None => sentinel_core::equity::DividendsDto {
                            history,
                            ..Default::default()
                        },
                    });
                }
            }
        }
        Ok(resp)
    }

    /// Answers `equity.screen`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn screen(
        self: &Arc<Self>,
        req: EquityScreenReq,
    ) -> Result<EquityScreenResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported market, sort, limit or bound"))?;
        let market: &'static str = if req.market == "BR" { "BR" } else { "US" };
        let mut resp = EquityScreenResp {
            market: market.to_owned(),
            refreshing: false,
            source: empty_source(),
            total: 0,
            sectors: Vec::new(),
            rows: Vec::new(),
            groups: Vec::new(),
            focus_sector: None,
            focus_industry: None,
        };
        if self.scanner.is_none() {
            resp.source.reason = Some(NO_SOURCE.to_owned());
            return Ok(resp);
        }
        let key = Key::Screen(market);
        self.ensure(&key).await;
        let cache = self.lock();
        let entry = cache.get(&key.name());
        let (source, snap) = self.source_of(entry, as_of, TRADINGVIEW);
        resp.source = source;
        resp.refreshing = entry.is_some_and(|e| e.refreshing);
        let Some(Payload::Screen(universe)) = snap.map(|s| &s.payload) else {
            return Ok(resp);
        };
        resp.sectors = universe
            .iter()
            .filter_map(|r| r.sector.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .take(64)
            .collect();
        if req.groups {
            resp.groups = sector_groups(universe);
        }
        if let Some(focus) = req.focus.as_deref() {
            if let Some(row) = universe
                .iter()
                .find(|r| r.ticker.eq_ignore_ascii_case(focus))
            {
                resp.focus_sector.clone_from(&row.sector);
                resp.focus_industry.clone_from(&row.industry);
            }
        }
        let mut hits: Vec<&ScreenRowDto> = universe.iter().filter(|r| matches(r, &req)).collect();
        sort_rows(&mut hits, &req.sort, req.descending);
        resp.total = u32::try_from(hits.len()).unwrap_or(u32::MAX);
        resp.rows = hits.into_iter().take(req.limit as usize).cloned().collect();
        Ok(resp)
    }

    /// State and the visible snapshot of an entry at `as_of`.
    fn source_of<'a>(
        &self,
        entry: Option<&'a Entry>,
        as_of: Timestamp,
        provider: &str,
    ) -> (MonitorSourceDto, Option<&'a Snapshot>) {
        let mut source = empty_source();
        let Some(entry) = entry else {
            source.state = IndexRowState::Pending;
            return (source, None);
        };
        match (&entry.snapshot, entry.error) {
            (Some(snap), _) if snap.known_at <= as_of => {
                source.state = IndexRowState::Live;
                source.source = Some(provider.to_owned());
                source.personal_use = true;
                source.known_at = Some(rfc3339(snap.known_at));
                (source, Some(snap.as_ref()))
            }
            (Some(_), _) => {
                source.reason = Some(NOT_KNOWN_AS_OF.to_owned());
                (source, None)
            }
            (None, Some(code)) => {
                source.reason = Some(code.to_owned());
                (source, None)
            }
            (None, None) => {
                source.state = IndexRowState::Pending;
                (source, None)
            }
        }
    }

    /// Spawns a refresh of `key` when due and waits a bounded moment while it is cold.
    async fn ensure(self: &Arc<Self>, key: &Key) {
        let mut progress = self.progress.subscribe();
        if !self.maybe_refresh(key) {
            return;
        }
        let name = key.name();
        let cold = |this: &Self| {
            this.lock()
                .get(&name)
                .is_some_and(|e| e.refreshing && e.snapshot.is_none())
        };
        if !cold(self) {
            return;
        }
        let wait = async {
            while progress.changed().await.is_ok() {
                if !cold(self) {
                    break;
                }
            }
        };
        let _ = tokio::time::timeout(COLD_WAIT, wait).await;
    }

    fn maybe_refresh(self: &Arc<Self>, key: &Key) -> bool {
        let now = self.clock.now();
        {
            let mut cache = self.lock();
            if cache.len() >= MAX_KEYS && !cache.contains_key(&key.name()) {
                evict(&mut cache);
            }
            let entry = cache.entry(key.name()).or_default();
            if entry.refreshing || entry.next.is_some_and(|n| now < n) {
                return false;
            }
            entry.refreshing = true;
        }
        let this = Arc::clone(self);
        let key = key.clone();
        tokio::spawn(async move {
            let result = this.fetch(&key).await;
            let now = this.clock.now();
            {
                let mut cache = this.lock();
                let entry = cache.entry(key.name()).or_default();
                entry.refreshing = false;
                match result {
                    Ok(payload) => {
                        entry.snapshot = Some(Arc::new(Snapshot {
                            payload,
                            known_at: now,
                        }));
                        entry.error = None;
                        entry.next = Some(now + key.every());
                    }
                    Err(code) => {
                        tracing::warn!(code, key = %key.name(), "equity: fetch failed");
                        entry.error = Some(code);
                        entry.next = Some(now + RETRY_EVERY);
                    }
                }
            }
            this.progress.send_modify(|n| *n = n.wrapping_add(1));
        });
        true
    }

    async fn fetch(&self, key: &Key) -> Result<Payload, &'static str> {
        match key {
            Key::Summary(symbol) => {
                let yahoo = self.yahoo.as_ref().ok_or(NO_SOURCE)?;
                yahoo
                    .fetch_summary(symbol)
                    .await
                    .map(Payload::Summary)
                    .map_err(|e| error_code(&e))
            }
            Key::Dividends(symbol) => {
                let yahoo = self.yahoo.as_ref().ok_or(NO_SOURCE)?;
                yahoo
                    .fetch_dividends(symbol)
                    .await
                    .map(|(d, s)| Payload::Dividends(d, s))
                    .map_err(|e| error_code(&e))
            }
            Key::Screen(market) => {
                let scanner = self.scanner.as_ref().ok_or(NO_SOURCE)?;
                let result = scanner
                    .scan(&screen_request(market))
                    .await
                    .map_err(|e| error_code(&e))?;
                let quotes = result.quotes().map_err(|e| error_code(&e))?;
                let pe = result.col(PE);
                let dy = result.col(DIV_YIELD);
                let rows = result
                    .rows
                    .iter()
                    .zip(quotes)
                    .filter_map(|(row, q)| {
                        let cell = |i: Option<usize>| {
                            i.and_then(|i| row.cells.get(i))
                                .and_then(Cell::number)
                                .filter(|x| x.is_finite())
                        };
                        let (exchange, ticker) = listing_of(&q.symbol, market)?;
                        Some(ScreenRowDto {
                            ticker,
                            exchange,
                            vendor_symbol: q.symbol.clone(),
                            name: q.name.clone(),
                            sector: q.sector.clone(),
                            industry: q.industry.clone(),
                            currency: q.currency.clone(),
                            last: q.close,
                            chg_pct: q.change_pct,
                            volume: q.volume,
                            mcap_usd: q.market_cap,
                            pe: cell(pe),
                            div_yield_pct: cell(dy),
                            perf_ytd_pct: q.perf_ytd,
                        })
                    })
                    .collect();
                Ok(Payload::Screen(rows))
            }
        }
    }
}

/// Sector rows (largest first), each followed by its industries (largest first), over the
/// whole universe: member count, total market cap, cap-weighted day change and YTD
/// performance, median P/E and the largest members.
fn sector_groups(universe: &[ScreenRowDto]) -> Vec<SectorGroupDto> {
    #[derive(Default)]
    struct Acc<'a> {
        rows: Vec<&'a ScreenRowDto>,
    }
    fn group(sector: &str, industry: Option<&str>, acc: &Acc<'_>) -> SectorGroupDto {
        let mcap: f64 = acc.rows.iter().filter_map(|r| r.mcap_usd).sum();
        let weighted = |f: fn(&ScreenRowDto) -> Option<f64>| {
            let (num, den) = acc
                .rows
                .iter()
                .filter_map(|r| Some((f(r)?, r.mcap_usd?)))
                .fold((0.0, 0.0), |(n, d), (v, w)| (n + v * w, d + w));
            (den > 0.0).then(|| num / den)
        };
        let mut pes: Vec<f64> = acc
            .rows
            .iter()
            .filter_map(|r| r.pe)
            .filter(|p| *p > 0.0)
            .collect();
        pes.sort_by(f64::total_cmp);
        let pe_median = (!pes.is_empty()).then(|| {
            let m = pes.len() / 2;
            if pes.len().is_multiple_of(2) {
                (pes[m - 1] + pes[m]) / 2.0
            } else {
                pes[m]
            }
        });
        let mut leaders: Vec<&&ScreenRowDto> = acc.rows.iter().collect();
        leaders.sort_by(|a, b| {
            b.mcap_usd
                .unwrap_or(0.0)
                .total_cmp(&a.mcap_usd.unwrap_or(0.0))
        });
        SectorGroupDto {
            sector: sector.to_owned(),
            industry: industry.map(str::to_owned),
            members: u32::try_from(acc.rows.len()).unwrap_or(u32::MAX),
            mcap_usd: (mcap > 0.0).then_some(mcap),
            chg_pct: weighted(|r| r.chg_pct),
            perf_ytd_pct: weighted(|r| r.perf_ytd_pct),
            pe_median,
            leaders: leaders
                .into_iter()
                .take(5)
                .map(|r| r.ticker.clone())
                .collect(),
        }
    }
    let mut sectors: HashMap<&str, (Acc<'_>, HashMap<&str, Acc<'_>>)> = HashMap::new();
    for r in universe {
        let Some(sector) = r.sector.as_deref() else {
            continue;
        };
        let entry = sectors.entry(sector).or_default();
        entry.0.rows.push(r);
        let industry = r.industry.as_deref().unwrap_or("Other");
        entry.1.entry(industry).or_default().rows.push(r);
    }
    let by_cap = |g: &SectorGroupDto| std::cmp::Reverse(ordered(g.mcap_usd.unwrap_or(0.0)));
    let mut out_sectors: Vec<(SectorGroupDto, Vec<SectorGroupDto>)> = sectors
        .iter()
        .map(|(sector, (acc, industries))| {
            let mut inds: Vec<SectorGroupDto> = industries
                .iter()
                .map(|(ind, a)| group(sector, Some(ind), a))
                .collect();
            inds.sort_by_key(by_cap);
            (group(sector, None, acc), inds)
        })
        .collect();
    out_sectors.sort_by_key(|(g, _)| by_cap(g));
    let mut out = Vec::new();
    for (g, inds) in out_sectors {
        out.push(g);
        out.extend(inds);
    }
    out.truncate(MAX_SCREEN_GROUPS);
    out
}

/// The entry's first capture landed during this request, after its `as_of` (the cold
/// wait): the answer leaves it out (Rule D3) but is not settled, so the client asks again
/// with a later `as_of`. A capture from before the request never counts, so a historical
/// query cannot loop.
fn captured_during(entry: Option<&Entry>, as_of: Timestamp, started: Timestamp) -> bool {
    entry
        .and_then(|e| e.snapshot.as_ref())
        .is_some_and(|s| s.known_at > as_of && s.known_at >= started)
}

/// A total order key for a finite market cap.
fn ordered(x: f64) -> i64 {
    // Market caps are below 1e15 US$: cents fit an i64.
    #[allow(clippy::cast_possible_truncation)]
    let v = (x * 100.0).round() as i64;
    v
}

/// Drops the least recently refreshed idle key.
fn evict(cache: &mut HashMap<String, Entry>) {
    let oldest = cache
        .iter()
        .filter(|(_, e)| !e.refreshing)
        .min_by_key(|(_, e)| e.snapshot.as_ref().map(|s| s.known_at))
        .map(|(k, _)| k.clone());
    if let Some(k) = oldest {
        cache.remove(&k);
    }
}

/// Scanner request of a screener market: listed stocks (plus US depositary receipts) on
/// their primary US exchanges, or B3 stocks and units (BDRs excluded, as in `MOST`),
/// largest first, money fundamentals in US$.
fn screen_request(market: &str) -> ScanRequest {
    let mut columns = QUOTE_COLUMNS.to_vec();
    columns.extend([PE, DIV_YIELD]);
    let mut filters = Vec::new();
    let (path, limit, floor) = if market == "BR" {
        filters.push(ScanFilter::one_of("type", &["stock"]));
        ("brazil", 1_500, 1e7)
    } else {
        filters.push(ScanFilter::one_of("type", &["stock", "dr"]));
        filters.push(ScanFilter::equals("is_primary", FilterValue::Bool(true)));
        filters.push(ScanFilter::one_of("exchange", &["NASDAQ", "NYSE", "AMEX"]));
        ("america", 5_000, 5e7)
    };
    filters.push(ScanFilter::at_least("market_cap_basic", floor));
    ScanRequest {
        market: path,
        markets: None,
        columns,
        filters,
        sort: Some(("market_cap_basic", true)),
        limit,
        usd: true,
        symbols: None,
    }
}

/// `NASDAQ:AAPL` → (`US`, `AAPL`); `NYSE:BRK.B` → (`US`, `BRK-B`); `BMFBOVESPA:PETR4` →
/// (`B3`, `PETR4`). `None` for another exchange or a ticker outside the Sentinel alphabet.
fn listing_of(symbol: &str, market: &str) -> Option<(String, String)> {
    let (exchange, ticker) = symbol.split_once(':')?;
    let token = match (market, exchange) {
        ("US", "NASDAQ" | "NYSE" | "AMEX") => "US",
        ("BR", "BMFBOVESPA") => "B3",
        _ => return None,
    };
    let ticker = ticker.replace(['.', '/'], "-");
    if token == "B3" && is_b3_odd_lot(&ticker) {
        // `PETR4F`: the odd-lot book of `PETR4`, a duplicate of the listing.
        return None;
    }
    let ok = (1..=32).contains(&ticker.len())
        && ticker
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ok.then(|| (token.to_owned(), ticker))
}

/// B3 odd-lot tickers: four letters, a share-class number, then `F`.
fn is_b3_odd_lot(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() >= 6
        && b.len() <= 7
        && b[..4].iter().all(u8::is_ascii_uppercase)
        && b[b.len() - 1] == b'F'
        && b[4..b.len() - 1].iter().all(u8::is_ascii_digit)
}

fn within(v: Option<f64>, min: Option<f64>, max: Option<f64>) -> bool {
    match (min, max) {
        (None, None) => true,
        _ => v.is_some_and(|v| min.is_none_or(|m| v >= m) && max.is_none_or(|m| v <= m)),
    }
}

fn matches(r: &ScreenRowDto, req: &EquityScreenReq) -> bool {
    req.sector
        .as_ref()
        .is_none_or(|s| r.sector.as_deref() == Some(s.as_str()))
        && within(r.mcap_usd, req.mcap_min, req.mcap_max)
        && within(r.pe, req.pe_min, req.pe_max)
        && within(r.div_yield_pct, req.div_yield_min, None)
        && within(r.chg_pct, req.chg_min, req.chg_max)
        && within(r.volume, req.volume_min, None)
}

/// Sorts by a key; rows without a value go last either way.
fn sort_rows(rows: &mut [&ScreenRowDto], sort: &str, descending: bool) {
    if sort == "name" {
        rows.sort_by(|a, b| {
            let o = a.ticker.cmp(&b.ticker);
            if descending {
                o.reverse()
            } else {
                o
            }
        });
        return;
    }
    let key = |r: &ScreenRowDto| match sort {
        "chg" => r.chg_pct,
        "volume" => r.volume,
        "pe" => r.pe,
        "div_yield" => r.div_yield_pct,
        "perf_ytd" => r.perf_ytd_pct,
        _ => r.mcap_usd,
    };
    rows.sort_by(|a, b| match (key(a), key(b)) {
        (Some(x), Some(y)) => {
            if descending {
                y.total_cmp(&x)
            } else {
                x.total_cmp(&y)
            }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings_map_to_sentinel_tokens() {
        assert_eq!(
            listing_of("NYSE:BRK.B", "US"),
            Some(("US".into(), "BRK-B".into()))
        );
        assert_eq!(
            listing_of("BMFBOVESPA:PETR4", "BR"),
            Some(("B3".into(), "PETR4".into()))
        );
        assert_eq!(listing_of("OTC:XYZ", "US"), None);
        assert_eq!(listing_of("NASDAQ:AAPL", "BR"), None);
        assert_eq!(listing_of("BMFBOVESPA:PETR4F", "BR"), None);
        assert_eq!(listing_of("BMFBOVESPA:TAEE11F", "BR"), None);
        assert_eq!(
            listing_of("BMFBOVESPA:TAEE11", "BR"),
            Some(("B3".into(), "TAEE11".into()))
        );
        assert_eq!(
            listing_of("NYSE:BRKF", "US"),
            Some(("US".into(), "BRKF".into()))
        );
    }

    #[test]
    fn bounds_need_a_value_only_when_set() {
        assert!(within(None, None, None));
        assert!(!within(None, Some(1.0), None));
        assert!(within(Some(5.0), Some(1.0), Some(5.0)));
        assert!(!within(Some(5.1), None, Some(5.0)));
    }
}
