//! `provider.trigger_sync` for the `fundamentals` dataset (vertical slice 2; SPEC-0026
//! §0.5.3 note): issuer facts, the issuer profile and the FIGI → issuer link of one
//! listing, written through the host's single `ParquetWriter`.
//!
//! Request order (every failure is a synchronous `Error` reply, never a `JobFailed`):
//! validation (shared, `start`/`end` must be absent) → route (US → SEC EDGAR, B3 → CVM
//! Dados Abertos, anything else `NO_ROUTE`) → credentials (EDGAR only: the `sec_edgar /
//! user_agent` vault entry, the user's SEC contact; `MISSING_CREDENTIAL` without a valid
//! one; CVM is keyless) and force bounds → identity (`check_listing`) → failure cooldowns
//! → freshness cooldown (`fundamentals_sync_cooldown_ms` for EDGAR,
//! `fundamentals_br_sync_cooldown_ms` for CVM, bypassed by `force`) → single flight per
//! FIGI (`Joined`) and queue. Jobs run one at a time host-wide, which also keeps the CVM
//! capture order total.
//!
//! Rule S5: the SEC contact is a vault secret like an API key. It is read per job, kept in
//! zeroizing buffers on the host side, sent only as the `User-Agent` of SEC requests and
//! never logged, echoed in an error or put in any outbound frame.

#[cfg(sentinel_has_global)]
pub(crate) mod cvm;
#[cfg(sentinel_has_global)]
pub(crate) mod edgar;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::Timestamp;
use sentinel_core::shp1::{
    HostEvent, ProviderHealthState, SyncState, TriggerSyncReq, TriggerSyncResp, BUSY,
    DATASET_FUNDAMENTALS, HOST_SHUTTING_DOWN, IDENTITY_UNAVAILABLE, IDENTITY_UNVERIFIED,
    INVALID_CREDENTIAL, MISSING_CREDENTIAL, NO_ROUTE, RATE_LIMITED, STORAGE, UPSTREAM,
    VAULT_LOCKED,
};
use sentinel_core::{Figi, ProviderId};
use sentinel_storage::state::IngestionJob;
use tokio::sync::Semaphore;

use super::jobs::{is_failure_with_cooldown, ms, random_job_id, Ingest, Refusal};
use super::metered::{JobContext, JobWire, CURRENT_JOB};
use super::route::{Market, Route};
use crate::clock::rfc3339;
use crate::identity::{check_listing, ListingCheck};

#[cfg(sentinel_has_global)]
#[doc(hidden)]
pub use cvm::archives_held_peak;
#[cfg(sentinel_has_global)]
pub(crate) use cvm::CvmGateway;
#[cfg(sentinel_has_global)]
pub(crate) use edgar::EdgarGateway;

/// Without the SPEC-0010 connectors there is no EDGAR gateway (never constructed).
#[cfg(not(sentinel_has_global))]
#[derive(Clone)]
pub(crate) enum EdgarGateway {}

/// Without the SPEC-0010 connectors there is no CVM gateway (never constructed).
#[cfg(not(sentinel_has_global))]
#[derive(Clone)]
pub(crate) enum CvmGateway {}

/// Provider id of the EDGAR connector (vault namespace and health row).
pub const SEC_EDGAR: &str = "sec_edgar";
/// Vault key name of the user's SEC contact (`"<AppName> <email>"`).
pub const SEC_USER_AGENT_KEY: &str = "user_agent";
/// Provider id of the CVM Dados Abertos connector (B3 issuers; keyless).
pub const CVM_DADOS_ABERTOS: &str = "cvm_dados_abertos";

/// The provider id of a market's fundamentals source.
fn source_of(market: Market) -> &'static str {
    match market {
        Market::B3 => CVM_DADOS_ABERTOS,
        Market::Us => SEC_EDGAR,
    }
}

/// One fundamentals job.
#[derive(Debug, Clone)]
pub(crate) struct FundamentalsJob {
    pub(crate) job_id: String,
    pub(crate) figi: Figi,
    pub(crate) ticker: String,
    /// The exchange token of the request (`US`, `XNAS`, `XNYS`, `ARCX`, `B3`, `BVMF`).
    pub(crate) exchange: String,
    pub(crate) market: Market,
    /// The route's exchange time zone (the civil "today" of the B3 link).
    pub(crate) tz: jiff::tz::TimeZone,
}

/// A completed fundamentals job.
#[derive(Debug, Default)]
pub(crate) struct FundamentalsDone {
    pub(crate) partition_paths: Vec<String>,
    pub(crate) row_count: u64,
}

