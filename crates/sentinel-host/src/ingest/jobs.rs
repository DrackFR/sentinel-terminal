//! `provider.trigger_sync` for `ohlcv_daily` and the job runner (SPEC-0026 §0.5.5,
//! §0.5.6). The `fundamentals` dataset branches off right after validation
//! ([`super::fundamentals`], SPEC-0026 §0.5.3 note).
//!
//! Request order (every failure is a synchronous `Error` reply, never a `JobFailed`):
//! validation → route → credentials (and force bounds) → identity → failure cooldowns →
//! need (`Fresh`) → quota reservation → single-flight and queue.
//!
//! Provider choice inside a route: the BYOK provider (brapi, Tiingo) whenever its
//! credential is usable; otherwise, only while `personal_use_sources_enabled` is on and the
//! BYOK refusal is `MISSING_CREDENTIAL` or `PROVIDER_PLAN_UNSUPPORTED` (never `VAULT_LOCKED`),
//! the personal-use Yahoo source; otherwise the BYOK provider's refusal code. The job maps sit
//! behind a `std::sync::Mutex` that is never held across `.await` (S2).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    HostEvent, ProviderHealthState, SyncState, TriggerSyncReq, TriggerSyncResp, BUSY, CANCELLED,
    FORCE_TOO_SOON, HOST_SHUTTING_DOWN, IDENTITY_MISMATCH, IDENTITY_UNAVAILABLE,
    IDENTITY_UNVERIFIED, INVALID_ARGUMENT, MISSING_CREDENTIAL, NO_ROUTE, PRODUCER_BASIS,
    PRODUCER_DUPLICATE, PRODUCER_PARSE, PRODUCER_STAMP, PROVIDER_PLAN_UNSUPPORTED, QUOTA_EXHAUSTED,
    RATE_LIMITED, STORAGE, UPSTREAM, VAULT_LOCKED,
};
use sentinel_core::{AssetClass, DataHubTopic, Figi, ProviderId, ProviderRequest};
use sentinel_storage::state::IngestionJob;
use sentinel_storage::{OhlcvProvenance, ParquetWriter, StateStore};
use tokio::sync::{watch, Semaphore};

use super::filter::{filter_bars, label_date};
use super::floor::FloorStore;
use super::fundamentals::{CvmGateway, EdgarGateway, FundamentalsState};
use super::macro_sync::{BrGateways, MacroState, MacroWatermarks};
use super::metered::{JobContext, JobWire, CURRENT_JOB};
use super::need::{compute, Need, NeedInput};
use super::quota::QuotaBook;
use super::route::{Route, RouteProvider, SessionCalendar};
use super::source::{Fetched, JobSource};
use crate::clock::{rfc3339, HostClock};
use crate::config::HostConfig;
use crate::events::{Events, Metrics};
use crate::identity::{check_listing, HostIdentity, JobResolver, ListingCheck};
use crate::vault::VaultHost;

/// The vault key name of every routed provider.
pub const API_KEY: &str = "api_key";

/// A synchronous refusal: a reply code and a static message.
pub type Refusal = (&'static str, &'static str);

/// One job's plan.
#[derive(Debug, Clone)]
struct JobSpec {
    job_id: String,
    figi: Figi,
    ticker: String,
    route: Route,
    provider: RouteProvider,
    need: Need,
    requested_at: Timestamp,
    l_star: Date,
    /// Stored coverage when the request was planned.
    coverage_min: Option<Date>,
}

#[derive(Debug)]
struct Active {
    job_id: String,
    labels: BTreeSet<Date>,
}

#[derive(Debug, Default)]
struct FigiJobs {
    active: Option<Active>,
    followup: Option<JobSpec>,
}

