//! `MOST` market movers and `IMAP` heatmap served by the host (SPEC-0021 Amendment A3):
//! the Desktop-only `market.movers` and `market.heatmap` ops.
//!
//! Source: the personal-use TradingView stock screener (ported from PersonalBB's
//! `movers.py` / `marketmap_us.py`). One scanner call returns a whole market (or an index's
//! members) with change, performance, volume, market cap, sector and industry, so a market
//! costs one request per minute. Personal-use sources **off**: no request at all, the
//! equity class is `unavailable` with `NO_SOURCE` (honest empty state). Commodity movers
//! are ranked from the `GLCO` snapshot (Yahoo, or the keyed FRED spot fallback).
//!
//! Like `WEI`, everything lives in memory (display references, never a job, never
//! persisted): a request is answered from the cache, a due key is refreshed in the
//! background (one flight per key) and a cold key waits a bounded moment. Rule D3: a
//! snapshot captured after the request's `as_of` is withheld (`NOT_KNOWN_AS_OF`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::charts::{breadth_summary, BreadthMember, BreadthSummary};
use sentinel_core::shp1::{
    BreadthMemberDto, BreadthReq, BreadthResp, BreadthSummaryDto, HeatmapReq, HeatmapResp,
    HeatmapRowDto, IndexRowState, IndexSnapshotReq, IndexSnapshotRowDto, MonitorSourceDto,
    MoverRowDto, MoversClassDto, MoversReq, MoversResp, BREADTH_INDICES, HEATMAP_INDICES,
    INVALID_ARGUMENT, MOVERS_MARKETS, NO_SOURCE, UNIVERSE_GLCO_DEFAULT,
};
use sentinel_providers::personal::tradingview::{
    Cell, ScanFilter, ScanQuote, ScanRequest, ScanResult, ScanSymbols, TradingViewScanner,
};
use tokio::sync::watch;

use super::{MarketService, NOT_KNOWN_AS_OF};
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

/// Provider id of the screener.
const TRADINGVIEW: &str = "tradingview";
/// Refresh cadence of a market or an index (PersonalBB: 60–180 s).
const REFRESH_EVERY: SignedDuration = SignedDuration::from_secs(60);
/// How long a cold request waits for the first scan.
const COLD_WAIT: Duration = Duration::from_secs(6);
/// Rows of a market scan (sorted by traded value, after the liquidity floor).
const MARKET_ROWS: usize = 3_000;

/// One scanned universe.
#[derive(Debug)]
struct Snapshot {
    quotes: Vec<ScanQuote>,
    /// The breadth columns of an index's members (breadth keys only).
    breadth: Vec<BreadthMember>,
    /// The published index's day change (heatmap keys only).
    index_chg: Option<f64>,
    known_at: Timestamp,
}

#[derive(Debug, Default)]
struct Entry {
    snapshot: Option<Arc<Snapshot>>,
    error: Option<&'static str>,
    next: Option<Timestamp>,
    refreshing: bool,
}