#[derive(Debug, Default)]
struct Table {
    /// Running or queued job per FIGI.
    active: HashMap<String, String>,
    /// When the last successful job of a FIGI ended.
    ended_at: HashMap<String, Timestamp>,
    /// Failure cooldowns per FIGI: code and end.
    failures: HashMap<String, (&'static str, Timestamp)>,
    /// Host-wide `RATE_LIMITED` cooldown per provider.
    rate_limited_until: HashMap<&'static str, Timestamp>,
}

/// The fundamentals gateway and job table, owned by [`Ingest`].
pub(crate) struct FundamentalsState {
    edgar: Option<EdgarGateway>,
    cvm: Option<CvmGateway>,
    table: Mutex<Table>,
    /// One fundamentals job host-wide (SEC fair access and a total CVM capture order).
    run: Arc<Semaphore>,
}

impl FundamentalsState {
    pub(crate) fn new(edgar: Option<EdgarGateway>, cvm: Option<CvmGateway>) -> Self {
        Self {
            edgar,
            cvm,
            table: Mutex::new(Table::default()),
            run: Arc::new(Semaphore::new(1)),
        }
    }

    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn sec_edgar_id() -> Result<ProviderId, Refusal> {
    ProviderId::new(SEC_EDGAR).map_err(|_| (STORAGE, "provider id"))
}

impl Ingest {
    /// The `fundamentals` branch of `provider.trigger_sync` (validation already passed).
    pub(crate) async fn trigger_fundamentals(
        self: &Arc<Self>,
        req: &TriggerSyncReq,
        figi: Figi,
        requested_at: Timestamp,
    ) -> Result<TriggerSyncResp, Refusal> {
        debug_assert_eq!(req.dataset, DATASET_FUNDAMENTALS);
        // 2. Route.
        let route =
            Route::for_token(&req.exchange).ok_or((NO_ROUTE, "no route for this exchange"))?;
        let routed = match route.market {
            Market::Us => self.fundamentals.edgar.is_some(),
            Market::B3 => self.fundamentals.cvm.is_some(),
        };
        if !routed {
            return Err((NO_ROUTE, "no fundamentals source for this exchange"));
        }
        let provider = source_of(route.market);
        let cooldown_ms = match route.market {
            Market::Us => self.config.fundamentals_sync_cooldown_ms,
            Market::B3 => self.config.fundamentals_br_sync_cooldown_ms,
        };
        // 3. Credentials (EDGAR only; CVM is keyless) and force bounds.
        if route.market == Market::Us {
            self.check_sec_contact().await?;
        }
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
        // 5. Cooldowns, freshness, single flight and queue.
        let job_id = random_job_id()?;
        let capacity = usize::from(self.config.ohlcv_job_queue_capacity);
        enum Placed {
            Start,
            Joined(String),
            Fresh,
        }
        let placed = {
            let mut table = self.fundamentals.table();
            let key = figi.as_str();
            if let Some((code, until)) = table.failures.get(key) {
                if requested_at < *until {
                    return Err((code, "the last job for this FIGI failed recently"));
                }
            }
            if table
                .rate_limited_until
                .get(provider)
                .is_some_and(|until| requested_at < *until)
            {
                return Err((RATE_LIMITED, "the provider is rate limited"));
            }
            if let Some(active) = table.active.get(key) {
                Placed::Joined(active.clone())
            } else if !req.force
                && table.ended_at.get(key).is_some_and(|ended| {
                    requested_at < ended.checked_add(ms(cooldown_ms)).unwrap_or(*ended)
                })
            {
                Placed::Fresh
            } else if table.active.len() >= capacity {
                return Err((BUSY, "the job queue is full"));
            } else {
                table.active.insert(key.to_owned(), job_id.clone());
                Placed::Start
            }
        };
        match placed {
            Placed::Fresh => Ok(TriggerSyncResp {
                job_id: String::new(),
                state: SyncState::Fresh,
            }),
            Placed::Joined(id) => Ok(TriggerSyncResp {
                job_id: id,
                state: SyncState::Joined,
            }),
            Placed::Start => {
                let job = FundamentalsJob {
                    job_id: job_id.clone(),
                    figi,
                    ticker: req.ticker.clone(),
                    exchange: req.exchange.clone(),
                    market: route.market,
                    tz: route.tz.clone(),
                };
                self.record_fundamentals_job(&job, "queued").await;
                let this = Arc::clone(self);
                self.track(tokio::spawn(async move {
                    this.run_fundamentals(job).await;
                }));
                Ok(TriggerSyncResp {
                    job_id,
                    state: SyncState::Accepted,
                })
            }
        }
    }

    /// Step 3: the vault holds a valid SEC contact. Pushes one `ProviderHealthChanged`
    /// per state transition. The contact is validated and dropped (zeroized) here.
    async fn check_sec_contact(&self) -> Result<(), Refusal> {
        if !self.vault.is_unlocked() {
            self.events
                .set_health(SEC_EDGAR, ProviderHealthState::VaultLocked, None);
            return Err((VAULT_LOCKED, "the vault is locked"));
        }
        let pid = sec_edgar_id()?;
        match self
            .vault
            .get_secret_internal(&pid, SEC_USER_AGENT_KEY)
            .await
        {
            Ok(Some(contact)) => {
                if let Some(reason) = sec_contact_rejection(contact.expose_secret()) {
                    self.events
                        .set_health(SEC_EDGAR, ProviderHealthState::MissingCredential, None);
                    // The reason is a static, input-free phrase the desktop shows as is.
                    Err((INVALID_CREDENTIAL, reason))
                } else {
                    Ok(())
                }
            }
            Ok(None) => {
                self.events
                    .set_health(SEC_EDGAR, ProviderHealthState::MissingCredential, None);
                Err((MISSING_CREDENTIAL, "no SEC contact stored"))
            }
            Err(crate::error::HostError::VaultLocked) => {
                self.events
                    .set_health(SEC_EDGAR, ProviderHealthState::VaultLocked, None);
                Err((VAULT_LOCKED, "the vault is locked"))
            }
            Err(_) => Err((STORAGE, "vault read failed")),
        }
    }