#[derive(Debug, Default)]
struct Table {
    by_figi: HashMap<String, FigiJobs>,
    /// Jobs accepted and not finished (queued or running).
    open_jobs: usize,
    /// When the last job of a FIGI ended.
    ended_at: HashMap<String, Timestamp>,
    /// Failure cooldowns per (FIGI, provider): code and end.
    failures: HashMap<(String, RouteProvider), (&'static str, Timestamp)>,
    /// Host-wide `RATE_LIMITED` cooldown per provider.
    rate_limited_until: HashMap<RouteProvider, Timestamp>,
    /// Last forced request per FIGI.
    forced_last: HashMap<String, Timestamp>,
    /// Forced jobs in the current UTC hour: (hour index, count).
    forced_hour: (i64, u16),
}

/// The ingestion service.
pub struct Ingest {
    pub(crate) clock: Arc<dyn HostClock>,
    pub(crate) config: HostConfig,
    pub(crate) writer: ParquetWriter,
    pub(crate) parquet_root: PathBuf,
    pub(crate) state: StateStore,
    pub(crate) vault: Arc<VaultHost>,
    pub(crate) identity: Arc<dyn HostIdentity>,
    pub(crate) events: Arc<Events>,
    pub(crate) quota: Arc<QuotaBook>,
    floors: Arc<FloorStore>,
    sources: HashMap<RouteProvider, JobSource>,
    pub(crate) metrics: Arc<Metrics>,
    table: Mutex<Table>,
    slots: Arc<Semaphore>,
    pub(crate) shutdown: watch::Receiver<bool>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The `fundamentals` dataset: its gateway and job table.
    pub(crate) fundamentals: FundamentalsState,
    /// `provider.trigger_macro_sync`: the keyless BR gateways and the macro job table.
    pub(crate) macros: MacroState,
}

/// Construction parts of [`Ingest`].
pub(crate) struct IngestParts {
    pub(crate) clock: Arc<dyn HostClock>,
    pub(crate) config: HostConfig,
    pub(crate) writer: ParquetWriter,
    pub(crate) parquet_root: PathBuf,
    pub(crate) state: StateStore,
    pub(crate) vault: Arc<VaultHost>,
    pub(crate) identity: Arc<dyn HostIdentity>,
    pub(crate) events: Arc<Events>,
    pub(crate) quota: Arc<QuotaBook>,
    pub(crate) floors: Arc<FloorStore>,
    pub(crate) sources: HashMap<RouteProvider, JobSource>,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) shutdown: watch::Receiver<bool>,
    /// The EDGAR gateway (`None` when the SPEC-0010 connectors are not compiled in).
    pub(crate) edgar: Option<EdgarGateway>,
    /// The CVM Dados Abertos gateway of B3 issuers (same condition).
    pub(crate) cvm: Option<CvmGateway>,
    /// The BCB and IBGE gateways of the BR macro jobs (`None` when not registered).
    pub(crate) macro_br: Option<BrGateways>,
    /// The FRED/ALFRED gateway of the US macro jobs (`None` when not registered).
    pub(crate) macro_us: Option<Arc<sentinel_providers::HttpGateway>>,
    /// Durable per-series completed watermarks for incremental US macro syncs.
    pub(crate) macro_watermarks: Arc<MacroWatermarks>,
}

pub(crate) fn random_job_id() -> Result<String, Refusal> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| (STORAGE, "no randomness for a job id"))?;
    Ok(sentinel_core::shp1::encode_hex(&bytes))
}

pub(crate) fn ms(value: impl Into<i64>) -> SignedDuration {
    SignedDuration::from_millis(value.into())
}

fn parse_date(text: Option<&String>) -> Result<Option<Date>, Refusal> {
    text.map(|t| t.parse::<Date>())
        .transpose()
        .map_err(|_| (INVALID_ARGUMENT, "dates must be valid YYYY-MM-DD"))
}

fn coverage_dates(c: Option<sentinel_storage::OhlcvCoverage>) -> Option<(Date, Date)> {
    let c = c?;
    Some((label_date(c.min_label_ns)?, label_date(c.max_label_ns)?))
}

pub(crate) fn is_failure_with_cooldown(code: &str) -> bool {
    [
        PRODUCER_STAMP,
        PRODUCER_DUPLICATE,
        PRODUCER_BASIS,
        PRODUCER_PARSE,
        IDENTITY_MISMATCH,
    ]
    .contains(&code)
}

impl Ingest {
    pub(crate) fn new(parts: IngestParts) -> Self {
        let slots = Arc::new(Semaphore::new(usize::from(
            parts.config.ohlcv_max_concurrent_jobs,
        )));
        Self {
            clock: parts.clock,
            config: parts.config,
            writer: parts.writer,
            parquet_root: parts.parquet_root,
            state: parts.state,
            vault: parts.vault,
            identity: parts.identity,
            events: parts.events,
            quota: parts.quota,
            floors: parts.floors,
            sources: parts.sources,
            metrics: parts.metrics,
            table: Mutex::new(Table::default()),
            slots,
            shutdown: parts.shutdown,
            tasks: Mutex::new(Vec::new()),
            fundamentals: FundamentalsState::new(parts.edgar, parts.cvm),
            macros: MacroState::new(parts.macro_br, parts.macro_us, parts.macro_watermarks),
        }
    }

    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The brapi plan mark changes with the brapi key (`vault.put_secret`).
    pub(crate) async fn clear_plan_mark(&self) {
        if self.floors.plan_mark(self.clock.now()) {
            self.floors.set_plan_mark(None).await;
        }
    }