/// What a key scans.
#[derive(Debug, Clone, Copy)]
enum Key {
    Movers(&'static str),
    Heatmap(&'static str),
    Breadth(&'static str),
}

impl Key {
    fn name(self) -> String {
        match self {
            Self::Movers(m) => format!("movers:{m}"),
            Self::Heatmap(i) => format!("heatmap:{i}"),
            Self::Breadth(i) => format!("breadth:{i}"),
        }
    }
}

/// The `market.movers` / `market.heatmap` service.
pub struct ScreenerService {
    clock: Arc<dyn HostClock>,
    scanner: Option<Arc<TradingViewScanner>>,
    commodities: Arc<MarketService>,
    cache: Mutex<HashMap<String, Entry>>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for ScreenerService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenerService")
            .field("scanner", &self.scanner.is_some())
            .finish_non_exhaustive()
    }
}

impl ScreenerService {
    /// `scanner` is `Some` only when personal-use sources are on; `commodities` is the
    /// `GLCO.DEFAULT` snapshot service (commodity movers).
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        scanner: Option<Arc<TradingViewScanner>>,
        commodities: Arc<MarketService>,
    ) -> Self {
        Self {
            clock,
            scanner,
            commodities,
            cache: Mutex::new(HashMap::new()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `market.movers`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn movers(
        self: &Arc<Self>,
        req: MoversReq,
    ) -> Result<MoversResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported market, window or n"))?;
        let market = MOVERS_MARKETS
            .iter()
            .copied()
            .find(|m| *m == req.market)
            .ok_or((INVALID_ARGUMENT, "unsupported market"))?;
        let key = Key::Movers(market);
        let glco_req = IndexSnapshotReq {
            universe: UNIVERSE_GLCO_DEFAULT.to_owned(),
            as_of: req.as_of.clone(),
        };
        let (_, glco) = tokio::join!(self.ensure(key), self.commodities.snapshot(glco_req));
        let n = req.n as usize;
        let window = Window::parse(&req.window);
        let (equity_source, equity_rows, equity_size, refreshing) = {
            let cache = self.lock();
            let entry = cache.get(&key.name());
            let (source, snap) = self.source_of(entry, as_of);
            let rows: Vec<&ScanQuote> = snap
                .map(|s| s.quotes.iter().filter(|q| liquid(q, market)).collect())
                .unwrap_or_default();
            let ranked = rank_equities(&rows, window, n);
            (
                source,
                ranked,
                rows.len(),
                entry.is_some_and(|e| e.refreshing),
            )
        };
        let mut rows = equity_rows;
        let mut classes = vec![MoversClassDto {
            asset_class: "equity".to_owned(),
            source: equity_source,
            universe_size: u32::try_from(equity_size).unwrap_or(u32::MAX),
        }];
        let glco_refreshing = match glco {
            Ok(resp) => {
                let (source, ranked, size) = rank_commodities(&resp.rows, window, n);
                rows.extend(ranked);
                classes.push(MoversClassDto {
                    asset_class: "commodity".to_owned(),
                    source,
                    universe_size: size,
                });
                resp.refreshing
            }
            Err(_) => false,
        };
        Ok(MoversResp {
            market: market.to_owned(),
            window: req.window,
            refreshing: refreshing || glco_refreshing,
            classes,
            rows,
        })
    }

    /// Answers `market.heatmap`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn heatmap(
        self: &Arc<Self>,
        req: HeatmapReq,
    ) -> Result<HeatmapResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported index or bad as_of"))?;
        let index = HEATMAP_INDICES
            .iter()
            .copied()
            .find(|i| *i == req.index)
            .ok_or((INVALID_ARGUMENT, "unsupported index"))?;
        let key = Key::Heatmap(index);
        self.ensure(key).await;
        let cache = self.lock();
        let entry = cache.get(&key.name());
        let (source, snap) = self.source_of(entry, as_of);
        let index_chg = snap.and_then(|s| s.index_chg);
        let rows = snap
            .map(|s| s.quotes.iter().map(|q| heatmap_row(q, index_chg)).collect())
            .unwrap_or_default();
        Ok(HeatmapResp {
            index: index.to_owned(),
            refreshing: entry.is_some_and(|e| e.refreshing),
            source,
            index_chg_pct: index_chg,
            rows,
        })
    }

    /// Answers `market.breadth` (parity batch J, `BRDTH`).
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn breadth(
        self: &Arc<Self>,
        req: BreadthReq,
    ) -> Result<BreadthResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported index or bad as_of"))?;
        let index = BREADTH_INDICES
            .iter()
            .copied()
            .find(|i| *i == req.index)
            .ok_or((INVALID_ARGUMENT, "unsupported index"))?;
        let key = Key::Breadth(index);
        self.ensure(key).await;
        let cache = self.lock();
        let entry = cache.get(&key.name());
        let (source, snap) = self.source_of(entry, as_of);
        let (summary, members) = match snap {
            Some(s) => (
                Some(summary_dto(&breadth_summary(&s.breadth))),
                s.breadth.iter().map(member_dto).collect(),
            ),
            None => (None, Vec::new()),
        };
        Ok(BreadthResp {
            index: index.to_owned(),
            refreshing: entry.is_some_and(|e| e.refreshing),
            source,
            summary,
            members,
        })
    }

