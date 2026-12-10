//! `GC` yield curves and `WIRP` implied policy-rate paths behind the Desktop-only
//! `market.rates` op (SPEC-0021 Amendment A5).
//!
//! Display references kept in host memory, never persisted:
//! * `GC.US`: the FRED constant-maturity Treasury yields `DGS1MO`…`DGS30` (BYOK key from
//!   the vault; latest, −1 week, −1 month, −1 year by observation date). Without a usable
//!   FRED key and with personal-use sources on, the TradingView `TVC:USxxY` yields
//!   (compares derived from the scanner's performance columns).
//! * `GC.BR`: the B3 DI1 futures rates from the personal-use TradingView scanner, one
//!   point per contract (compares are the same contracts' past rates).
//! * `WIRP.BR`: market-implied rates after each Copom meeting from DI1 forward rates
//!   (personal use), and the BCB Focus survey median per meeting (official, keyless),
//!   against the Selic target (SGS 432).
//! * `WIRP.US`: market-implied effective fed funds after each FOMC meeting from the CBOT
//!   30-day fed funds futures (personal use), chained month by month, against the FRED
//!   effective rate and target range when a key is present.
//!
//! Rule D3: a scanner capture after `as_of` is withheld; official observations are
//! filtered by their own `known_at` / `realtime_end`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use sentinel_core::provider::DataProvider;
use sentinel_core::shp1::{
    IndexRowState, MonitorSourceDto, RateCurveDto, RatePointDto, RatesReq, RatesResp,
    INVALID_ARGUMENT, MAX_RATE_POINTS, MISSING_CREDENTIAL, NO_SOURCE, STORAGE, VAULT_LOCKED,
};
use sentinel_core::{DataHubTopic, ProviderId, ProviderRequest, SeriesId};
use sentinel_providers::official::bcb::{Bcb, BcbConfig};
use sentinel_providers::official::fred_alfred::FredAlfred;
use sentinel_providers::personal::tradingview::{ScanRequest, ScanSymbols, TradingViewScanner};
use sentinel_providers::{HttpGateway, SecretString};
use tokio::sync::watch;

use super::cb_calendar::{event_instant, CB_CALENDAR};
use super::{fetch_fred, NOT_KNOWN_AS_OF};
use crate::clock::{rfc3339, HostClock, ProviderClock};
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::ingest::macro_sync::FRED_ALFRED;
use crate::ingest::source::{extract_error_code, provider_error_code};
use crate::vault::VaultHost;

/// Scanner cadence (delayed futures quotes).
const SCAN_EVERY: SignedDuration = SignedDuration::from_secs(5 * 60);
/// Official series cadence.
const OFFICIAL_EVERY: SignedDuration = SignedDuration::from_hours(1);
/// Retry of a source whose key was missing or whose vault was locked.
const CREDENTIAL_RETRY: SignedDuration = SignedDuration::from_secs(15);
/// How long a cold request waits for its sources.
const COLD_WAIT: Duration = Duration::from_secs(8);
/// The source answered with nothing usable.
const NO_DATA: &str = "NO_DATA";
/// Average spread of the overnight DI (CDI) under the Selic target, percentage points.
pub const CDI_SELIC_SPREAD: f64 = 0.10;

/// FRED Treasury constant maturities: `(label, series, years)`.
pub const UST_FRED: [(&str, &str, f64); 11] = [
    ("1M", "DGS1MO", 1.0 / 12.0),
    ("3M", "DGS3MO", 0.25),
    ("6M", "DGS6MO", 0.5),
    ("1Y", "DGS1", 1.0),
    ("2Y", "DGS2", 2.0),
    ("3Y", "DGS3", 3.0),
    ("5Y", "DGS5", 5.0),
    ("7Y", "DGS7", 7.0),
    ("10Y", "DGS10", 10.0),
    ("20Y", "DGS20", 20.0),
    ("30Y", "DGS30", 30.0),
];
/// TradingView Treasury yields (the bills are quoted as prices there and are left out).
pub const UST_TV: [(&str, &str, f64); 7] = [
    ("2Y", "TVC:US02Y", 2.0),
    ("3Y", "TVC:US03Y", 3.0),
    ("5Y", "TVC:US05Y", 5.0),
    ("7Y", "TVC:US07Y", 7.0),
    ("10Y", "TVC:US10Y", 10.0),
    ("20Y", "TVC:US20Y", 20.0),
    ("30Y", "TVC:US30Y", 30.0),
];
/// Futures month codes, January first.
const MONTH_CODES: [char; 12] = ['F', 'G', 'H', 'J', 'K', 'M', 'N', 'Q', 'U', 'V', 'X', 'Z'];
/// Scanner columns of a rates scan.
const SCAN_COLUMNS: [&str; 5] = ["close", "expiration", "Perf.W", "Perf.1M", "Perf.Y"];
/// Compare curves of `GC`: `(id, label)`.
const COMPARES: [(&str, &str); 4] = [
    ("latest", "Latest"),
    ("1W", "1 week ago"),
    ("1M", "1 month ago"),
    ("1Y", "1 year ago"),
];

/// A source of the service (one cache slot each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Src {
    /// FRED `DGS*` curve.
    FredCurve,
    /// FRED `EFFR`, `DFEDTARU`, `DFEDTARL`.
    FredPolicy,
    /// TradingView Treasury yields.
    TvUst,
    /// TradingView DI1 chain.
    TvDi1,
    /// TradingView 30-day fed funds chain.
    TvZq,
    /// BCB SGS 432 and the Focus Selic medians per meeting.
    Bcb,
}