    async fn record_fundamentals_job(&self, job: &FundamentalsJob, status: &str) {
        let Ok(provider_id) = ProviderId::new(source_of(job.market)) else {
            return;
        };
        let job = IngestionJob {
            job_id: job.job_id.clone(),
            provider_id,
            status: status.to_owned(),
            updated_at: self.clock.now(),
        };
        if self.state.put_ingestion_job(job).await.is_err() {
            tracing::error!(status, "ingestion_jobs bookkeeping write failed");
        }
    }

    async fn run_fundamentals(self: Arc<Self>, job: FundamentalsJob) {
        let mut shutdown = self.shutdown.clone();
        let ctx = Arc::new(JobContext {
            job_id: job.job_id.clone(),
            wire: JobWire::default(),
        });
        let outcome = tokio::select! {
            result = CURRENT_JOB.scope(Arc::clone(&ctx), self.execute_fundamentals(&job)) => result,
            _ = shutdown.wait_for(|stop| *stop) => Err(HOST_SHUTTING_DOWN),
        };
        self.finish_fundamentals(&job, outcome).await;
    }

    async fn execute_fundamentals(
        &self,
        job: &FundamentalsJob,
    ) -> Result<FundamentalsDone, &'static str> {
        let run = Arc::clone(&self.fundamentals.run);
        let _one = run.acquire_owned().await.map_err(|_| HOST_SHUTTING_DOWN)?;
        self.record_fundamentals_job(job, "running").await;
        match (job.market, &self.fundamentals.edgar, &self.fundamentals.cvm) {
            #[cfg(sentinel_has_global)]
            (Market::Us, Some(gateway), _) => edgar::run(self, gateway, job).await,
            #[cfg(sentinel_has_global)]
            (Market::B3, _, Some(gateway)) => cvm::run(self, gateway, job).await,
            _ => Err(UPSTREAM),
        }
    }

    async fn finish_fundamentals(
        &self,
        job: &FundamentalsJob,
        outcome: Result<FundamentalsDone, &'static str>,
    ) {
        let now = self.clock.now();
        let dataset = DATASET_FUNDAMENTALS.to_owned();
        let provider = source_of(job.market);
        let event = match &outcome {
            Ok(done) => {
                self.record_fundamentals_job(job, "completed").await;
                HostEvent::DataReady {
                    job_id: job.job_id.clone(),
                    provider_id: provider.to_owned(),
                    dataset,
                    partition_paths: done.partition_paths.clone(),
                    row_count: done.row_count,
                    completed_at: rfc3339(now),
                }
            }
            Err(code) => {
                self.record_fundamentals_job(job, &format!("failed:{code}"))
                    .await;
                tracing::warn!(job_code = *code, provider, "fundamentals job failed");
                HostEvent::JobFailed {
                    job_id: job.job_id.clone(),
                    provider_id: Some(provider.to_owned()),
                    dataset,
                    code: (*code).to_owned(),
                    observed_at: rfc3339(now),
                }
            }
        };
        {
            let mut table = self.fundamentals.table();
            let key = job.figi.as_str();
            table.active.remove(key);
            match &outcome {
                Ok(_) => {
                    table.ended_at.insert(key.to_owned(), now);
                    table.failures.remove(key);
                }
                Err(code) if is_failure_with_cooldown(code) => {
                    let until = now
                        .checked_add(ms(self.config.ohlcv_sync_cooldown_ms))
                        .unwrap_or(now);
                    table.failures.insert(key.to_owned(), (*code, until));
                }
                Err(code) if *code == UPSTREAM || *code == RATE_LIMITED => {
                    let until = now
                        .checked_add(ms(self.config.ohlcv_upstream_cooldown_ms))
                        .unwrap_or(now);
                    if *code == RATE_LIMITED {
                        table.rate_limited_until.insert(provider, until);
                    }
                    table.failures.insert(key.to_owned(), (*code, until));
                }
                Err(_) => {}
            }
        }
        // The terminal event goes out after the table update, so a request sent on
        // `DataReady` / `JobFailed` never joins this job.
        self.events.push(event);
    }
}

/// Why `contact` fails SEC's fair-access `User-Agent` policy (the connector's own rule), or
/// `None` when it passes. The reason is a static phrase that never echoes the input.
pub(crate) fn sec_contact_rejection(contact: &str) -> Option<&'static str> {
    #[cfg(sentinel_has_global)]
    {
        sentinel_providers::global::sec_edgar::sec_user_agent_rejection(contact)
    }
    #[cfg(not(sentinel_has_global))]
    {
        let _ = contact;
        Some("SEC filings are not available in this build")
    }
}