    /// State and the visible snapshot of a key at `as_of`.
    fn source_of<'a>(
        &self,
        entry: Option<&'a Entry>,
        as_of: Timestamp,
    ) -> (MonitorSourceDto, Option<&'a Snapshot>) {
        let mut source = MonitorSourceDto {
            state: IndexRowState::Unavailable,
            reason: None,
            source: None,
            personal_use: false,
            known_at: None,
            delay_minutes: None,
        };
        if self.scanner.is_none() {
            source.reason = Some(NO_SOURCE.to_owned());
            return (source, None);
        }
        let Some(entry) = entry else {
            source.state = IndexRowState::Pending;
            return (source, None);
        };
        match (&entry.snapshot, entry.error) {
            (Some(snap), _) if snap.known_at <= as_of => {
                source.state = IndexRowState::Live;
                source.source = Some(TRADINGVIEW.to_owned());
                source.personal_use = true;
                source.known_at = Some(rfc3339(snap.known_at));
                source.delay_minutes = snap.quotes.iter().find_map(|q| q.delay_minutes);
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
    async fn ensure(self: &Arc<Self>, key: Key) {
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

    fn maybe_refresh(self: &Arc<Self>, key: Key) -> bool {
        let Some(scanner) = self.scanner.clone() else {
            return false;
        };
        let now = self.clock.now();
        {
            let mut cache = self.lock();
            let entry = cache.entry(key.name()).or_default();
            if entry.refreshing || entry.next.is_some_and(|n| now < n) {
                return false;
            }
            entry.refreshing = true;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let result = fetch(&scanner, key, now).await;
            let now = this.clock.now();
            {
                let mut cache = this.lock();
                let entry = cache.entry(key.name()).or_default();
                entry.refreshing = false;
                entry.next = Some(now + REFRESH_EVERY);
                match result {
                    Ok(snap) => {
                        entry.snapshot = Some(Arc::new(snap));
                        entry.error = None;
                    }
                    Err(code) => {
                        tracing::warn!(code, key = %key.name(), "screener: scan failed");
                        entry.error = Some(code);
                    }
                }
            }
            this.progress.send_modify(|n| *n = n.wrapping_add(1));
        });
        true
    }
}

/// Scanner request of a movers market: primary stock listings above a US$ market-cap
/// and traded-value floor (PersonalBB `movers.WORLD`), sorted by traded value.
fn movers_request(market: &'static str) -> ScanRequest {
    let (path, markets, mcap, traded): (&'static str, Option<Vec<&'static str>>, f64, f64) =
        match market {
            "US" => ("america", None, 2e9, 1e7),
            "BR" => ("brazil", None, 1e8, 1e6),
            "EU" => (
                "global",
                Some(vec![
                    "uk",
                    "germany",
                    "france",
                    "netherlands",
                    "switzerland",
                    "italy",
                    "spain",
                    "sweden",
                ]),
                2e9,
                2e6,
            ),
            "ASIA" => (
                "global",
                Some(vec![
                    "japan",
                    "hongkong",
                    "china",
                    "korea",
                    "taiwan",
                    "india",
                    "australia",
                ]),
                2e9,
                3e6,
            ),
            _ => ("global", None, 1e10, 2e7),
        };
    // B3 lists hundreds of BDRs (foreign depositary receipts, `…34`): they are not Brazilian
    // movers, so B3 keeps ordinary stocks and units only. Elsewhere ADRs/DRs stay in.
    let types: &[&str] = if market == "BR" {
        &["stock"]
    } else {
        &["stock", "dr"]
    };
    let mut filters = vec![
        ScanFilter::one_of("type", types),
        ScanFilter::at_least("market_cap_basic", mcap),
        ScanFilter::at_least("Value.Traded", traded),
    ];
    // B3's preferred lines (PETR4, ITUB4) are not the primary listing: keep them.
    if market != "BR" {
        filters.push(ScanFilter::equals(
            "is_primary",
            sentinel_providers::personal::tradingview::FilterValue::Bool(true),
        ));
    }
    if market == "US" {
        filters.push(ScanFilter::one_of("exchange", &["NASDAQ", "NYSE", "AMEX"]));
    }
    ScanRequest {
        market: path,
        markets,
        columns: Vec::new(),
        filters,
        sort: Some(("Value.Traded", true)),
        limit: MARKET_ROWS,
        usd: true,
        symbols: None,
    }
}

/// `(scanner path, symbol set, index ticker, member cap)` of a heatmap index
/// (PersonalBB `marketmap_us.INDEXES` / `wsboards.INDEXES`).
fn heatmap_spec(index: &str) -> (&'static str, &'static str, &'static str, usize) {
    match index {
        "NDX" => ("america", "SYML:NASDAQ;NDX", "NASDAQ:NDX", 150),
        "DJI" => ("america", "SYML:DJ;DJI", "DJ:DJI", 50),
        "IBOV" => ("brazil", "SYML:BMFBOVESPA;IBOV", "BMFBOVESPA:IBOV", 200),
        _ => ("america", "SYML:SP;SPX", "SP:SPX", 600),
    }
}

/// Scans `key`. `started` stamps an empty answer (rows carry their own capture time).
async fn fetch(
    scanner: &TradingViewScanner,
    key: Key,
    started: Timestamp,
) -> Result<Snapshot, &'static str> {
    match key {
        Key::Movers(market) => {
            let (_, quotes) = scanner
                .scan_quotes(movers_request(market))
                .await
                .map_err(|e| provider_error_code(&e))?;
            let known_at = quotes.first().map(|q| q.known_at);
            Ok(Snapshot {
                known_at: known_at.unwrap_or(started),
                quotes,
                breadth: Vec::new(),
                index_chg: None,
            })
        }
        Key::Breadth(index) => {
            let (path, set, _, cap) = heatmap_spec(index);
            let req = ScanRequest {
                market: path,
                markets: None,
                columns: BREADTH_COLUMNS.to_vec(),
                filters: Vec::new(),
                sort: Some(("market_cap_basic", true)),
                limit: cap,
                usd: false,
                symbols: Some(ScanSymbols::SymbolSet(set.to_owned())),
            };
            let result = scanner
                .scan(&req)
                .await
                .map_err(|e| provider_error_code(&e))?;
            let members = breadth_members(&result);
            if members.is_empty() || result.all_null("close") {
                // The index's symbol set changed: an empty breadth is drift, not data.
                return Err(sentinel_core::shp1::UPSTREAM);
            }
            Ok(Snapshot {
                known_at: result.captured_at,
                quotes: Vec::new(),
                breadth: members,
                index_chg: None,
            })
        }
        Key::Heatmap(index) => {
            let (path, set, ticker, cap) = heatmap_spec(index);
            let members = ScanRequest {
                market: path,
                markets: None,
                columns: Vec::new(),
                filters: Vec::new(),
                sort: Some(("market_cap_basic", true)),
                limit: cap,
                usd: false,
                symbols: Some(ScanSymbols::SymbolSet(set.to_owned())),
            };
            let (_, quotes) = scanner
                .scan_quotes(members)
                .await
                .map_err(|e| provider_error_code(&e))?;
            if quotes.is_empty() {
                // The index's symbol set changed: an empty map is drift, not data.
                return Err(sentinel_core::shp1::UPSTREAM);
            }
            let level = ScanRequest {
                market: "global",
                markets: Some(Vec::new()),
                columns: vec!["name", "close", "change"],
                filters: Vec::new(),
                sort: None,
                limit: 5,
                usd: false,
                symbols: Some(ScanSymbols::Tickers(vec![ticker.to_owned()])),
            };
            // The published index move is a nicety: its failure keeps the map.
            let index_chg = match scanner.scan(&level).await {
                Ok(res) => res
                    .rows
                    .iter()
                    .find(|r| r.symbol == ticker)
                    .and_then(|r| r.cells.get(2))
                    .and_then(sentinel_providers::personal::tradingview::Cell::number),
                Err(e) => {
                    tracing::warn!(
                        code = provider_error_code(&e),
                        "screener: index level failed"
                    );
                    None
                }
            };
            let known_at = quotes.first().map(|q| q.known_at);
            Ok(Snapshot {
                known_at: known_at.unwrap_or(started),
                quotes,
                breadth: Vec::new(),
                index_chg,
            })
        }
    }
}

/// Scanner columns of a breadth member, in [`breadth_members`] order.
const BREADTH_COLUMNS: [&str; 19] = [
    "name",
    "description",
    "close",
    "change",
    "Value.Traded",
    "high",
    "low",
    "SMA20",
    "SMA50",
    "SMA200",
    "price_52_week_high",
    "price_52_week_low",
    "High.1M",
    "Low.1M",
    "Perf.1M",
    "Perf.3M",
    "sector",
    "volume",
    "market_cap_basic",
];

/// The breadth members of a scan (PersonalBB `breadth._member_stats`, from the
/// screener's own averages and ranges instead of stored bars).
fn breadth_members(result: &ScanResult) -> Vec<BreadthMember> {
    let idx: Vec<Option<usize>> = BREADTH_COLUMNS.iter().map(|c| result.col(c)).collect();
    result
        .rows
        .iter()
        .map(|row| {
            let cell = |i: usize| idx[i].and_then(|j| row.cells.get(j));
            let num = |i: usize| cell(i).and_then(Cell::number).filter(|v| v.is_finite());
            let text = |i: usize| cell(i).and_then(Cell::text).map(str::to_owned);
            BreadthMember {
                ticker: text(0).unwrap_or_else(|| {
                    row.symbol
                        .split_once(':')
                        .map_or(row.symbol.clone(), |(_, t)| t.to_owned())
                }),
                name: text(1),
                close: num(2),
                change_pct: num(3),
                traded_value: num(4),
                high: num(5),
                low: num(6),
                sma20: num(7),
                sma50: num(8),
                sma200: num(9),
                high_52w: num(10),
                low_52w: num(11),
                high_1m: num(12),
                low_1m: num(13),
                perf_1m: num(14),
                perf_3m: num(15),
                sector: text(16),
                volume: num(17),
            }
        })
        .collect()
}

fn summary_dto(s: &BreadthSummary) -> BreadthSummaryDto {
    BreadthSummaryDto {
        members: s.members,
        advancers: s.advancers,
        decliners: s.decliners,
        unchanged: s.unchanged,
        net_advance_ratio: s.net_advance_ratio,
        above_sma20: s.above_sma20,
        above_sma50: s.above_sma50,
        above_sma200: s.above_sma200,
        new_highs_52w: s.new_highs_52w,
        new_lows_52w: s.new_lows_52w,
        new_highs_1m: s.new_highs_1m,
        new_lows_1m: s.new_lows_1m,
        up_1m: s.up_1m,
        up_3m: s.up_3m,
        up_down_volume: s.up_down_volume,
        trin: s.trin,
        mean_change_pct: s.mean_change_pct,
    }
}

fn member_dto(m: &BreadthMember) -> BreadthMemberDto {
    let vs = |avg: Option<f64>| {
        m.close
            .zip(avg)
            .filter(|(_, a)| *a > 0.0)
            .map(|(c, a)| (c / a - 1.0) * 100.0)
    };
    BreadthMemberDto {
        ticker: m.ticker.clone(),
        name: m.name.clone(),
        sector: m.sector.clone(),
        close: m.close,
        change_pct: m.change_pct,
        perf_1m: m.perf_1m,
        perf_3m: m.perf_3m,
        vs_sma50_pct: vs(m.sma50),
        vs_sma200_pct: vs(m.sma200),
        high_52w: m.high.zip(m.high_52w).is_some_and(|(h, x)| h >= x),
        low_52w: m.low.zip(m.low_52w).is_some_and(|(l, x)| l <= x),
        traded_value: m.traded_value,
    }
}

/// A movers window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Window {
    Day,
    Week,
    Month,
    Ytd,
}