/// One official observation.
#[derive(Debug, Clone, Copy)]
struct Point {
    date: Date,
    value: f64,
    known_at: Timestamp,
    realtime_end: Option<Timestamp>,
}

impl Point {
    fn visible(&self, as_of: Timestamp) -> bool {
        self.known_at <= as_of && self.realtime_end.is_none_or(|end| as_of < end)
    }
}

/// One scanner row.
#[derive(Debug, Clone)]
struct Quote {
    symbol: String,
    close: Option<f64>,
    expiry: Option<Date>,
    /// `Perf.W`, `Perf.1M`, `Perf.Y` (percent).
    perf: [Option<f64>; 3],
}

#[derive(Debug)]
enum Payload {
    Series(HashMap<String, Result<Vec<Point>, &'static str>>),
    Quotes {
        rows: Vec<Quote>,
        captured_at: Timestamp,
    },
}

#[derive(Debug, Default)]
struct Slot {
    data: Option<Result<Arc<Payload>, &'static str>>,
    next: Option<Timestamp>,
    refreshing: bool,
}

/// The `market.rates` service.
pub struct RatesService {
    clock: Arc<dyn HostClock>,
    scanner: Option<Arc<TradingViewScanner>>,
    bcb_gateway: Option<Arc<HttpGateway>>,
    fred_gateway: Option<Arc<HttpGateway>>,
    vault: Arc<VaultHost>,
    slots: Mutex<HashMap<Src, Slot>>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for RatesService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RatesService")
            .field("scanner", &self.scanner.is_some())
            .finish_non_exhaustive()
    }
}

fn utc_date(t: Timestamp) -> Date {
    jiff::tz::TimeZone::UTC.to_datetime(t).date()
}

fn years_between(from: Date, to: Date) -> f64 {
    let days = (to - from).get_days();
    f64::from(days) / 365.25
}

fn source_dto(
    state: IndexRowState,
    reason: Option<&str>,
    source: Option<&str>,
    personal_use: bool,
    known_at: Option<Timestamp>,
) -> MonitorSourceDto {
    MonitorSourceDto {
        state,
        reason: reason.map(str::to_owned),
        source: source.map(str::to_owned),
        personal_use,
        known_at: known_at.map(rfc3339),
        delay_minutes: None,
    }
}

fn missing_curve(id: &str, label: &str, state: IndexRowState, reason: &str) -> RateCurveDto {
    RateCurveDto {
        id: id.to_owned(),
        label: label.to_owned(),
        date: None,
        source: source_dto(state, Some(reason), None, false, None),
        points: Vec::new(),
    }
}

/// The `YYYYMMDD` number of the scanner's `expiration` column as a date.
fn expiry_of(v: f64) -> Option<Date> {
    if !(19_000_101.0..=99_991_231.0).contains(&v) || v.fract() != 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let n = v as i64;
    let year = i16::try_from(n / 10_000).ok()?;
    let month = i8::try_from((n / 100) % 100).ok()?;
    let day = i8::try_from(n % 100).ok()?;
    Date::new(year, month, day).ok()
}

/// `PREFIX<month code><YYYY>` tickers of the next `months` monthly contracts from
/// `today`'s month (`skip_current` starts at the next month).
fn monthly_tickers(prefix: &str, today: Date, months: i32, skip_current: bool) -> Vec<String> {
    let start = i32::from(skip_current);
    (start..start + months)
        .filter_map(|k| {
            let first = today.first_of_month().checked_add(k.months()).ok()?;
            let code = MONTH_CODES.get(usize::try_from(first.month() - 1).ok()?)?;
            Some(format!("{prefix}{code}{}", first.year()))
        })
        .collect()
}

