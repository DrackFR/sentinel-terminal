//! `provider.trigger_macro_sync` (vertical slice 3, brief §2; SPEC-0026 §0.5.3 note):
//! sync one closed macro dataset (`macro_series` | `econ_calendar`) for one region, the
//! region's whole closed catalog in one job, written through the host's single
//! `ParquetWriter`.
//!
//! Request order (every refusal is a synchronous `Error` reply, never a `JobFailed`):
//! role (dispatch) → validation (`INVALID_ARGUMENT`) → route (BR: BCB + IBGE, keyless;
//! US: `NO_ROUTE` until the FRED branch, brief PR4) → single flight per (dataset, region)
//! (`Joined`) → freshness cooldown per (dataset, region) after a completed job
//! (`macro_series_cooldown_ms`, 6 h; `macro_calendar_cooldown_ms`, 24 h; `Fresh` with an
//! empty job id; `force` bypasses only this cooldown). Jobs run one at a time host-wide.
//!
//! Rule D3 and the fold: [`fold`]; the jobs: [`series`] and [`calendar`].

pub(crate) mod calendar;
pub(crate) mod fold;
pub(crate) mod series;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::macro_catalog::MacroRegion;
use sentinel_core::shp1::{
    HostEvent, MacroSyncDataset, MacroSyncReq, SyncState, TriggerSyncResp, HOST_SHUTTING_DOWN,
    INVALID_ARGUMENT, NO_ROUTE, STORAGE,
};
use sentinel_core::ProviderId;
use sentinel_providers::HttpGateway;
use sentinel_storage::state::IngestionJob;
use tokio::sync::Semaphore;

use super::jobs::{ms, random_job_id, Ingest, Refusal};
use super::metered::{JobContext, JobWire, CURRENT_JOB};
use crate::clock::rfc3339;

/// IANA zone of BCB and IBGE publications.
pub(crate) const SAO_PAULO: &str = "America/Sao_Paulo";

/// The `provider_id` of a BR series job's events (it reads BCB and IBGE).
pub const BR_SERIES_PROVIDERS: &str = "bcb+ibge";

/// The keyless BR gateways (BCB SGS/Olinda, IBGE SIDRA/calendar), built at boot on the
/// host transport with each provider's registry limiter, breaker and fetch gate.
#[derive(Clone)]
pub(crate) struct BrGateways {
    pub(crate) bcb: Arc<HttpGateway>,
    pub(crate) ibge: Arc<HttpGateway>,
}

/// A completed macro job.
#[derive(Debug, Default)]
pub(crate) struct MacroDone {
    pub(crate) partition_paths: Vec<String>,
    pub(crate) row_count: u64,
}

type Key = (MacroSyncDataset, MacroRegion);

#[derive(Debug, Default)]
struct Table {
    /// Running or queued job per (dataset, region).
    active: HashMap<Key, String>,
    /// When the last completed job of a (dataset, region) ended.
    ended_at: HashMap<Key, Timestamp>,
}

/// The macro gateways and job table, owned by [`Ingest`].
pub(crate) struct MacroState {
    br: Option<BrGateways>,
    table: Mutex<Table>,
    /// One macro job host-wide.
    run: Arc<Semaphore>,
}

impl MacroState {
    pub(crate) fn new(br: Option<BrGateways>) -> Self {
        Self {
            br,
            table: Mutex::new(Table::default()),
            run: Arc::new(Semaphore::new(1)),
        }
    }

    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One macro job.
#[derive(Debug, Clone)]
struct MacroJob {
    job_id: String,
    dataset: MacroSyncDataset,
    region: MacroRegion,
}

impl MacroJob {
    /// The provider id of the job's events and bookkeeping row.
    fn provider(&self) -> &'static str {
        match self.dataset {
            MacroSyncDataset::MacroSeries => BR_SERIES_PROVIDERS,
            MacroSyncDataset::EconCalendar => "ibge",
        }
    }

    /// The `ingestion_jobs` provider (a valid `ProviderId`).
    fn bookkeeping_provider(&self) -> &'static str {
        match self.dataset {
            MacroSyncDataset::MacroSeries => "bcb",
            MacroSyncDataset::EconCalendar => "ibge",
        }
    }
}

/// The civil date of `now` in São Paulo.
pub(crate) fn sao_paulo_today(now: Timestamp) -> Result<Date, &'static str> {
    now.in_tz(SAO_PAULO).map(|z| z.date()).map_err(|_| STORAGE)
}