impl Window {
    fn parse(w: &str) -> Self {
        match w {
            "5D" => Self::Week,
            "1M" => Self::Month,
            "YTD" => Self::Ytd,
            _ => Self::Day,
        }
    }

    /// Change of a listing over the window, percent (`5D` reads the screener's one-week
    /// performance).
    fn of(self, q: &ScanQuote) -> Option<f64> {
        match self {
            Self::Day => q.change_pct,
            Self::Week => q.perf_w,
            Self::Month => q.perf_1m,
            Self::Ytd => q.perf_ytd,
        }
    }
}

/// Liquid, tradeable rows only: a price, a trade today, and no B3 fractional lot
/// (`PETR4F`; PersonalBB `movers.liquid`).
fn liquid(q: &ScanQuote, market: &str) -> bool {
    q.close.is_some_and(|c| c > 0.0)
        && q.traded_value.is_some_and(|t| t > 0.0)
        && !(market == "BR" && q.ticker.ends_with('F'))
}

fn net_of(last: Option<f64>, chg_pct: f64) -> Option<f64> {
    let last = last?;
    let base = last / (1.0 + chg_pct / 100.0);
    Some(last - base).filter(|v| v.is_finite())
}

fn mover_row(q: &ScanQuote, direction: &str, rank: usize, chg: f64) -> MoverRowDto {
    MoverRowDto {
        direction: direction.to_owned(),
        rank: u32::try_from(rank).unwrap_or(u32::MAX),
        instrument: format!("tv:{}", q.symbol),
        symbol: q.ticker.clone(),
        name: q.name.clone().unwrap_or_else(|| q.ticker.clone()),
        asset_class: "equity".to_owned(),
        last: q.close,
        chg_pct: chg,
        net: net_of(q.close, chg),
        volume: q.volume,
        traded_value: q.traded_value,
        mcap_usd: q.market_cap,
        currency: q.currency.clone(),
        sector: q.sector.clone(),
    }
}