/// The DI1 chain: the next 24 monthly contracts and the January contracts out to ten
/// years (deduplicated, in maturity order).
pub fn di1_tickers(today: Date) -> Vec<String> {
    let mut out = monthly_tickers("BMFBOVESPA:DI1", today, 24, true);
    for y in 1..=10 {
        let t = format!("BMFBOVESPA:DI1F{}", today.year() + y);
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// The 30-day fed funds chain: the current month and the next twelve.
pub fn zq_tickers(today: Date) -> Vec<String> {
    monthly_tickers("CBOT:ZQ", today, 13, false)
}

/// The contract month (`YYYY`, `M`) of a `…<code><YYYY>` futures symbol.
fn contract_month(symbol: &str) -> Option<(i16, i8)> {
    let tail = symbol.get(symbol.len().checked_sub(5)?..)?;
    let code = tail.chars().next()?;
    let month = MONTH_CODES.iter().position(|c| *c == code)?;
    let year: i16 = tail.get(1..)?.parse().ok()?;
    Some((year, i8::try_from(month + 1).ok()?))
}

/// A value `perf` percent before `close` (the scanner's performance columns).
fn past_value(close: f64, perf: Option<f64>) -> Option<f64> {
    let p = perf?;
    let base = 1.0 + p / 100.0;
    (base.is_finite() && base > 0.0).then(|| close / base)
}

impl RatesService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        scanner: Option<Arc<TradingViewScanner>>,
        bcb_gateway: Option<Arc<HttpGateway>>,
        fred_gateway: Option<Arc<HttpGateway>>,
        vault: Arc<VaultHost>,
    ) -> Self {
        Self {
            clock,
            scanner,
            bcb_gateway,
            fred_gateway,
            vault,
            slots: Mutex::new(HashMap::new()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Src, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `market.rates`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn rates(
        self: &Arc<Self>,
        req: RatesReq,
    ) -> Result<RatesResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported key or bad as_of"))?;
        let key = req.key.as_str();
        let mut progress = self.progress.subscribe();
        let deadline = tokio::time::Instant::now() + COLD_WAIT;
        loop {
            let needed = self.needed(key);
            let mut cold = false;
            for src in &needed {
                self.maybe_refresh(*src);
                cold |= self
                    .lock()
                    .get(src)
                    .is_none_or(|s| s.data.is_none() && s.refreshing);
            }
            if !cold {
                break;
            }
            if tokio::time::timeout_at(deadline, progress.changed())
                .await
                .is_err()
            {
                break;
            }
        }
        // `needed` takes the lock itself: never call it while `slots` is held.
        let needed = self.needed(key);
        let slots = self.lock();
        let refreshing = needed
            .iter()
            .any(|s| slots.get(s).is_some_and(|s| s.refreshing));
        let view = View {
            slots: &slots,
            as_of,
            today: utc_date(as_of.min(self.clock.now())),
            personal: self.scanner.is_some(),
        };
        let mut resp = match key {
            "GC.US" => view.gc_us(),
            "GC.BR" => view.gc_br(),
            "WIRP.BR" => view.wirp_br(),
            _ => view.wirp_us(),
        };
        resp.key = key.to_owned();
        resp.refreshing = refreshing;
        Ok(resp)
    }

    /// The sources a key reads now (`GC.US` falls back to the scanner only once FRED
    /// failed).
    fn needed(&self, key: &str) -> Vec<Src> {
        let scan = self.scanner.is_some();
        match key {
            "GC.US" => {
                let fred_failed = self
                    .lock()
                    .get(&Src::FredCurve)
                    .is_some_and(|s| matches!(s.data, Some(Err(_))));
                let mut v = vec![Src::FredCurve];
                if scan && fred_failed {
                    v.push(Src::TvUst);
                }
                v
            }
            "GC.BR" => {
                if scan {
                    vec![Src::TvDi1]
                } else {
                    Vec::new()
                }
            }
            "WIRP.BR" => {
                let mut v = vec![Src::Bcb];
                if scan {
                    v.push(Src::TvDi1);
                }
                v
            }
            _ => {
                let mut v = vec![Src::FredPolicy];
                if scan {
                    v.push(Src::TvZq);
                }
                v
            }
        }
    }

    fn maybe_refresh(self: &Arc<Self>, src: Src) {
        let now = self.clock.now();
        {
            let mut slots = self.lock();
            let slot = slots.entry(src).or_default();
            if slot.refreshing || slot.next.is_some_and(|n| now < n) {
                return;
            }
            slot.refreshing = true;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let result = this.fetch(src).await;
            let now = this.clock.now();
            {
                let mut slots = this.lock();
                let slot = slots.entry(src).or_default();
                let retry = matches!(result, Err(MISSING_CREDENTIAL | VAULT_LOCKED));
                let every = match src {
                    Src::TvUst | Src::TvDi1 | Src::TvZq => SCAN_EVERY,
                    _ => OFFICIAL_EVERY,
                };
                slot.next = Some(now + if retry { CREDENTIAL_RETRY } else { every });
                if let Err(code) = &result {
                    tracing::warn!(code, source = ?src, "rates: source failed");
                }
                slot.data = Some(result.map(Arc::new));
                slot.refreshing = false;
            }
            this.progress.send_modify(|n| *n = n.wrapping_add(1));
        });
    }

    async fn fetch(&self, src: Src) -> Result<Payload, &'static str> {
        let now = self.clock.now();
        let today = utc_date(now);
        match src {
            Src::FredCurve | Src::FredPolicy => {
                let gateway = self.fred_gateway.as_ref().ok_or(NO_SOURCE)?;
                let client = self.fred_client(gateway).await?;
                let start = today.checked_sub(400.days()).unwrap_or(today);
                let ids: Vec<&'static str> = if src == Src::FredCurve {
                    UST_FRED.iter().map(|t| t.1).collect()
                } else {
                    vec!["EFFR", "DFEDTARU", "DFEDTARL"]
                };
                let mut out = HashMap::new();
                for id in ids {
                    let result = fetch_fred(&client, id, start, today, now)
                        .await
                        .map(|points| {
                            points
                                .into_iter()
                                .map(|p| Point {
                                    date: p.date,
                                    value: p.value,
                                    known_at: p.known_at,
                                    realtime_end: p.realtime_end,
                                })
                                .collect()
                        });
                    out.insert(id.to_owned(), result);
                }
                Ok(Payload::Series(out))
            }
            Src::Bcb => {
                let gateway = self.bcb_gateway.as_ref().ok_or(NO_SOURCE)?;
                let bcb = Bcb::new(Arc::clone(gateway), BcbConfig::default())
                    .map_err(|_| STORAGE)?
                    .with_clock(Arc::new(ProviderClock(Arc::clone(&self.clock))));
                let mut out = HashMap::new();
                let start = today.checked_sub(400.days()).unwrap_or(today);
                out.insert(
                    "bcb.sgs.432".to_owned(),
                    fetch_bcb(&bcb, "bcb.sgs.432", start, today, now).await,
                );
                let focus_start = today.checked_sub(45.days()).unwrap_or(today);
                for (meeting, _) in copom_meetings(now).into_iter().take(8) {
                    let id = format!("bcb.focus.selic.{}r{}", meeting.0, meeting.1);
                    let result = fetch_bcb(&bcb, &id, focus_start, today, now).await;
                    out.insert(id, result);
                }
                Ok(Payload::Series(out))
            }
            Src::TvUst | Src::TvDi1 | Src::TvZq => {
                let scanner = self.scanner.as_ref().ok_or(NO_SOURCE)?;
                let (market, tickers): (&'static str, Vec<String>) = match src {
                    Src::TvUst => ("bonds", UST_TV.iter().map(|t| t.1.to_owned()).collect()),
                    Src::TvDi1 => ("futures", di1_tickers(today)),
                    _ => ("futures", zq_tickers(today)),
                };
                let limit = tickers.len();
                let req = ScanRequest {
                    market,
                    markets: Some(Vec::new()),
                    columns: SCAN_COLUMNS.to_vec(),
                    filters: Vec::new(),
                    sort: None,
                    limit,
                    usd: false,
                    symbols: Some(ScanSymbols::Tickers(tickers)),
                };
                let result = scanner
                    .scan(&req)
                    .await
                    .map_err(|e| provider_error_code(&e))?;
                let col = |name: &str| result.col(name);
                let (c_close, c_exp, c_w, c_m, c_y) = (
                    col("close"),
                    col("expiration"),
                    col("Perf.W"),
                    col("Perf.1M"),
                    col("Perf.Y"),
                );
                let num = |row: &sentinel_providers::personal::tradingview::ScanRow,
                           i: Option<usize>| {
                    i.and_then(|i| row.cells.get(i)).and_then(|c| c.number())
                };
                let rows = result
                    .rows
                    .iter()
                    .map(|r| Quote {
                        symbol: r.symbol.clone(),
                        close: num(r, c_close),
                        expiry: num(r, c_exp).and_then(expiry_of),
                        perf: [num(r, c_w), num(r, c_m), num(r, c_y)],
                    })
                    .collect::<Vec<_>>();
                if rows.iter().all(|r| r.close.is_none()) {
                    return Err(NO_DATA);
                }
                Ok(Payload::Quotes {
                    rows,
                    captured_at: result.captured_at,
                })
            }
        }
    }

    async fn fred_client(&self, gateway: &Arc<HttpGateway>) -> Result<FredAlfred, &'static str> {
        let pid = ProviderId::new(FRED_ALFRED).map_err(|_| STORAGE)?;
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
        FredAlfred::new(Arc::clone(gateway), SecretString::new(trimmed))
            .map_err(|e| provider_error_code(&e))
    }
}

