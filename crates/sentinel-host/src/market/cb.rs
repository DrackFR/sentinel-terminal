//! The `CENB` central bank monitor behind the Desktop-only `cb.snapshot` op
//! (SPEC-0021 Amendment A4).
//!
//! Official series, fetched by the host and kept in memory (display references, never
//! persisted; the macro sync keeps owning the stored vintages), refreshed hourly per
//! bank on demand:
//! * **BCB** (keyless): SGS 432 Selic target, 1178 Selic effective, 13522 IPCA 12-month,
//!   1 PTAX, 13621 reserves, 7326 real GDP growth; Focus annual medians (IPCA,
//!   PIB_Total, Selic) for the next three years.
//! * **Fed** (FRED, BYOK key from the vault): DFEDTARU/L, EFFR, IORB, WALCL, RRPONTSYD,
//!   CPIAUCSL, PCEPI, PCEPILFE, UNRATE, GDPC1 and the SEP medians FEDTARMD, GDPC1MD,
//!   UNRATEMD, PCECTPIMD.
//! * **ECB** (keyless, through the DBnomics mirror of the ECB Data Portal and
//!   Eurostat): DFR, MRO and MLF rates, €STR, Eurosystem total assets, euro-area HICP.
//!
//! `cb.decisions` are the changes of the policy-rate series (holds are not changes and
//! are not listed); `cb.calendar` is the curated file of [`super::cb_calendar`].
//! Rule D3: every value is filtered by its own `known_at` / `realtime_end` against the
//! request's `as_of`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use sentinel_core::provider::DataProvider;
use sentinel_core::shp1::{
    CbDecisionDto, CbForecastDto, CbMetricDto, CbSnapshotReq, CbSnapshotResp, INVALID_ARGUMENT,
    MISSING_CREDENTIAL, STORAGE, UPSTREAM, VAULT_LOCKED,
};
use sentinel_core::{DataHubTopic, ProviderId, ProviderRequest, SeriesId};
use sentinel_providers::macro_intl::{
    DbnomicsProvider, GlobalSeriesResolver, MacroIntlSource, ObsWindow,
};
use sentinel_providers::official::bcb::{Bcb, BcbConfig};
use sentinel_providers::official::fred_alfred::FredAlfred;
use sentinel_providers::{HttpGateway, SecretString};
use tokio::sync::watch;

use super::cb_calendar::calendar_of;
use super::{fetch_fred, NOT_KNOWN_AS_OF};
use crate::clock::{rfc3339, HostClock, ProviderClock};
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::ingest::macro_sync::FRED_ALFRED;
use crate::ingest::source::{extract_error_code, provider_error_code};
use crate::vault::VaultHost;

/// Refresh cadence of a bank.
const REFRESH_EVERY: SignedDuration = SignedDuration::from_hours(1);
/// Retry of a bank whose key was missing or whose vault was locked.
const CREDENTIAL_RETRY: SignedDuration = SignedDuration::from_secs(15);
/// How long a cold request waits for the first refresh.
const COLD_WAIT: Duration = Duration::from_secs(8);
/// History window of the series (decisions and the Y−4 actuals).
const HISTORY_YEARS: i16 = 6;
/// Most decisions listed.
const MAX_DECISIONS: usize = 24;
/// The source answered, with no observation in the window.
const NO_DATA: &str = "NO_DATA";

/// One visible-or-not observation.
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

/// A fetched series, or why it is missing.
type Fetched = Result<Vec<Point>, &'static str>;

#[derive(Debug, Default)]
struct BankCache {
    series: HashMap<String, Fetched>,
    next: Option<Timestamp>,
    refreshing: bool,
}

/// The `cb.snapshot` service.
pub struct CbService {
    clock: Arc<dyn HostClock>,
    bcb_gateway: Option<Arc<HttpGateway>>,
    fred_gateway: Option<Arc<HttpGateway>>,
    dbnomics_gateway: Option<HttpGateway>,
    vault: Arc<VaultHost>,
    banks: Mutex<HashMap<&'static str, BankCache>>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for CbService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CbService").finish_non_exhaustive()
    }
}