/// Top `n` gainers (change > 0, descending), losers (change < 0, ascending) and most
/// active (traded value, US$, descending). Ties break on the listing id (deterministic).
fn rank_equities(rows: &[&ScanQuote], window: Window, n: usize) -> Vec<MoverRowDto> {
    let with_chg: Vec<(&ScanQuote, f64)> = rows
        .iter()
        .filter_map(|q| window.of(q).map(|c| (*q, c)))
        .collect();
    let mut gainers: Vec<&(&ScanQuote, f64)> = with_chg.iter().filter(|(_, c)| *c > 0.0).collect();
    gainers.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| a.0.symbol.cmp(&b.0.symbol))
    });
    let mut losers: Vec<&(&ScanQuote, f64)> = with_chg.iter().filter(|(_, c)| *c < 0.0).collect();
    losers.sort_by(|a, b| {
        a.1.total_cmp(&b.1)
            .then_with(|| a.0.symbol.cmp(&b.0.symbol))
    });
    let mut active: Vec<&(&ScanQuote, f64)> = with_chg.iter().collect();
    active.sort_by(|a, b| {
        b.0.traded_value
            .unwrap_or(0.0)
            .total_cmp(&a.0.traded_value.unwrap_or(0.0))
            .then_with(|| a.0.symbol.cmp(&b.0.symbol))
    });
    let mut out = Vec::new();
    for (direction, list) in [("gainers", gainers), ("losers", losers), ("active", active)] {
        out.extend(
            list.into_iter()
                .take(n)
                .enumerate()
                .map(|(i, (q, c))| mover_row(q, direction, i + 1, *c)),
        );
    }
    out
}