async fn fetch_bcb(
    bcb: &Bcb,
    id: &str,
    start: Date,
    end: Date,
    now: Timestamp,
) -> Result<Vec<Point>, &'static str> {
    let series = SeriesId::new(id).map_err(|_| STORAGE)?;
    let request = ProviderRequest {
        topic: DataHubTopic::MacroPit(series),
        as_of_date: now,
        start: Some(start),
        end: Some(end),
    };
    let query = bcb.transform_query(&request).map_err(|_| STORAGE)?;
    let raw = bcb
        .extract_raw(&query)
        .await
        .map_err(|e| extract_error_code(&e))?;
    let parsed = bcb
        .parse_payload(&raw)
        .map_err(|e| provider_error_code(&e))?;
    Ok(parsed
        .into_iter()
        .filter(|o| o.observation_date <= end)
        .map(|o| Point {
            date: o.observation_date,
            value: o.value,
            known_at: o.known_at,
            realtime_end: o.realtime_end,
        })
        .collect())
}

/// Copom meetings decided after `after`, oldest first, as `((year, number), date)`. The
/// number is the meeting's rank in its year: the curated calendar lists every meeting of
/// a year it covers in full, and the last meeting of a partly listed year is the 8th.
fn copom_meetings(after: Timestamp) -> Vec<((i16, u8), Date)> {
    let mut all: Vec<(Timestamp, Date)> = CB_CALENDAR
        .iter()
        .filter(|e| e.bank == "BCB" && e.kind == "decision")
        .filter_map(|e| {
            let (y, m, d) = e.date;
            Some((event_instant(e)?, Date::new(y, m, d).ok()?))
        })
        .collect();
    all.sort_by_key(|(t, _)| *t);
    let mut out = Vec::new();
    for (i, (t, date)) in all.iter().enumerate() {
        let year = date.year();
        let later_same_year = all[i + 1..]
            .iter()
            .filter(|(_, d)| d.year() == year)
            .count();
        let Ok(number) = u8::try_from(8usize.saturating_sub(later_same_year)) else {
            continue;
        };
        if *t > after && number >= 1 {
            out.push(((year, number), *date));
        }
    }
    out
}