    /// Step 3: credentials of the route's provider. Pushes one `ProviderHealthChanged`
    /// per state transition and never retries.
    async fn check_credentials(
        &self,
        provider: RouteProvider,
        now: Timestamp,
    ) -> Result<(), Refusal> {
        let id = provider.id();
        if provider == RouteProvider::Brapi && self.floors.plan_mark(now) {
            self.events.set_health(
                id,
                ProviderHealthState::Degraded,
                Some("plan_lacks_include_raw"),
            );
            return Err((
                PROVIDER_PLAN_UNSUPPORTED,
                "brapi plan lacks includeRaw; no other B3 route in this build",
            ));
        }
        if !self.vault.is_unlocked() {
            self.events
                .set_health(id, ProviderHealthState::VaultLocked, None);
            return Err((VAULT_LOCKED, "the vault is locked"));
        }
        let pid = provider
            .provider_id()
            .map_err(|_| (STORAGE, "provider id"))?;
        match self.vault.get_secret_internal(&pid, API_KEY).await {
            Ok(Some(_key)) => Ok(()),
            Ok(None) => {
                self.events
                    .set_health(id, ProviderHealthState::MissingCredential, None);
                Err((MISSING_CREDENTIAL, "no key stored for the provider"))
            }
            Err(crate::error::HostError::VaultLocked) => {
                self.events
                    .set_health(id, ProviderHealthState::VaultLocked, None);
                Err((VAULT_LOCKED, "the vault is locked"))
            }
            Err(_) => Err((STORAGE, "vault read failed")),
        }
    }

    /// Picks the provider of `route` (module docs): the first BYOK provider whose
    /// credential is usable, else the personal-use source when the setting is on, else
    /// the first BYOK refusal.
    ///
    /// Only a refusal that proves the BYOK provider cannot serve (no key stored, or a
    /// plan without raw prices) lets selection fall through to the personal-use source.
    /// Any other refusal ends selection: a locked vault does not say whether a key exists,
    /// and storage keeps the first bar captured per date, so a personal-use backfill taken
    /// while the vault is locked would shadow the BYOK provider for good.
    async fn select_provider(
        &self,
        route: &Route,
        now: Timestamp,
    ) -> Result<RouteProvider, Refusal> {
        let mut refusal: Option<Refusal> = None;
        for &provider in route.providers {
            if !self.sources.contains_key(&provider) {
                continue;
            }
            if provider.is_personal_use() {
                if self.config.personal_use_sources_enabled {
                    return Ok(provider);
                }
                continue;
            }
            match self.check_credentials(provider, now).await {
                Ok(()) => return Ok(provider),
                Err(r) if matches!(r.0, MISSING_CREDENTIAL | PROVIDER_PLAN_UNSUPPORTED) => {
                    refusal.get_or_insert(r);
                }
                Err(r) => return Err(r),
            }
        }
        Err(refusal.unwrap_or((NO_ROUTE, "the provider of this route is not compiled in")))
    }

    pub(crate) fn check_force(&self, figi: &str, now: Timestamp) -> Result<(), Refusal> {
        let mut table = self.table();
        if let Some(last) = table.forced_last.get(figi) {
            if now
                < last
                    .checked_add(ms(self.config.ohlcv_force_min_interval_ms))
                    .unwrap_or(*last)
            {
                return Err((
                    FORCE_TOO_SOON,
                    "a forced request for this FIGI is too recent",
                ));
            }
        }
        let hour = now.as_second().div_euclid(3_600);
        if table.forced_hour.0 != hour {
            table.forced_hour = (hour, 0);
        }
        if table.forced_hour.1 >= self.config.ohlcv_forced_jobs_per_hour {
            return Err((QUOTA_EXHAUSTED, "forced jobs per hour exhausted"));
        }
        table.forced_hour.1 += 1;
        table.forced_last.insert(figi.to_owned(), now);
        Ok(())
    }

    fn check_cooldowns(
        &self,
        figi: &str,
        provider: RouteProvider,
        now: Timestamp,
    ) -> Result<(), Refusal> {
        let table = self.table();
        if let Some((code, until)) = table.failures.get(&(figi.to_owned(), provider)) {
            if now < *until {
                return Err((code, "the last job for this FIGI failed recently"));
            }
        }
        if let Some(until) = table.rate_limited_until.get(&provider) {
            if now < *until {
                return Err((RATE_LIMITED, "the provider is rate limited"));
            }
        }
        Ok(())
    }