/// Commodity movers from the `GLCO` rows: change over the window from the row's
/// reference closes (`1D` previous close, `5D`, `1M`, `YTD` bases). No `active` list
/// (the snapshot carries no traded value).
fn rank_commodities(
    rows: &[IndexSnapshotRowDto],
    window: Window,
    n: usize,
) -> (MonitorSourceDto, Vec<MoverRowDto>, u32) {
    let served: Vec<&IndexSnapshotRowDto> = rows
        .iter()
        .filter(|r| matches!(r.state, IndexRowState::Live | IndexRowState::Eod))
        .collect();
    let mut source = MonitorSourceDto {
        state: IndexRowState::Unavailable,
        reason: None,
        source: None,
        personal_use: false,
        known_at: None,
        delay_minutes: None,
    };
    if let Some(first) = served.first() {
        source.state = first.state;
        source.source.clone_from(&first.source);
        source.personal_use = served.iter().any(|r| r.personal_use);
        source.known_at = served.iter().filter_map(|r| r.known_at.clone()).max();
        source.delay_minutes = served.iter().find_map(|r| r.delay_minutes);
    } else if rows.iter().any(|r| r.state == IndexRowState::Pending) {
        source.state = IndexRowState::Pending;
    } else {
        source.reason = rows
            .iter()
            .find_map(|r| r.reason.clone())
            .or_else(|| Some(NO_SOURCE.to_owned()));
    }
    let with_chg: Vec<(&IndexSnapshotRowDto, f64)> = served
        .iter()
        .filter_map(|r| {
            let last = r.last?;
            let base = match window {
                Window::Day => r.prev_close,
                Window::Week => r.close_5d,
                Window::Month => r.close_1m,
                Window::Ytd => r.ytd_base,
            }?;
            (base > 0.0)
                .then(|| (last / base - 1.0) * 100.0)
                .filter(|c| c.is_finite())
                .map(|c| (*r, c))
        })
        .collect();
    let mut gainers: Vec<&(&IndexSnapshotRowDto, f64)> =
        with_chg.iter().filter(|(_, c)| *c > 0.0).collect();
    gainers.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| a.0.index_id.cmp(&b.0.index_id))
    });
    let mut losers: Vec<&(&IndexSnapshotRowDto, f64)> =
        with_chg.iter().filter(|(_, c)| *c < 0.0).collect();
    losers.sort_by(|a, b| {
        a.1.total_cmp(&b.1)
            .then_with(|| a.0.index_id.cmp(&b.0.index_id))
    });
    let mut out = Vec::new();
    for (direction, list) in [("gainers", gainers), ("losers", losers)] {
        out.extend(list.into_iter().take(n).enumerate().map(|(i, (r, c))| {
            let code = r.index_id.trim_start_matches("cmd:").to_owned();
            MoverRowDto {
                direction: direction.to_owned(),
                rank: u32::try_from(i + 1).unwrap_or(u32::MAX),
                instrument: r.index_id.clone(),
                symbol: code.clone(),
                name: code,
                asset_class: "commodity".to_owned(),
                last: r.last,
                chg_pct: *c,
                net: net_of(r.last, *c),
                volume: None,
                traded_value: None,
                mcap_usd: None,
                currency: None,
                sector: None,
            }
        }));
    }
    let size = u32::try_from(served.len()).unwrap_or(u32::MAX);
    (source, out, size)
}