/// FOMC decision dates after `after`, oldest first.
fn fomc_meetings(after: Timestamp) -> Vec<Date> {
    let mut out: Vec<(Timestamp, Date)> = CB_CALENDAR
        .iter()
        .filter(|e| e.bank == "FED" && e.kind == "decision")
        .filter_map(|e| {
            let (y, m, d) = e.date;
            Some((event_instant(e)?, Date::new(y, m, d).ok()?))
        })
        .filter(|(t, _)| *t > after)
        .collect();
    out.sort_by_key(|(t, _)| *t);
    out.into_iter().map(|(_, d)| d).collect()
}

/// Read access to the slots at a cutoff.
struct View<'a> {
    slots: &'a HashMap<Src, Slot>,
    as_of: Timestamp,
    today: Date,
    personal: bool,
}

/// A source's visible state.
enum Got<'a> {
    Series(&'a HashMap<String, Result<Vec<Point>, &'static str>>),
    Quotes(&'a [Quote], Timestamp),
    Missing(IndexRowState, &'static str),
}

impl View<'_> {
    fn get(&self, src: Src) -> Got<'_> {
        match self.slots.get(&src).and_then(|s| s.data.as_ref()) {
            None => Got::Missing(IndexRowState::Pending, "PENDING"),
            Some(Err(code)) => Got::Missing(IndexRowState::Unavailable, code),
            Some(Ok(p)) => match p.as_ref() {
                Payload::Series(map) => Got::Series(map),
                Payload::Quotes { captured_at, .. } if *captured_at > self.as_of => {
                    Got::Missing(IndexRowState::Unavailable, NOT_KNOWN_AS_OF)
                }
                Payload::Quotes { rows, captured_at } => Got::Quotes(rows, *captured_at),
            },
        }
    }

    /// The visible points of a series, one per date (latest visible vintage).
    fn points(&self, src: Src, id: &str) -> Result<Vec<Point>, &'static str> {
        let Got::Series(map) = self.get(src) else {
            return Err(match self.get(src) {
                Got::Missing(_, code) => code,
                _ => NO_DATA,
            });
        };
        let points = map.get(id).ok_or("PENDING")?.as_ref().map_err(|c| *c)?;
        let mut visible: Vec<Point> = points
            .iter()
            .copied()
            .filter(|p| p.visible(self.as_of))
            .collect();
        if visible.is_empty() {
            return Err(if points.is_empty() {
                NO_DATA
            } else {
                NOT_KNOWN_AS_OF
            });
        }
        visible.sort_by_key(|p| (p.date, p.known_at));
        visible.dedup_by(|later, earlier| {
            if later.date == earlier.date {
                *earlier = *later;
                true
            } else {
                false
            }
        });
        Ok(visible)
    }

    fn latest(&self, src: Src, id: &str) -> Option<Point> {
        self.points(src, id).ok().and_then(|p| p.last().copied())
    }

    fn missing_reason(&self, src: Src) -> (IndexRowState, &'static str) {
        match self.get(src) {
            Got::Missing(state, code) => (state, code),
            _ => (IndexRowState::Unavailable, NO_DATA),
        }
    }

    fn empty(&self, policy: Option<(f64, &str, &str)>) -> RatesResp {
        RatesResp {
            key: String::new(),
            refreshing: false,
            policy_rate: policy.map(|p| p.0),
            policy_label: policy.map(|p| p.1.to_owned()),
            policy_source: policy.map(|p| p.2.to_owned()),
            curves: Vec::new(),
        }
    }

    // ----------------------------------------------------------------------- GC.US

    fn gc_us(&self) -> RatesResp {
        let mut resp = self.empty(None);
        if let Ok(ten) = self.points(Src::FredCurve, "DGS10") {
            let Some(last) = ten.last().map(|p| p.date) else {
                return resp;
            };
            for (id, label) in COMPARES {
                let target = match id {
                    "1W" => last.checked_sub(7.days()),
                    "1M" => last.checked_sub(1.month()),
                    "1Y" => last.checked_sub(1.year()),
                    _ => Ok(last),
                };
                let Ok(target) = target else { continue };
                let mut known: Option<Timestamp> = None;
                let points = UST_FRED
                    .iter()
                    .map(|(tenor, series, years)| {
                        let p = self
                            .points(Src::FredCurve, series)
                            .ok()
                            .and_then(|pts| pts.into_iter().rev().find(|p| p.date <= target));
                        if let Some(p) = p {
                            known = Some(known.map_or(p.known_at, |k| k.max(p.known_at)));
                        }
                        RatePointDto {
                            label: (*tenor).to_owned(),
                            years: *years,
                            value: p.map(|p| p.value),
                            date: p.map(|p| p.date.to_string()),
                            change_bp: None,
                        }
                    })
                    .collect();
                resp.curves.push(RateCurveDto {
                    id: id.to_owned(),
                    label: label.to_owned(),
                    date: Some(target.to_string()),
                    source: source_dto(IndexRowState::Eod, None, Some("fred_alfred"), false, known),
                    points,
                });
            }
            return resp;
        }
        let (fred_state, fred_reason) = match self.points(Src::FredCurve, "DGS10") {
            Err("PENDING") => (IndexRowState::Pending, "PENDING"),
            Err(code) => (IndexRowState::Unavailable, code),
            Ok(_) => (IndexRowState::Unavailable, NO_DATA),
        };
        if !self.personal {
            resp.curves
                .push(missing_curve("latest", "Latest", fred_state, fred_reason));
            return resp;
        }
        match self.get(Src::TvUst) {
            Got::Quotes(rows, captured) => {
                let curve = |slot: Option<usize>| {
                    UST_TV
                        .iter()
                        .map(|(tenor, symbol, years)| {
                            let q = rows.iter().find(|q| q.symbol == *symbol);
                            let value = q.and_then(|q| {
                                let close = q.close.filter(|v| (-5.0..30.0).contains(v))?;
                                match slot {
                                    None => Some(close),
                                    Some(i) => past_value(close, q.perf[i]),
                                }
                            });
                            RatePointDto {
                                label: (*tenor).to_owned(),
                                years: *years,
                                value,
                                date: None,
                                change_bp: None,
                            }
                        })
                        .collect()
                };
                self.scan_compares(&mut resp, captured, curve);
            }
            Got::Missing(state, code) => {
                let (state, code) = if code == "PENDING" && fred_state != IndexRowState::Pending {
                    (IndexRowState::Pending, fred_reason)
                } else {
                    (state, code)
                };
                resp.curves
                    .push(missing_curve("latest", "Latest", state, code));
            }
            Got::Series(_) => {}
        }
        resp
    }

    /// Pushes the latest and the three compare curves of a scanner capture.
    fn scan_compares(
        &self,
        resp: &mut RatesResp,
        captured: Timestamp,
        curve: impl Fn(Option<usize>) -> Vec<RatePointDto>,
    ) {
        let day = utc_date(captured);
        for (k, (id, label)) in COMPARES.iter().enumerate() {
            let date = match k {
                1 => day.checked_sub(7.days()),
                2 => day.checked_sub(1.month()),
                3 => day.checked_sub(1.year()),
                _ => Ok(day),
            };
            resp.curves.push(RateCurveDto {
                id: (*id).to_owned(),
                label: (*label).to_owned(),
                date: date.ok().map(|d| d.to_string()),
                source: source_dto(
                    IndexRowState::Live,
                    None,
                    Some("tradingview"),
                    true,
                    Some(captured),
                ),
                points: curve(k.checked_sub(1)),
            });
        }
    }

    // ----------------------------------------------------------------------- GC.BR

    /// DI1 rows with a rate and a maturity after `today`, in maturity order.
    fn di1(&self) -> Result<(Vec<Quote>, Timestamp), (IndexRowState, &'static str)> {
        match self.get(Src::TvDi1) {
            Got::Quotes(rows, captured) => {
                let mut v: Vec<Quote> = rows
                    .iter()
                    .filter(|q| q.close.is_some() && q.expiry.is_some_and(|e| e > self.today))
                    .cloned()
                    .collect();
                v.sort_by_key(|q| q.expiry);
                v.truncate(MAX_RATE_POINTS);
                if v.is_empty() {
                    Err((IndexRowState::Unavailable, NO_DATA))
                } else {
                    Ok((v, captured))
                }
            }
            Got::Missing(state, code) => Err((state, code)),
            Got::Series(_) => Err((IndexRowState::Unavailable, NO_DATA)),
        }
    }

    fn gc_br(&self) -> RatesResp {
        let mut resp = self.empty(None);
        if !self.personal {
            resp.curves.push(missing_curve(
                "latest",
                "Latest",
                IndexRowState::Unavailable,
                NO_SOURCE,
            ));
            return resp;
        }
        match self.di1() {
            Ok((rows, captured)) => {
                let today = self.today;
                let curve = |slot: Option<usize>| {
                    rows.iter()
                        .map(|q| {
                            let expiry = q.expiry.unwrap_or(today);
                            let close = q.close.unwrap_or(f64::NAN);
                            let value = match slot {
                                None => Some(close),
                                Some(i) => past_value(close, q.perf[i]),
                            }
                            .filter(|v| v.is_finite());
                            RatePointDto {
                                label: q.symbol.rsplit(':').next().unwrap_or(&q.symbol).to_owned(),
                                years: years_between(today, expiry),
                                value,
                                date: Some(expiry.to_string()),
                                change_bp: None,
                            }
                        })
                        .collect()
                };
                self.scan_compares(&mut resp, captured, curve);
            }
            Err((state, code)) => resp
                .curves
                .push(missing_curve("latest", "Latest", state, code)),
        }
        resp
    }

    // --------------------------------------------------------------------- WIRP.BR

    fn wirp_br(&self) -> RatesResp {
        let target = self.latest(Src::Bcb, "bcb.sgs.432");
        let mut resp = self.empty(
            target
                .as_ref()
                .map(|p| (p.value, "Selic target", "bcb.sgs.432")),
        );
        let meetings = copom_meetings(self.as_of);
        let base = target.map(|p| p.value);
        // Market: the DI1 forward over the first contract period starting after each
        // meeting, as a Selic-equivalent (the CDI trades ~10 bp under the target).
        let market = match (self.personal, self.di1()) {
            (false, _) => missing_curve(
                "market",
                "Market-implied (DI1)",
                IndexRowState::Unavailable,
                NO_SOURCE,
            ),
            (true, Err((state, code))) => {
                missing_curve("market", "Market-implied (DI1)", state, code)
            }
            (true, Ok((rows, captured))) => {
                let fwd = di1_forwards(&rows, self.today);
                let points = meetings
                    .iter()
                    .map(|((year, n), date)| {
                        let value = fwd
                            .iter()
                            .find(|(start, _, _)| *start > *date)
                            .map(|(_, _, f)| f + CDI_SELIC_SPREAD);
                        RatePointDto {
                            label: format!("R{n}/{year}"),
                            years: years_between(self.today, *date),
                            value,
                            date: Some(date.to_string()),
                            change_bp: value.zip(base).map(|(v, b)| (v - b) * 100.0),
                        }
                    })
                    .collect();
                RateCurveDto {
                    id: "market".to_owned(),
                    label: "Market-implied (DI1)".to_owned(),
                    date: Some(utc_date(captured).to_string()),
                    source: source_dto(
                        IndexRowState::Live,
                        None,
                        Some("tradingview"),
                        true,
                        Some(captured),
                    ),
                    points,
                }
            }
        };
        resp.curves.push(market);
        // Survey: the latest Focus median per meeting.
        let mut known: Option<Timestamp> = None;
        let points: Vec<RatePointDto> = meetings
            .iter()
            .take(8)
            .map(|((year, n), date)| {
                let p = self.latest(Src::Bcb, &format!("bcb.focus.selic.{year}r{n}"));
                if let Some(p) = p {
                    known = Some(known.map_or(p.known_at, |k| k.max(p.known_at)));
                }
                let value = p.map(|p| p.value);
                RatePointDto {
                    label: format!("R{n}/{year}"),
                    years: years_between(self.today, *date),
                    value,
                    date: Some(date.to_string()),
                    change_bp: value.zip(base).map(|(v, b)| (v - b) * 100.0),
                }
            })
            .collect();
        let survey = if points.iter().any(|p| p.value.is_some()) {
            RateCurveDto {
                id: "survey".to_owned(),
                label: "BCB Focus survey (median)".to_owned(),
                date: known.map(|k| utc_date(k).to_string()),
                source: source_dto(IndexRowState::Eod, None, Some("bcb"), false, known),
                points,
            }
        } else {
            let (state, code) = self.missing_reason(Src::Bcb);
            // Fetched but nothing visible: say why (e.g. `NOT_KNOWN_AS_OF` while the first
            // capture is newer than the request's cutoff, so the widget re-asks soon).
            let code = if matches!(self.get(Src::Bcb), Got::Series(_)) {
                meetings
                    .first()
                    .and_then(|((year, n), _)| {
                        self.points(Src::Bcb, &format!("bcb.focus.selic.{year}r{n}"))
                            .err()
                    })
                    .unwrap_or(NO_DATA)
            } else {
                code
            };
            missing_curve("survey", "BCB Focus survey (median)", state, code)
        };
        resp.curves.push(survey);
        resp
    }

    // --------------------------------------------------------------------- WIRP.US

    fn wirp_us(&self) -> RatesResp {
        let upper = self.latest(Src::FredPolicy, "DFEDTARU");
        let lower = self.latest(Src::FredPolicy, "DFEDTARL");
        let effr = self.latest(Src::FredPolicy, "EFFR").map(|p| p.value);
        let mut resp = self.empty(
            upper
                .as_ref()
                .map(|p| (p.value, "Fed funds target (upper)", "fred.DFEDTARU")),
        );
        if let (Some(u), Some(l)) = (upper, lower) {
            resp.policy_label = Some(format!("Fed funds target {:.2}–{:.2}", l.value, u.value));
        } else if upper.is_none() {
            resp.policy_label = Some("Fed funds target".to_owned());
        }
        let curve = match (self.personal, self.get(Src::TvZq)) {
            (false, _) => missing_curve(
                "market",
                "Market-implied (fed funds futures)",
                IndexRowState::Unavailable,
                NO_SOURCE,
            ),
            (true, Got::Missing(state, code)) => {
                missing_curve("market", "Market-implied (fed funds futures)", state, code)
            }
            (true, Got::Series(_)) => missing_curve(
                "market",
                "Market-implied (fed funds futures)",
                IndexRowState::Unavailable,
                NO_DATA,
            ),
            (true, Got::Quotes(rows, captured)) => {
                let months: Vec<((i16, i8), f64)> = rows
                    .iter()
                    .filter_map(|q| {
                        let ym = contract_month(&q.symbol)?;
                        let px = q.close.filter(|p| *p > 50.0 && *p <= 100.0)?;
                        Some((ym, 100.0 - px))
                    })
                    .collect();
                let path = fed_path(&months, &fomc_meetings(self.as_of), effr);
                // Moves are measured from the effective rate only: without it (no FRED key)
                // the column is empty rather than measured from an implied level.
                let base = effr;
                let points = path
                    .into_iter()
                    .map(|(date, value)| RatePointDto {
                        label: date.strftime("%b %d").to_string(),
                        years: years_between(self.today, date),
                        value,
                        date: Some(date.to_string()),
                        change_bp: value.zip(base).map(|(v, b)| (v - b) * 100.0),
                    })
                    .collect();
                RateCurveDto {
                    id: "market".to_owned(),
                    label: "Market-implied (fed funds futures)".to_owned(),
                    date: Some(utc_date(captured).to_string()),
                    source: source_dto(
                        IndexRowState::Live,
                        None,
                        Some("tradingview"),
                        true,
                        Some(captured),
                    ),
                    points,
                }
            }
        };
        resp.curves.push(curve);
        resp
    }
}