/// A written file's path relative to the Parquet root, with `/` separators.
pub(crate) fn relative(ingest: &Ingest, path: &std::path::Path) -> String {
    path.strip_prefix(&ingest.parquet_root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

impl Ingest {
    /// Handles `provider.trigger_macro_sync` (role already checked by dispatch).
    ///
    /// # Errors
    /// A [`Refusal`]: reply code and redacted message.
    pub(crate) async fn trigger_macro_sync(
        self: &Arc<Self>,
        req: MacroSyncReq,
    ) -> Result<TriggerSyncResp, Refusal> {
        let requested_at = self.clock.now();
        if *self.shutdown.borrow() {
            return Err((HOST_SHUTTING_DOWN, "the host is shutting down"));
        }
        let (dataset, region) = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "invalid trigger_macro_sync request"))?;
        if region != MacroRegion::Br {
            return Err((NO_ROUTE, "no macro source for this region in this build"));
        }
        if self.macros.br.is_none() {
            return Err((NO_ROUTE, "the BR macro sources are not available"));
        }
        let cooldown = match dataset {
            MacroSyncDataset::MacroSeries => self.config.macro_series_cooldown_ms,
            MacroSyncDataset::EconCalendar => self.config.macro_calendar_cooldown_ms,
        };
        let job_id = random_job_id()?;
        enum Placed {
            Start,
            Joined(String),
            Fresh,
        }
        let placed = {
            let mut table = self.macros.table();
            let key = (dataset, region);
            if let Some(active) = table.active.get(&key) {
                Placed::Joined(active.clone())
            } else if !req.force
                && table.ended_at.get(&key).is_some_and(|ended| {
                    requested_at < ended.checked_add(ms(cooldown)).unwrap_or(*ended)
                })
            {
                Placed::Fresh
            } else {
                table.active.insert(key, job_id.clone());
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
                let job = MacroJob {
                    job_id: job_id.clone(),
                    dataset,
                    region,
                };
                self.record_macro_job(&job, "queued").await;
                let this = Arc::clone(self);
                self.track(tokio::spawn(async move { this.run_macro(job).await }));
                Ok(TriggerSyncResp {
                    job_id,
                    state: SyncState::Accepted,
                })
            }
        }
    }

    async fn record_macro_job(&self, job: &MacroJob, status: &str) {
        let Ok(provider_id) = ProviderId::new(job.bookkeeping_provider()) else {
            return;
        };
        let row = IngestionJob {
            job_id: job.job_id.clone(),
            provider_id,
            status: status.to_owned(),
            updated_at: self.clock.now(),
        };
        if self.state.put_ingestion_job(row).await.is_err() {
            tracing::error!(status, "ingestion_jobs bookkeeping write failed");
        }
    }

    async fn run_macro(self: Arc<Self>, job: MacroJob) {
        let mut shutdown = self.shutdown.clone();
        let ctx = Arc::new(JobContext {
            job_id: job.job_id.clone(),
            wire: JobWire::default(),
        });
        let started = std::time::Instant::now();
        let outcome = tokio::select! {
            result = CURRENT_JOB.scope(Arc::clone(&ctx), self.execute_macro(&job)) => result,
            _ = shutdown.wait_for(|stop| *stop) => Err(HOST_SHUTTING_DOWN),
        };
        self.finish_macro(&job, outcome, started.elapsed()).await;
    }

    async fn execute_macro(&self, job: &MacroJob) -> Result<MacroDone, &'static str> {
        let run = Arc::clone(&self.macros.run);
        let _one = run.acquire_owned().await.map_err(|_| HOST_SHUTTING_DOWN)?;
        self.record_macro_job(job, "running").await;
        let gateways = self.macros.br.as_ref().ok_or(NO_ROUTE)?;
        match (job.dataset, job.region) {
            (MacroSyncDataset::MacroSeries, MacroRegion::Br) => {
                series::run_br(self, gateways).await
            }
            (MacroSyncDataset::EconCalendar, MacroRegion::Br) => {
                calendar::run_br(self, gateways).await
            }
            _ => Err(NO_ROUTE),
        }
    }

    async fn finish_macro(
        &self,
        job: &MacroJob,
        outcome: Result<MacroDone, &'static str>,
        elapsed: std::time::Duration,
    ) {
        let now = self.clock.now();
        let dataset = job.dataset.as_str().to_owned();
        let event = match &outcome {
            Ok(done) => {
                self.record_macro_job(job, "completed").await;
                tracing::info!(
                    dataset = job.dataset.as_str(),
                    region = job.region.as_str(),
                    rows = done.row_count,
                    files = done.partition_paths.len(),
                    elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                    "macro job completed"
                );
                HostEvent::DataReady {
                    job_id: job.job_id.clone(),
                    provider_id: job.provider().to_owned(),
                    dataset,
                    partition_paths: done.partition_paths.clone(),
                    row_count: done.row_count,
                    completed_at: rfc3339(now),
                }
            }
            Err(code) => {
                self.record_macro_job(job, &format!("failed:{code}")).await;
                tracing::warn!(
                    job_code = *code,
                    dataset = job.dataset.as_str(),
                    region = job.region.as_str(),
                    "macro job failed"
                );
                HostEvent::JobFailed {
                    job_id: job.job_id.clone(),
                    provider_id: Some(job.provider().to_owned()),
                    dataset,
                    code: (*code).to_owned(),
                    observed_at: rfc3339(now),
                }
            }
        };
        {
            let mut table = self.macros.table();
            let key = (job.dataset, job.region);
            table.active.remove(&key);
            if outcome.is_ok() {
                table.ended_at.insert(key, now);
            }
        }
        // The terminal event goes out after the table update, so a request sent on
        // `DataReady` / `JobFailed` never joins this job.
        self.events.push(event);
    }
}