/// TradingView sector → Sentinel sector (nearest GICS-like sector; PersonalBB
/// `marketmap_us.TV_TO_GICS`, industry overrides first). Unmapped → `Other`.
#[must_use]
pub fn sentinel_sector(sector: Option<&str>, industry: Option<&str>) -> &'static str {
    match industry {
        Some("Real Estate Investment Trusts" | "Real Estate Development") => {
            return "Real Estate";
        }
        Some("Investment Trusts/Mutual Funds") => return "Financials",
        _ => {}
    }
    match sector.unwrap_or_default() {
        "Electronic Technology" | "Technology Services" => "Technology",
        "Finance" => "Financials",
        "Health Technology" | "Health Services" => "Health Care",
        "Retail Trade" | "Consumer Durables" | "Consumer Services" => "Consumer Discretionary",
        "Consumer Non-Durables" => "Consumer Staples",
        "Energy Minerals" => "Energy",
        "Utilities" => "Utilities",
        "Communications" => "Communication Services",
        "Producer Manufacturing"
        | "Industrial Services"
        | "Transportation"
        | "Commercial Services"
        | "Distribution Services" => "Industrials",
        "Process Industries" | "Non-Energy Minerals" => "Materials",
        _ => "Other",
    }
}

fn heatmap_row(q: &ScanQuote, index_chg: Option<f64>) -> HeatmapRowDto {
    // Size by this share class (dual-class companies are not counted twice):
    // last × float shares, else × total shares, else the company-level cap.
    let mcap = q
        .close
        .and_then(|c| q.float_shares.or(q.total_shares).map(|s| c * s))
        .filter(|v| v.is_finite() && *v > 0.0)
        .or(q.market_cap);
    HeatmapRowDto {
        instrument: format!("tv:{}", q.symbol),
        symbol: q.ticker.clone(),
        name: q.name.clone().unwrap_or_else(|| q.ticker.clone()),
        sector: sentinel_sector(q.sector.as_deref(), q.industry.as_deref()).to_owned(),
        industry: q.industry.clone().unwrap_or_else(|| "Other".to_owned()),
        last: q.close,
        chg_pct: q.change_pct,
        chg_vs_index_pct: q
            .change_pct
            .zip(index_chg)
            .map(|(c, i)| c - i)
            .filter(|v| v.is_finite()),
        ytd_pct: q.perf_ytd,
        volume: q.volume,
        rel_volume: q.rel_volume,
        mcap,
        currency: q.currency.clone(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn quote(symbol: &str, chg: f64, traded: f64) -> ScanQuote {
        let ticker = symbol.split_once(':').unwrap().1.to_owned();
        ScanQuote {
            symbol: symbol.to_owned(),
            ticker,
            name: None,
            close: Some(10.0),
            change_pct: Some(chg),
            volume: Some(1.0),
            traded_value: Some(traded),
            market_cap: Some(1e9),
            float_shares: None,
            total_shares: None,
            currency: Some("USD".into()),
            sector: Some("Finance".into()),
            industry: None,
            delay_minutes: Some(15),
            perf_w: Some(-chg),
            perf_1m: None,
            perf_ytd: None,
            rel_volume: None,
            kind: Some("stock".into()),
            known_at: "2026-12-08T18:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn ranking_splits_directions_and_breaks_ties_by_symbol() {
        let qs = [
            quote("X:A", 5.0, 10.0),
            quote("X:B", 5.0, 30.0),
            quote("X:C", -2.0, 20.0),
            quote("X:D", 0.0, 40.0),
        ];
        let refs: Vec<&ScanQuote> = qs.iter().collect();
        let rows = rank_equities(&refs, Window::Day, 10);
        let pick = |d: &str| -> Vec<String> {
            rows.iter()
                .filter(|r| r.direction == d)
                .map(|r| r.symbol.clone())
                .collect()
        };
        assert_eq!(pick("gainers"), ["A", "B"]);
        assert_eq!(pick("losers"), ["C"]);
        assert_eq!(pick("active"), ["D", "B", "C", "A"]);
        // The 5D window reads the one-week performance.
        let week = rank_equities(&refs, Window::Week, 1);
        assert_eq!(week[0].symbol, "C");
        assert!((week[0].chg_pct - 2.0).abs() < 1e-12);
        let net = rows[0].net.unwrap();
        assert!((net - (10.0 - 10.0 / 1.05)).abs() < 1e-9);
    }

    #[test]
    fn liquidity_drops_fractional_b3_lots() {
        let q = quote("BMFBOVESPA:PETR4F", 1.0, 5.0);
        assert!(!liquid(&q, "BR"));
        assert!(liquid(&q, "US"));
        let mut dead = quote("X:A", 1.0, 0.0);
        assert!(!liquid(&dead, "US"));
        dead.traded_value = Some(1.0);
        dead.close = None;
        assert!(!liquid(&dead, "US"));
    }

    #[test]
    fn sectors_map_to_the_sentinel_taxonomy() {
        assert_eq!(
            sentinel_sector(Some("Electronic Technology"), None),
            "Technology"
        );
        assert_eq!(
            sentinel_sector(Some("Finance"), Some("Real Estate Investment Trusts")),
            "Real Estate"
        );
        assert_eq!(sentinel_sector(Some("Miscellaneous"), None), "Other");
        assert_eq!(sentinel_sector(None, None), "Other");
    }
}