/// DI1 forward rates between consecutive maturities: `(period start, period end, rate %)`.
/// Business days are approximated as calendar days × 252 / 365.25 (compounded 252).
fn di1_forwards(rows: &[Quote], today: Date) -> Vec<(Date, Date, f64)> {
    let t = |d: Date| years_between(today, d);
    let mut out = Vec::new();
    let mut prev: Option<(Date, f64)> = None;
    for q in rows {
        let (Some(expiry), Some(rate)) = (q.expiry, q.close) else {
            continue;
        };
        let growth = (1.0 + rate / 100.0).powf(t(expiry));
        match prev {
            None => out.push((today, expiry, rate)),
            Some((start, prev_growth)) => {
                let span = t(expiry) - t(start);
                if span > 0.0 && prev_growth > 0.0 {
                    let f = ((growth / prev_growth).powf(1.0 / span) - 1.0) * 100.0;
                    if f.is_finite() {
                        out.push((start, expiry, f));
                    }
                }
            }
        }
        prev = Some((expiry, growth));
    }
    out
}

/// The implied effective fed funds rate after each meeting (CME-style month chaining):
/// a month's futures price gives its average rate; a meeting month splits that average
/// into the rate before and after the decision (the next month's average when fewer than
/// seven days follow the meeting).
fn fed_path(
    months: &[((i16, i8), f64)],
    meetings: &[Date],
    start: Option<f64>,
) -> Vec<(Date, Option<f64>)> {
    let avg = |y: i16, m: i8| months.iter().find(|(ym, _)| *ym == (y, m)).map(|p| p.1);
    let mut pre = start;
    let mut out = Vec::new();
    let mut sorted: Vec<_> = months.iter().map(|p| p.0).collect();
    sorted.sort_unstable();
    for (y, m) in sorted {
        let Some(month_avg) = avg(y, m) else { continue };
        let meeting = meetings
            .iter()
            .find(|d| d.year() == y && d.month() == m)
            .copied();
        let Some(date) = meeting else {
            pre = Some(month_avg);
            continue;
        };
        let n = f64::from(date.days_in_month());
        let d = f64::from(date.day());
        let next = Date::new(y, m, 1)
            .ok()
            .and_then(|f| f.checked_add(1.month()).ok())
            .and_then(|f| avg(f.year(), f.month()));
        let post = if n - d < 7.0 {
            next
        } else {
            pre.map(|p| (month_avg * n - p * d) / (n - d))
        }
        .filter(|v| v.is_finite());
        out.push((date, post));
        pre = post.or(Some(month_avg));
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn tickers_contract_months_and_copom_numbers() {
        let today = Date::new(2026, 12, 9).unwrap();
        let di = di1_tickers(today);
        assert_eq!(di[0], "BMFBOVESPA:DI1F2027");
        assert_eq!(di[23], "BMFBOVESPA:DI1Z2028");
        assert!(di.contains(&"BMFBOVESPA:DI1F2036".to_owned()));
        let zq = zq_tickers(today);
        assert_eq!(zq[0], "CBOT:ZQZ2026");
        assert_eq!(zq.len(), 13);
        assert_eq!(contract_month("CBOT:ZQH2027"), Some((2027, 3)));
        assert_eq!(expiry_of(20_270_104.0), Date::new(2027, 1, 4).ok());
        let after: Timestamp = "2026-12-01T00:00:00Z".parse().unwrap();
        let copom = copom_meetings(after);
        assert_eq!(copom[0].0, (2026, 8));
        assert_eq!(copom[1].0, (2027, 1));
        assert_eq!(copom[8].0, (2027, 8));
    }

    #[test]
    fn fed_path_splits_meeting_months() {
        let jan = Date::new(2027, 1, 27).unwrap();
        let mar = Date::new(2027, 3, 17).unwrap();
        // Flat 4.00 until the January meeting, 3.75 after: January averages
        // (4.00 × 27 + 3.75 × 4) / 31; the meeting is late, so the post rate comes from
        // February's average.
        let jan_avg = (4.0 * 27.0 + 3.75 * 4.0) / 31.0;
        let mar_avg = (3.75 * 17.0 + 3.5 * 14.0) / 31.0;
        let months = [
            ((2026, 12), 4.0),
            ((2027, 1), jan_avg),
            ((2027, 2), 3.75),
            ((2027, 3), mar_avg),
        ];
        let path = fed_path(&months, &[jan, mar], None);
        assert_eq!(path.len(), 2);
        assert!((path[0].1.unwrap() - 3.75).abs() < 1e-9);
        assert!((path[1].1.unwrap() - 3.5).abs() < 1e-9);
    }

    #[test]
    fn di1_forwards_recover_a_step() {
        let today = Date::new(2026, 12, 9).unwrap();
        let e1 = Date::new(2027, 6, 1).unwrap();
        let e2 = Date::new(2027, 12, 1).unwrap();
        let t1 = years_between(today, e1);
        let t2 = years_between(today, e2);
        // 14 % to e1, then 12 % from e1 to e2.
        let r2 = ((1.14f64.powf(t1) * 1.12f64.powf(t2 - t1)).powf(1.0 / t2) - 1.0) * 100.0;
        let q = |e: Date, r: f64| Quote {
            symbol: "X".into(),
            close: Some(r),
            expiry: Some(e),
            perf: [None; 3],
        };
        let f = di1_forwards(&[q(e1, 14.0), q(e2, r2)], today);
        assert!((f[0].2 - 14.0).abs() < 1e-9);
        assert!((f[1].2 - 12.0).abs() < 1e-6, "{}", f[1].2);
    }
}