/// Series of a bank: `(canonical id, vendor code)`.
const BCB_SGS: [u32; 6] = [432, 1178, 13522, 1, 13621, 7326];
const BCB_FOCUS: [&str; 3] = ["IPCA", "PIB_Total", "Selic"];
const FED_SERIES: [&str; 15] = [
    "DFEDTARU",
    "DFEDTARL",
    "EFFR",
    "IORB",
    "WALCL",
    "RRPONTSYD",
    "CPIAUCSL",
    "PCEPI",
    "PCEPILFE",
    "UNRATE",
    "GDPC1",
    "FEDTARMD",
    "GDPC1MD",
    "UNRATEMD",
    "PCECTPIMD",
];
const ECB_SERIES: [(&str, &str); 6] = [
    ("ecb.FM.DFR", "DBN:ECB/FM/D.U2.EUR.4F.KR.DFR.LEV"),
    ("ecb.FM.MRR_FR", "DBN:ECB/FM/D.U2.EUR.4F.KR.MRR_FR.LEV"),
    ("ecb.FM.MLFR", "DBN:ECB/FM/D.U2.EUR.4F.KR.MLFR.LEV"),
    ("ecb.EST.ESTR", "DBN:ECB/EST/B.EU000A2X2A25.WT"),
    ("ecb.ILM.TOTAL", "DBN:ECB/ILM/W.U2.C.T000000.Z5.Z01"),
    (
        "eurostat.prc_hicp_manr.EA",
        "DBN:Eurostat/prc_hicp_manr/M.RCH_A.CP00.EA",
    ),
];

fn bank_key(bank: &str) -> Option<&'static str> {
    sentinel_core::shp1::CB_BANKS
        .into_iter()
        .find(|b| *b == bank)
}

fn today_utc(now: Timestamp) -> Date {
    jiff::tz::TimeZone::UTC.to_datetime(now).date()
}