    /// Handles `provider.trigger_sync` (§0.5.5).
    ///
    /// # Errors
    /// A [`Refusal`]: reply code and redacted message.
    pub(crate) async fn trigger_sync(
        self: &Arc<Self>,
        req: TriggerSyncReq,
    ) -> Result<TriggerSyncResp, Refusal> {
        let requested_at = self.clock.now();
        if *self.shutdown.borrow() {
            return Err((HOST_SHUTTING_DOWN, "the host is shutting down"));
        }
        // 1. Validation.
        let figi = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "invalid trigger_sync request"))?;
        if req.dataset == sentinel_core::shp1::DATASET_FUNDAMENTALS {
            return self.trigger_fundamentals(&req, figi, requested_at).await;
        }
        let start = parse_date(req.start.as_ref())?;
        let end = parse_date(req.end.as_ref())?;
        // 2. Route, 3. credentials (the first usable provider of the route).
        let route =
            Route::for_token(&req.exchange).ok_or((NO_ROUTE, "no route for this exchange"))?;
        let provider = self.select_provider(&route, requested_at).await?;
        // 3. Force bounds.
        if req.force {
            self.check_force(figi.as_str(), requested_at)?;
        }
        // 4. Identity (§0.5.4), for every request.
        match check_listing(
            self.identity.as_ref(),
            &req.ticker,
            &req.exchange,
            &figi,
            &rfc3339(requested_at),
        )
        .await
        {
            ListingCheck::Verified => {}
            ListingCheck::Unverified => {
                return Err((
                    IDENTITY_UNVERIFIED,
                    "the listing does not resolve to this FIGI",
                ))
            }
            ListingCheck::Unavailable => {
                return Err((IDENTITY_UNAVAILABLE, "identity resolution is unavailable"))
            }
        }
        self.check_cooldowns(figi.as_str(), provider, requested_at)?;
        // 5. Need and freshness.
        let l_star = route
            .latest_knowable_label(requested_at)
            .ok_or((INVALID_ARGUMENT, "date out of range"))?;
        let coverage = coverage_dates(
            self.writer
                .ohlcv_coverage(&figi)
                .await
                .map_err(|_| (STORAGE, "coverage read failed"))?,
        );
        let ttl = ms(i64::try_from(self.config.ohlcv_history_floor_ttl_ms).unwrap_or(i64::MAX));
        let floor = if req.force {
            None
        } else {
            self.floors
                .floor(figi.as_str(), provider.id(), requested_at, ttl)
        };
        let cooldown_active = !req.force && {
            let table = self.table();
            table.ended_at.get(figi.as_str()).is_some_and(|ended| {
                requested_at
                    < ended
                        .checked_add(ms(self.config.ohlcv_sync_cooldown_ms))
                        .unwrap_or(*ended)
            })
        };
        let mut calendar = SessionCalendar::new(route.market);
        let need = compute(
            &NeedInput {
                start,
                end,
                l_star,
                coverage,
                floor,
                cooldown_active,
                history_years: self.config.ohlcv_default_history_years,
            },
            &mut calendar,
        );
        if need.is_empty() {
            return Ok(TriggerSyncResp {
                job_id: String::new(),
                state: SyncState::Fresh,
            });
        }
        let labels = need.all();
        // Joined needs no reservation.
        if let Some(joined) = self.try_join(figi.as_str(), &labels) {
            return Ok(TriggerSyncResp {
                job_id: joined,
                state: SyncState::Joined,
            });
        }
        // Quota reservation (worst case), before anything is queued.
        let job_id = random_job_id()?;
        self.quota
            .reserve(
                provider,
                &job_id,
                provider.reservation_units(),
                (provider == RouteProvider::Tiingo).then_some(req.ticker.as_str()),
                requested_at,
            )
            .await
            .map_err(|r| (r.code(), "quota ledger refused the request"))?;
        let spec = JobSpec {
            job_id: job_id.clone(),
            figi: figi.clone(),
            ticker: req.ticker.clone(),
            route,
            provider,
            need,
            requested_at,
            l_star,
            coverage_min: coverage.map(|(min, _)| min),
        };
        // 6. Single-flight and queue.
        enum Placed {
            Start(JobSpec),
            Followup(String),
            Joined(String),
            Busy,
        }
        let placed = {
            let mut guard = self.table();
            let table = &mut *guard;
            let capacity = usize::from(self.config.ohlcv_job_queue_capacity);
            let running = table
                .by_figi
                .get_mut(figi.as_str())
                .filter(|jobs| jobs.active.is_some());
            match running {
                Some(jobs) => {
                    let joined = jobs
                        .active
                        .as_ref()
                        .filter(|active| labels.is_subset(&active.labels))
                        .map(|active| active.job_id.clone());
                    if let Some(id) = joined {
                        Placed::Joined(id)
                    } else if let Some(followup) = jobs.followup.as_mut() {
                        followup
                            .need
                            .catch_up
                            .extend(spec.need.catch_up.iter().copied());
                        followup
                            .need
                            .backfill
                            .extend(spec.need.backfill.iter().copied());
                        followup.need.below_coverage |= spec.need.below_coverage;
                        followup.need.end_label = followup.need.end_label.max(spec.need.end_label);
                        followup.requested_at = followup.requested_at.max(spec.requested_at);
                        followup.l_star = followup.l_star.max(spec.l_star);
                        if followup.coverage_min.is_none() {
                            followup.coverage_min = spec.coverage_min;
                        }
                        Placed::Followup(followup.job_id.clone())
                    } else if table.open_jobs >= capacity {
                        Placed::Busy
                    } else {
                        table.open_jobs += 1;
                        jobs.followup = Some(spec.clone());
                        Placed::Followup(spec.job_id.clone())
                    }
                }
                None if table.open_jobs >= capacity => Placed::Busy,
                None => {
                    table.open_jobs += 1;
                    table
                        .by_figi
                        .entry(figi.as_str().to_owned())
                        .or_default()
                        .active = Some(Active {
                        job_id: spec.job_id.clone(),
                        labels: labels.clone(),
                    });
                    Placed::Start(spec.clone())
                }
            }
        };
        match placed {
            Placed::Start(spec) => {
                self.record_job(&spec.job_id, provider, "queued").await;
                self.spawn_job(spec);
                Ok(TriggerSyncResp {
                    job_id,
                    state: SyncState::Accepted,
                })
            }
            Placed::Followup(id) => {
                if id == job_id {
                    self.record_job(&id, provider, "queued").await;
                } else {
                    // Merged into an existing follow-up: its reservation covers one window.
                    self.quota.release(provider, &job_id).await;
                }
                Ok(TriggerSyncResp {
                    job_id: id,
                    state: SyncState::Accepted,
                })
            }
            Placed::Joined(id) => {
                self.quota.release(provider, &job_id).await;
                Ok(TriggerSyncResp {
                    job_id: id,
                    state: SyncState::Joined,
                })
            }
            Placed::Busy => {
                self.quota.release(provider, &job_id).await;
                Err((BUSY, "the job queue is full"))
            }
        }
    }

    fn try_join(&self, figi: &str, labels: &BTreeSet<Date>) -> Option<String> {
        let table = self.table();
        let active = table.by_figi.get(figi)?.active.as_ref()?;
        labels
            .is_subset(&active.labels)
            .then(|| active.job_id.clone())
    }

    async fn record_job(&self, job_id: &str, provider: RouteProvider, status: &str) {
        let Ok(provider_id) = provider.provider_id() else {
            return;
        };
        let job = IngestionJob {
            job_id: job_id.to_owned(),
            provider_id,
            status: status.to_owned(),
            updated_at: self.clock.now(),
        };
        if self.state.put_ingestion_job(job).await.is_err() {
            tracing::error!(status, "ingestion_jobs bookkeeping write failed");
        }
    }

    fn spawn_job(self: &Arc<Self>, spec: JobSpec) {
        let this = Arc::clone(self);
        self.track(tokio::spawn(async move { this.run_job(spec).await }));
    }

    /// Keeps a job task so shutdown can wait for it.
    pub(crate) fn track(&self, handle: tokio::task::JoinHandle<()>) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        tasks.retain(|t| !t.is_finished());
        tasks.push(handle);
    }

    /// Waits for every running job task (shutdown).
    pub(crate) async fn join_jobs(&self) {
        loop {
            let next = self
                .tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop();
            match next {
                Some(handle) => {
                    let _ = handle.await;
                }
                None => break,
            }
        }
    }

    async fn run_job(self: Arc<Self>, spec: JobSpec) {
        let mut shutdown = self.shutdown.clone();
        let ctx = Arc::new(JobContext {
            job_id: spec.job_id.clone(),
            wire: JobWire::default(),
        });
        let outcome = tokio::select! {
            result = CURRENT_JOB.scope(Arc::clone(&ctx), self.execute(&spec, &ctx)) => result,
            _ = shutdown.wait_for(|stop| *stop) => Err(HOST_SHUTTING_DOWN),
        };
        self.finish(&spec, &ctx, outcome).await;
    }

    async fn execute(&self, spec: &JobSpec, ctx: &JobContext) -> Result<JobDone, &'static str> {
        let _slot = self.slots.acquire().await.map_err(|_| HOST_SHUTTING_DOWN)?;
        self.record_job(&spec.job_id, spec.provider, "running")
            .await;
        let source = self.sources.get(&spec.provider).ok_or(UPSTREAM)?.clone();
        let provider_id = spec.provider.provider_id().map_err(|_| UPSTREAM)?;
        // Keys are read per job and dropped (zeroized) when the job ends.
        let key = match &source {
            JobSource::Double(_) => None,
            JobSource::Real(real) if !real.needs_key() => None,
            JobSource::Real(_) => {
                let key = self
                    .vault
                    .get_secret_internal(&provider_id, API_KEY)
                    .await
                    .map_err(|_| CANCELLED)?
                    .ok_or(CANCELLED)?;
                Some(sentinel_providers::SecretString::new(key.expose_secret()))
            }
        };
        let labels = spec.need.all();
        let first = *labels.first().ok_or(UPSTREAM)?;
        let request = ProviderRequest {
            topic: DataHubTopic::MarketQuote(spec.figi.clone()),
            as_of_date: spec.requested_at,
            start: Some(first),
            end: Some(spec.l_star),
        };
        // The vendor symbol: the Sentinel ticker, or its Yahoo form (`PETR4.SA`, `BRK-B`).
        let symbol = if spec.provider == RouteProvider::Yahoo {
            sentinel_providers::personal::yahoo::to_yahoo_symbol(
                &spec.ticker,
                Some(spec.route.exchange_token()),
            )
            .map_err(|_| IDENTITY_MISMATCH)?
        } else {
            spec.ticker.clone()
        };
        let resolver = JobResolver {
            provider: provider_id.clone(),
            symbol: symbol.clone(),
            figi: spec.figi.clone(),
        };
        let fetched = source
            .fetch(&request, &spec.figi, &symbol, key, &resolver, &self.clock)
            .await?;
        if fetched.figi != spec.figi {
            return Err(IDENTITY_MISMATCH);
        }
        if fetched.reconstructed {
            // D3: reconstructed-from-adjusted bars are never stored.
            let refused = ctx
                .wire
                .statuses()
                .first()
                .is_some_and(|s| matches!(s, 400 | 403));
            if fetched.include_raw_refused && refused {
                self.floors.set_plan_mark(Some(self.clock.now())).await;
                self.events.set_health(
                    spec.provider.id(),
                    ProviderHealthState::Degraded,
                    Some("plan_lacks_include_raw"),
                );
            }
            return Err(PRODUCER_BASIS);
        }
        self.persist(spec, &provider_id, fetched).await
    }

    async fn persist(
        &self,
        spec: &JobSpec,
        provider_id: &ProviderId,
        fetched: Fetched,
    ) -> Result<JobDone, &'static str> {
        let labels = spec.need.all();
        let coverage = coverage_dates(
            self.writer
                .ohlcv_coverage(&spec.figi)
                .await
                .map_err(|_| STORAGE)?,
        );
        let requested_ns = i64::try_from(spec.requested_at.as_nanosecond()).map_err(|_| STORAGE)?;
        let captured_ns =
            i64::try_from(fetched.captured_at.as_nanosecond()).map_err(|_| STORAGE)?;
        let clock = spec.route.clock();
        let mut calendar = SessionCalendar::new(spec.route.market);
        let filtered = filter_bars(
            &fetched.bars,
            &labels,
            coverage,
            &clock,
            requested_ns.min(captured_ns),
            &mut calendar,
        )?;
        Metrics::add(&self.metrics.forming_dropped, filtered.forming_dropped);
        Metrics::add(&self.metrics.overlap_dropped, filtered.overlap_dropped);
        Metrics::add(
            &self.metrics.calendar_unchecked,
            filtered.calendar_unchecked,
        );
        // Group by calendar year: catch-up years ascending, then backfill years descending.
        let mut catch_up: std::collections::BTreeMap<i16, Vec<_>> =
            std::collections::BTreeMap::new();
        let mut backfill: std::collections::BTreeMap<i16, Vec<_>> =
            std::collections::BTreeMap::new();
        for bar in filtered.keep {
            let Some(date) = label_date(bar.timestamp_ns) else {
                continue;
            };
            let groups = if spec.need.backfill.contains(&date) {
                &mut backfill
            } else {
                &mut catch_up
            };
            groups.entry(date.year()).or_default().push(bar);
        }
        let provenance = OhlcvProvenance {
            source_provider: provider_id.clone(),
            clock,
            captured_at: fetched.captured_at,
        };
        let mut done = JobDone {
            earliest_returned: filtered.earliest_returned,
            ..JobDone::default()
        };
        let ordered = catch_up.into_iter().chain(backfill.into_iter().rev());
        for (_, bars) in ordered {
            let path = self
                .writer
                .write_raw_ohlcv(
                    &spec.figi,
                    AssetClass::Eq,
                    spec.route.region,
                    &provenance,
                    &bars,
                )
                .await
                .map_err(|_| STORAGE)?;
            done.row_count += bars.len() as u64;
            let relative = path
                .strip_prefix(&self.parquet_root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            done.partition_paths.push(relative);
        }
        Ok(done)
    }

    async fn finish(
        self: &Arc<Self>,
        spec: &JobSpec,
        ctx: &JobContext,
        outcome: Result<JobDone, &'static str>,
    ) {
        let now = self.clock.now();
        let dataset = sentinel_core::shp1::DATASET_OHLCV_DAILY.to_owned();
        // Bookkeeping first; the terminal event is pushed only after the job table is
        // updated, so a request sent on `DataReady` / `JobFailed` never joins this job.
        let event = match &outcome {
            Ok(done) => {
                self.record_job(&spec.job_id, spec.provider, "completed")
                    .await;
                self.record_floor(spec, done, now).await;
                HostEvent::DataReady {
                    job_id: spec.job_id.clone(),
                    provider_id: spec.provider.id().to_owned(),
                    dataset,
                    partition_paths: done.partition_paths.clone(),
                    row_count: done.row_count,
                    completed_at: rfc3339(now),
                }
            }
            Err(code) => {
                self.record_job(&spec.job_id, spec.provider, &format!("failed:{code}"))
                    .await;
                tracing::warn!(
                    job_code = *code,
                    provider = spec.provider.id(),
                    "ohlcv job failed"
                );
                HostEvent::JobFailed {
                    job_id: spec.job_id.clone(),
                    provider_id: Some(spec.provider.id().to_owned()),
                    dataset,
                    code: (*code).to_owned(),
                    observed_at: rfc3339(now),
                }
            }
        };
        self.quota.release(spec.provider, &spec.job_id).await;
        let next = {
            let mut table = self.table();
            table.open_jobs = table.open_jobs.saturating_sub(1);
            table.ended_at.insert(spec.figi.as_str().to_owned(), now);
            if let Err(code) = &outcome {
                let key = (spec.figi.as_str().to_owned(), spec.provider);
                if is_failure_with_cooldown(code) {
                    let until = now
                        .checked_add(ms(self.config.ohlcv_sync_cooldown_ms))
                        .unwrap_or(now);
                    table.failures.insert(key, (*code, until));
                } else if *code == UPSTREAM || *code == RATE_LIMITED {
                    let mut until = now
                        .checked_add(ms(self.config.ohlcv_upstream_cooldown_ms))
                        .unwrap_or(now);
                    if *code == RATE_LIMITED {
                        let retry_ms = ctx
                            .wire
                            .retry_after_ms
                            .load(std::sync::atomic::Ordering::SeqCst);
                        let retry = now
                            .checked_add(ms(i64::try_from(retry_ms).unwrap_or(i64::MAX)))
                            .unwrap_or(now);
                        until = until.max(retry);
                        table.rate_limited_until.insert(spec.provider, until);
                    }
                    table.failures.insert(key, (*code, until));
                }
            }
            let jobs = table
                .by_figi
                .entry(spec.figi.as_str().to_owned())
                .or_default();
            jobs.active = None;
            let followup = jobs.followup.take();
            if let Some(next) = &followup {
                jobs.active = Some(Active {
                    job_id: next.job_id.clone(),
                    labels: next.need.all(),
                });
            } else {
                table.by_figi.remove(spec.figi.as_str());
            }
            followup
        };
        self.events.push(event);
        if let Some(next) = next {
            if *self.shutdown.borrow() {
                self.finish_unstarted(next).await;
            } else {
                self.spawn_job(next);
            }
        }
    }

    /// A follow-up that never started because the host is stopping.
    fn finish_unstarted(self: &Arc<Self>, spec: JobSpec) -> crate::identity::BoxFuture<'_, ()> {
        let this = Arc::clone(self);
        Box::pin(async move {
            let ctx = JobContext {
                job_id: spec.job_id.clone(),
                wire: JobWire::default(),
            };
            this.finish(&spec, &ctx, Err(HOST_SHUTTING_DOWN)).await;
        })
    }

    async fn record_floor(&self, spec: &JobSpec, done: &JobDone, now: Timestamp) {
        if !spec.need.below_coverage {
            return;
        }
        let Some(s) = spec.need.all().first().copied() else {
            return;
        };
        let floor = match (done.earliest_returned, spec.coverage_min) {
            (Some(e), min) if e > s => Some(min.map_or(e, |m| e.min(m))),
            (Some(_), _) => None,
            (None, Some(min)) => Some(min),
            (None, None) => {
                SessionCalendar::new(spec.route.market).next_session_after(spec.need.end_label)
            }
        };
        if let Some(floor) = floor {
            self.floors
                .record_floor(spec.figi.as_str(), spec.provider.id(), floor, now)
                .await;
        }
    }
}