impl CbService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        bcb_gateway: Option<Arc<HttpGateway>>,
        fred_gateway: Option<Arc<HttpGateway>>,
        dbnomics_gateway: Option<HttpGateway>,
        vault: Arc<VaultHost>,
    ) -> Self {
        Self {
            clock,
            bcb_gateway,
            fred_gateway,
            dbnomics_gateway,
            vault,
            banks: Mutex::new(HashMap::new()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<&'static str, BankCache>> {
        self.banks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `cb.snapshot`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn snapshot(
        self: &Arc<Self>,
        req: CbSnapshotReq,
    ) -> Result<CbSnapshotResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported bank or bad as_of"))?;
        let bank = bank_key(&req.bank).ok_or((INVALID_ARGUMENT, "unsupported bank"))?;
        let mut progress = self.progress.subscribe();
        if self.maybe_refresh(bank) && self.is_cold(bank) {
            let wait = async {
                while progress.changed().await.is_ok() {
                    if !self.is_cold(bank) {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(COLD_WAIT, wait).await;
        }
        let banks = self.lock();
        let empty = BankCache::default();
        let cache = banks.get(bank).unwrap_or(&empty);
        let view = View {
            series: &cache.series,
            as_of,
        };
        let year = today_utc(as_of.min(self.clock.now())).year();
        let (instrument, metrics, decisions, forecasts) = match bank {
            "BCB" => bcb_view(&view, year),
            "FED" => fed_view(&view, year),
            _ => ecb_view(&view, year),
        };
        Ok(CbSnapshotResp {
            bank: bank.to_owned(),
            refreshing: cache.refreshing,
            instrument: instrument.to_owned(),
            metrics,
            decisions,
            calendar: calendar_of(bank, as_of),
            forecasts,
        })
    }

    fn is_cold(&self, bank: &str) -> bool {
        self.lock()
            .get(bank)
            .is_some_and(|c| c.refreshing && c.series.is_empty())
    }

    fn maybe_refresh(self: &Arc<Self>, bank: &'static str) -> bool {
        let now = self.clock.now();
        {
            let mut banks = self.lock();
            let cache = banks.entry(bank).or_default();
            if cache.refreshing || cache.next.is_some_and(|n| now < n) {
                return false;
            }
            cache.refreshing = true;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let (series, retry) = this.fetch_bank(bank).await;
            let now = this.clock.now();
            {
                let mut banks = this.lock();
                let cache = banks.entry(bank).or_default();
                cache.series = series;
                cache.next = Some(
                    now + if retry {
                        CREDENTIAL_RETRY
                    } else {
                        REFRESH_EVERY
                    },
                );
                cache.refreshing = false;
            }
            this.progress.send_modify(|n| *n = n.wrapping_add(1));
        });
        true
    }

    /// Every series of a bank; `true` when a credential problem asks for a quick retry.
    async fn fetch_bank(&self, bank: &str) -> (HashMap<String, Fetched>, bool) {
        let now = self.clock.now();
        let today = today_utc(now);
        let start = Date::new(today.year() - HISTORY_YEARS, 1, 1).unwrap_or(today);
        let mut out = HashMap::new();
        match bank {
            "BCB" => {
                let Some(gateway) = &self.bcb_gateway else {
                    return (out, false);
                };
                let bcb = match Bcb::new(Arc::clone(gateway), BcbConfig::default()) {
                    Ok(b) => b.with_clock(Arc::new(ProviderClock(Arc::clone(&self.clock)))),
                    Err(_) => return (out, false),
                };
                for code in BCB_SGS {
                    let id = format!("bcb.sgs.{code}");
                    let result = fetch_bcb(&bcb, &id, start, today, now).await;
                    out.insert(id, result);
                }
                // Focus annual medians: the survey window of the last 60 days.
                let focus_start = today.checked_sub(60.days()).unwrap_or(today);
                for token in BCB_FOCUS {
                    for offset in 0..3 {
                        let id = format!("bcb.focus.anuais.{token}.{}", today.year() + offset);
                        let result = fetch_bcb(&bcb, &id, focus_start, today, now).await;
                        out.insert(id, result);
                    }
                }
                (out, false)
            }
            "FED" => {
                let Some(gateway) = &self.fred_gateway else {
                    return (out, false);
                };
                let client = match self.fred_client(gateway).await {
                    Ok(c) => c,
                    Err(code) => {
                        for id in FED_SERIES {
                            out.insert(format!("fred.{id}"), Err(code));
                        }
                        return (out, code == MISSING_CREDENTIAL || code == VAULT_LOCKED);
                    }
                };
                for id in FED_SERIES {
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
                    out.insert(format!("fred.{id}"), result);
                }
                (out, false)
            }
            _ => {
                let Some(gateway) = &self.dbnomics_gateway else {
                    return (out, false);
                };
                let clock = Arc::new(ProviderClock(Arc::clone(&self.clock)));
                let Ok(provider) = DbnomicsProvider::new(gateway.clone(), clock) else {
                    return (out, false);
                };
                let resolver = GlobalSeriesResolver::with_builtin();
                let window = ObsWindow {
                    start: Some(start),
                    end: None,
                };
                for (id, address) in ECB_SERIES {
                    let result = match resolver.parse(address) {
                        Ok(addr) => match provider.fetch_capture(&addr, window, &[]).await {
                            Ok(capture) => Ok(capture
                                .observations
                                .into_iter()
                                .map(|o| Point {
                                    date: o.obs.observation_date,
                                    value: o.obs.value,
                                    known_at: o.obs.known_at,
                                    realtime_end: o.obs.realtime_end,
                                })
                                .collect()),
                            Err(_) => {
                                tracing::warn!(series = id, "cenb: dbnomics series failed");
                                Err(UPSTREAM)
                            }
                        },
                        Err(_) => Err(STORAGE),
                    };
                    out.insert(id.to_owned(), result);
                }
                (out, false)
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

async fn fetch_bcb(bcb: &Bcb, id: &str, start: Date, end: Date, now: Timestamp) -> Fetched {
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
        // A future-dated target (SGS 432) is not a value yet.
        .filter(|o| o.observation_date <= end)
        .map(|o| Point {
            date: o.observation_date,
            value: o.value,
            known_at: o.known_at,
            realtime_end: o.realtime_end,
        })
        .collect())
}

/// Read access to a bank's series at a cutoff.
struct View<'a> {
    series: &'a HashMap<String, Fetched>,
    as_of: Timestamp,
}

/// A visible series, or why it has no value.
enum Series {
    Points(Vec<Point>),
    Missing(&'static str),
}

impl View<'_> {
    fn get(&self, id: &str) -> Series {
        match self.series.get(id) {
            None => Series::Missing("PENDING"),
            Some(Err(code)) => Series::Missing(code),
            Some(Ok(points)) => {
                let mut visible: Vec<Point> = points
                    .iter()
                    .copied()
                    .filter(|p| p.visible(self.as_of))
                    .collect();
                if visible.is_empty() {
                    return Series::Missing(if points.is_empty() {
                        NO_DATA
                    } else {
                        NOT_KNOWN_AS_OF
                    });
                }
                visible.sort_by_key(|p| (p.date, p.known_at));
                // Keep the latest visible vintage per date.
                visible.dedup_by(|later, earlier| {
                    if later.date == earlier.date {
                        *earlier = *later;
                        true
                    } else {
                        false
                    }
                });
                Series::Points(visible)
            }
        }
    }

    fn points(&self, id: &str) -> Vec<Point> {
        match self.get(id) {
            Series::Points(p) => p,
            Series::Missing(_) => Vec::new(),
        }
    }

    /// The latest value of a series as a metric.
    fn latest(&self, key: &str, label: &str, unit: &str, id: &str, scale: f64) -> CbMetricDto {
        let mut m = metric(key, label, unit);
        match self.get(id) {
            Series::Points(points) => match points.last() {
                Some(p) => {
                    m.value = Some(p.value * scale);
                    m.date = Some(p.date.to_string());
                    m.source = Some(id.to_owned());
                    m.known_at = Some(rfc3339(p.known_at));
                }
                None => m.reason = Some(NO_DATA.to_owned()),
            },
            Series::Missing(code) => m.reason = Some(code.to_owned()),
        }
        m
    }

    /// Year-over-year change (%) of the latest observation of an index series.
    fn yoy(&self, key: &str, label: &str, id: &str) -> CbMetricDto {
        let mut m = metric(key, label, "% y/y");
        let points = match self.get(id) {
            Series::Points(p) => p,
            Series::Missing(code) => {
                m.reason = Some(code.to_owned());
                return m;
            }
        };
        let Some(last) = points.last() else {
            m.reason = Some(NO_DATA.to_owned());
            return m;
        };
        match yoy_at(&points, last.date) {
            Some(v) => {
                m.value = Some(v);
                m.date = Some(last.date.to_string());
                m.source = Some(id.to_owned());
                m.known_at = Some(rfc3339(last.known_at));
            }
            None => m.reason = Some(NO_DATA.to_owned()),
        }
        m
    }
}

fn metric(key: &str, label: &str, unit: &str) -> CbMetricDto {
    CbMetricDto {
        key: key.to_owned(),
        label: label.to_owned(),
        value: None,
        unit: unit.to_owned(),
        date: None,
        source: None,
        reason: None,
        known_at: None,
    }
}

/// `value(date) / value(date − 1 year) − 1`, in %.
fn yoy_at(points: &[Point], date: Date) -> Option<f64> {
    let now = points.iter().find(|p| p.date == date)?.value;
    let prior_date = date.checked_sub(1.year()).ok()?;
    let prior = points.iter().find(|p| p.date == prior_date)?.value;
    (prior != 0.0).then(|| (now / prior - 1.0) * 100.0)
}

/// Last value on or before `date`.
fn at_or_before(points: &[Point], date: Date) -> Option<f64> {
    points
        .iter()
        .rev()
        .find(|p| p.date <= date)
        .map(|p| p.value)
}

/// Rate changes of a policy series, newest first.
fn changes(points: &[Point]) -> Vec<(Date, f64, f64)> {
    let mut out = Vec::new();
    for pair in points.windows(2) {
        let (prev, cur) = (pair[0], pair[1]);
        if (cur.value - prev.value).abs() > 1e-9 {
            out.push((cur.date, cur.value, (cur.value - prev.value) * 100.0));
        }
    }
    out.reverse();
    out.truncate(MAX_DECISIONS);
    out
}

fn decision(date: Date, rate: f64, change_bp: f64) -> CbDecisionDto {
    CbDecisionDto {
        decision_date: date.to_string(),
        rate,
        change_bp: (change_bp * 100.0).round() / 100.0,
        lower: None,
        upper: None,
        deposit: None,
        lending: None,
        vote: None,
    }
}

fn cell(row: &str, year: i16, value: Option<f64>, projection: bool, source: &str) -> CbForecastDto {
    CbForecastDto {
        row: row.to_owned(),
        year,
        value,
        projection,
        source: value.map(|_| source.to_owned()),
    }
}

/// Year-end value of a series for each of `Y−4 … Y−1`.
fn year_end_actuals(view: &View<'_>, row: &str, id: &str, year: i16, out: &mut Vec<CbForecastDto>) {
    let points = view.points(id);
    for y in (year - 4)..year {
        let value = Date::new(y, 12, 31)
            .ok()
            .and_then(|d| at_or_before(&points, d))
            .filter(|_| points.iter().any(|p| p.date.year() == y));
        out.push(cell(row, y, value, false, id));
    }
}

/// Latest Focus median of `token` for `year`.
fn focus(view: &View<'_>, token: &str, year: i16) -> (Option<f64>, String) {
    let id = format!("bcb.focus.anuais.{token}.{year}");
    let value = view.points(&id).last().map(|p| p.value);
    (value, id)
}

type ViewOut = (
    &'static str,
    Vec<CbMetricDto>,
    Vec<CbDecisionDto>,
    Vec<CbForecastDto>,
);

fn bcb_view(view: &View<'_>, year: i16) -> ViewOut {
    let mut metrics = vec![
        view.latest("policy_rate", "Selic target", "%", "bcb.sgs.432", 1.0),
        view.latest(
            "effective_rate",
            "Selic effective (252)",
            "%",
            "bcb.sgs.1178",
            1.0,
        ),
        view.latest("cpi_yoy", "IPCA 12-month", "% y/y", "bcb.sgs.13522", 1.0),
        view.latest("fx_ref", "USD PTAX (sell)", "BRL", "bcb.sgs.1", 1.0),
        view.latest(
            "reserves",
            "International reserves",
            "USD bn",
            "bcb.sgs.13621",
            0.001,
        ),
    ];
    for (key, label, token) in [
        ("exp_cpi", "Focus IPCA", "IPCA"),
        ("exp_policy", "Focus Selic end-year", "Selic"),
    ] {
        let target = year + 1;
        let (value, id) = focus(view, token, target);
        let mut m = metric(key, &format!("{label} {target}"), "%");
        match value {
            Some(v) => {
                m.value = Some(v);
                m.source = Some(id.clone());
                m.date = view.points(&id).last().map(|p| p.date.to_string());
            }
            None => {
                m.reason = Some(match view.get(&id) {
                    Series::Missing(code) => code.to_owned(),
                    Series::Points(_) => NO_DATA.to_owned(),
                });
            }
        }
        metrics.push(m);
    }
    let selic = view.points("bcb.sgs.432");
    let decisions = changes(&selic)
        .into_iter()
        .map(|(d, rate, bp)| decision(d, rate, bp))
        .collect();
    let mut forecasts = Vec::new();
    // GDP: SGS 7326 is annual (dated 1 January of the year).
    let gdp = view.points("bcb.sgs.7326");
    for y in (year - 4)..year {
        let value = gdp.iter().find(|p| p.date.year() == y).map(|p| p.value);
        forecasts.push(cell("gdp", y, value, false, "bcb.sgs.7326"));
    }
    year_end_actuals(view, "cpi", "bcb.sgs.13522", year, &mut forecasts);
    year_end_actuals(view, "policy_rate", "bcb.sgs.432", year, &mut forecasts);
    for y in (year - 4)..=(year + 2) {
        forecasts.push(cell("unemployment", y, None, y >= year, ""));
    }
    for (row, token) in [
        ("gdp", "PIB_Total"),
        ("cpi", "IPCA"),
        ("policy_rate", "Selic"),
    ] {
        for y in year..=(year + 2) {
            let (value, id) = focus(view, token, y);
            forecasts.push(cell(row, y, value, true, &id));
        }
    }
    ("Selic target", metrics, decisions, forecasts)
}

fn fed_view(view: &View<'_>, year: i16) -> ViewOut {
    let mut metrics = vec![
        view.latest(
            "policy_rate",
            "Fed funds target (upper)",
            "%",
            "fred.DFEDTARU",
            1.0,
        ),
        view.latest(
            "policy_lower",
            "Fed funds target (lower)",
            "%",
            "fred.DFEDTARL",
            1.0,
        ),
        view.latest(
            "effective_rate",
            "Effective fed funds",
            "%",
            "fred.EFFR",
            1.0,
        ),
        view.latest(
            "deposit_rate",
            "Interest on reserve balances",
            "%",
            "fred.IORB",
            1.0,
        ),
        view.latest(
            "balance_sheet",
            "Total assets",
            "USD bn",
            "fred.WALCL",
            0.001,
        ),
        view.latest(
            "repo_facility",
            "Overnight reverse repo",
            "USD bn",
            "fred.RRPONTSYD",
            1.0,
        ),
        view.yoy("cpi_yoy", "CPI", "fred.CPIAUCSL"),
        view.yoy("core_pce_yoy", "Core PCE", "fred.PCEPILFE"),
        view.latest("unemployment", "Unemployment rate", "%", "fred.UNRATE", 1.0),
    ];
    let sep = |id: &str, y: i16| -> Option<f64> {
        view.points(id)
            .iter()
            .find(|p| p.date.year() == y)
            .map(|p| p.value)
    };
    for (key, label, id) in [
        ("exp_policy", "SEP median fed funds end", "fred.FEDTARMD"),
        ("exp_cpi", "SEP median PCE inflation", "fred.PCECTPIMD"),
    ] {
        let target = year + 1;
        let mut m = metric(key, &format!("{label} {target}"), "%");
        match sep(id, target) {
            Some(v) => {
                m.value = Some(v);
                m.source = Some(id.to_owned());
            }
            None => {
                m.reason = Some(match view.get(id) {
                    Series::Missing(code) => code.to_owned(),
                    Series::Points(_) => NO_DATA.to_owned(),
                });
            }
        }
        metrics.push(m);
    }
    let upper = view.points("fred.DFEDTARU");
    let lower = view.points("fred.DFEDTARL");
    let iorb = view.points("fred.IORB");
    let decisions = changes(&upper)
        .into_iter()
        .map(|(d, up, _)| {
            let lo = at_or_before(&lower, d);
            let mid = lo.map_or(up, |l| (l + up) / 2.0);
            let prev_up = upper
                .iter()
                .rev()
                .find(|p| p.date < d)
                .map_or(up, |p| p.value);
            let prev_lo = d
                .checked_sub(1.day())
                .ok()
                .and_then(|pd| at_or_before(&lower, pd))
                .unwrap_or(prev_up);
            let prev_mid = (prev_up + prev_lo) / 2.0;
            let mut dto = decision(d, mid, (mid - prev_mid) * 100.0);
            dto.upper = Some(up);
            dto.lower = lo;
            dto.deposit = at_or_before(&iorb, d);
            dto
        })
        .collect();
    let mut forecasts = Vec::new();
    // Actuals, Q4/Q4 or December values as the SEP defines them.
    let gdp = view.points("fred.GDPC1");
    let pce = view.points("fred.PCEPI");
    let unrate = view.points("fred.UNRATE");
    for y in (year - 4)..year {
        let q4 = |pts: &[Point], yy: i16, m: i8| {
            Date::new(yy, m, 1)
                .ok()
                .and_then(|d| pts.iter().find(|p| p.date == d))
                .map(|p| p.value)
        };
        let ratio = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) if b != 0.0 => Some((a / b - 1.0) * 100.0),
            _ => None,
        };
        forecasts.push(cell(
            "gdp",
            y,
            ratio(q4(&gdp, y, 10), q4(&gdp, y - 1, 10)),
            false,
            "fred.GDPC1",
        ));
        forecasts.push(cell(
            "cpi",
            y,
            ratio(q4(&pce, y, 12), q4(&pce, y - 1, 12)),
            false,
            "fred.PCEPI",
        ));
        forecasts.push(cell(
            "unemployment",
            y,
            q4(&unrate, y, 12),
            false,
            "fred.UNRATE",
        ));
    }
    year_end_actuals(view, "policy_rate", "fred.DFEDTARU", year, &mut forecasts);
    for (row, id) in [
        ("gdp", "fred.GDPC1MD"),
        ("cpi", "fred.PCECTPIMD"),
        ("unemployment", "fred.UNRATEMD"),
        ("policy_rate", "fred.FEDTARMD"),
    ] {
        for y in year..=(year + 2) {
            forecasts.push(cell(row, y, sep(id, y), true, id));
        }
    }
    ("Fed funds target range", metrics, decisions, forecasts)
}

fn ecb_view(view: &View<'_>, year: i16) -> ViewOut {
    let metrics = vec![
        view.latest(
            "policy_rate",
            "Deposit facility rate",
            "%",
            "ecb.FM.DFR",
            1.0,
        ),
        view.latest(
            "mro_rate",
            "Main refinancing rate",
            "%",
            "ecb.FM.MRR_FR",
            1.0,
        ),
        view.latest(
            "lending_rate",
            "Marginal lending rate",
            "%",
            "ecb.FM.MLFR",
            1.0,
        ),
        view.latest("effective_rate", "€STR", "%", "ecb.EST.ESTR", 1.0),
        view.latest(
            "balance_sheet",
            "Eurosystem total assets",
            "EUR bn",
            "ecb.ILM.TOTAL",
            0.001,
        ),
        view.latest(
            "cpi_yoy",
            "HICP (euro area)",
            "% y/y",
            "eurostat.prc_hicp_manr.EA",
            1.0,
        ),
    ];
    let dfr = view.points("ecb.FM.DFR");
    let mlf = view.points("ecb.FM.MLFR");
    let decisions = changes(&dfr)
        .into_iter()
        .map(|(d, rate, bp)| {
            let mut dto = decision(d, rate, bp);
            dto.deposit = Some(rate);
            dto.lending = at_or_before(&mlf, d);
            dto
        })
        .collect();
    let mut forecasts = Vec::new();
    year_end_actuals(
        view,
        "cpi",
        "eurostat.prc_hicp_manr.EA",
        year,
        &mut forecasts,
    );
    year_end_actuals(view, "policy_rate", "ecb.FM.DFR", year, &mut forecasts);
    for row in ["gdp", "unemployment"] {
        for y in (year - 4)..year {
            forecasts.push(cell(row, y, None, false, ""));
        }
    }
    for row in ["gdp", "cpi", "unemployment", "policy_rate"] {
        for y in year..=(year + 2) {
            forecasts.push(cell(row, y, None, true, ""));
        }
    }
    ("Deposit facility rate", metrics, decisions, forecasts)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]
    use super::*;

    fn p(y: i16, m: i8, d: i8, v: f64) -> Point {
        Point {
            date: Date::new(y, m, d).unwrap(),
            value: v,
            known_at: Timestamp::UNIX_EPOCH,
            realtime_end: None,
        }
    }

    #[test]
    fn changes_are_rate_moves_newest_first() {
        let s = [
            p(2026, 1, 1, 15.0),
            p(2026, 1, 2, 15.0),
            p(2026, 3, 19, 14.5),
            p(2026, 5, 7, 14.5),
            p(2026, 6, 18, 14.25),
        ];
        let c = changes(&s);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].0, Date::new(2026, 6, 18).unwrap());
        assert_eq!(c[0].2, -25.0);
        assert_eq!(c[1].2, -50.0);
        let idx = [p(2025, 10, 1, 100.0), p(2026, 10, 1, 103.0)];
        assert!((yoy_at(&idx, Date::new(2026, 10, 1).unwrap()).unwrap() - 3.0).abs() < 1e-9);
    }
}