/// A completed job.
#[derive(Debug, Default)]
struct JobDone {
    partition_paths: Vec<String>,
    row_count: u64,
    earliest_returned: Option<Date>,
}

/// Provider id stamped on bars imported from a COTAHIST file the user supplied.
const COTAHIST_PROVIDER: &str = "b3_cotahist";

impl Ingest {
    /// Manual B3 COTAHIST import of one listing (batch I `IMPORT`). The listing must resolve
    /// to `figi` (§0.5.4); bars on days the B3 calendar has no session, forming bars and
    /// dates inside the stored coverage are dropped (the earliest stored bar of a date is
    /// never replaced); the rest goes through the single writer, one year at a time.
    pub(crate) async fn import_cotahist(
        &self,
        figi: &Figi,
        ticker: &str,
        bars: &[sentinel_core::RawOhlcvBar],
    ) -> sentinel_core::tools::ImportResultDto {
        let mut out = sentinel_core::tools::ImportResultDto {
            ticker: ticker.to_owned(),
            figi: figi.as_str().to_owned(),
            found: u32::try_from(bars.len()).unwrap_or(u32::MAX),
            written: 0,
            skipped_covered: 0,
            first: None,
            last: None,
            error: None,
        };
        let fail = |mut out: sentinel_core::tools::ImportResultDto, code: &str| {
            out.error = Some(code.to_owned());
            out
        };
        if bars.is_empty() {
            return out;
        }
        let now = self.clock.now();
        match check_listing(self.identity.as_ref(), ticker, "B3", figi, &rfc3339(now)).await {
            ListingCheck::Verified => {}
            ListingCheck::Unverified => return fail(out, IDENTITY_UNVERIFIED),
            ListingCheck::Unavailable => return fail(out, IDENTITY_UNAVAILABLE),
        }
        if self
            .table()
            .by_figi
            .get(figi.as_str())
            .is_some_and(|j| j.active.is_some())
        {
            return fail(out, BUSY);
        }
        let Some(route) = Route::for_token("B3") else {
            return fail(out, NO_ROUTE);
        };
        let Ok(provider_id) = ProviderId::new(COTAHIST_PROVIDER) else {
            return fail(out, STORAGE);
        };
        let mut calendar = SessionCalendar::new(route.market);
        // Days without a B3 session never reach the filter (it would refuse the file).
        let session_bars: Vec<_> = bars
            .iter()
            .copied()
            .filter(|b| label_date(b.timestamp_ns).is_some_and(|d| calendar.day(d).is_need_day()))
            .collect();
        let (Some(first), Some(last)) = (
            session_bars
                .first()
                .and_then(|b| label_date(b.timestamp_ns)),
            session_bars.last().and_then(|b| label_date(b.timestamp_ns)),
        ) else {
            return out;
        };
        let coverage = match self.writer.ohlcv_coverage(figi).await {
            Ok(c) => coverage_dates(c),
            Err(_) => return fail(out, STORAGE),
        };
        let need: BTreeSet<Date> = calendar.need_days(first, last).into_iter().collect();
        let Ok(bound_ns) = i64::try_from(now.as_nanosecond()) else {
            return fail(out, STORAGE);
        };
        let clock = route.clock();
        let filtered = match filter_bars(
            &session_bars,
            &need,
            coverage,
            &clock,
            bound_ns,
            &mut calendar,
        ) {
            Ok(f) => f,
            Err(code) => return fail(out, code),
        };
        out.skipped_covered = u32::try_from(filtered.overlap_dropped).unwrap_or(u32::MAX);
        let provenance = OhlcvProvenance {
            source_provider: provider_id,
            clock,
            captured_at: now,
        };
        let mut years: std::collections::BTreeMap<i16, Vec<_>> = std::collections::BTreeMap::new();
        for bar in filtered.keep {
            if let Some(date) = label_date(bar.timestamp_ns) {
                years.entry(date.year()).or_default().push(bar);
            }
        }
        // Older years first below the coverage, newer years first above it: each write
        // stays contiguous with what is stored.
        let below: Vec<_> = years
            .iter()
            .filter(|(y, _)| coverage.is_some_and(|(min, _)| **y <= min.year()))
            .map(|(y, _)| *y)
            .rev()
            .collect();
        let order: Vec<i16> = below
            .iter()
            .copied()
            .chain(years.keys().copied().filter(|y| !below.contains(y)))
            .collect();
        for year in order {
            let Some(group) = years.get(&year) else {
                continue;
            };
            if self
                .writer
                .write_raw_ohlcv(figi, AssetClass::Eq, route.region, &provenance, group)
                .await
                .is_err()
            {
                return fail(out, STORAGE);
            }
            out.written += u32::try_from(group.len()).unwrap_or(u32::MAX);
            for bar in group {
                let Some(date) = label_date(bar.timestamp_ns) else {
                    continue;
                };
                let text = date.to_string();
                if out.first.as_ref().is_none_or(|f| text < *f) {
                    out.first = Some(text.clone());
                }
                if out.last.as_ref().is_none_or(|l| text > *l) {
                    out.last = Some(text);
                }
            }
        }
        out
    }
}
