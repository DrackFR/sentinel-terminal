//! The desktop host bridge (SPEC-0006 Amendment A4.1 and A4.2).
//!
//! The desktop supervises the out-of-process composition host (`sentinel-host`, SPEC-0026)
//! and talks to it only over authenticated `SHP1` ([`client`]). [`HostHandle`] is the one
//! piece of shared state: the supervisor's view of the host (state, vault flag, provider
//! health from `Heartbeat` and `ProviderHealthChanged`), the live connection, and the
//! single-flight table of `request_ohlcv_sync` and `request_fundamentals_sync` (one entry
//! per dataset and FIGI) and of `request_macro_sync` (one entry per dataset and region).
//!
//! Rule S5: passphrases and API keys cross only as binary-secret frames built in a
//! zeroizing buffer; nothing here logs, formats or stores them.

pub mod client;
pub mod datahub_bridge;
pub mod endpoint;
pub mod identity;
pub mod policy;
pub mod scrub;
pub mod supervisor;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sentinel_core::shp1::{
    self, encode_binary_secret_frame, BinarySecretReq, ControlOp, EmptyDto, HeartbeatPayload,
    HostEvent, MacroSyncReq, ProviderHealthState, ProviderSetEnabledReq, QuotaResetProviderReq,
    ReadyMsg, SyncState, TriggerSyncReq, TriggerSyncResp, VaultDeleteSecretReq, VaultMetadataDto,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use zeroize::Zeroizing;

use crate::datahub::frame::FreshnessCodeDto;
use crate::ipc_error::IpcError;

pub use client::{CallError, Connection, PushSink};
pub use supervisor::Supervisor;

/// Timeout of a plain control call.
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(10);
/// Timeout of `vault.unlock` (the host derives the key with Argon2).
pub const UNLOCK_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `request_ohlcv_sync` waits for the job's terminal event.
pub const SYNC_WAIT: Duration = Duration::from_secs(60);
/// Terminal job outcomes remembered for a waiter that registers after the event.
const RECENT_OUTCOMES: usize = 256;

/// Supervisor state of the host (`HostStateDto`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum HostStateDto {
    Starting,
    Ready,
    Restarting,
    Faulted,
    Disabled,
}

/// Provider health as reported by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ProviderHealthDto {
    Healthy,
    Degraded,
    MissingCredential,
    VaultLocked,
    RateLimited,
    Offline,
}

impl From<ProviderHealthState> for ProviderHealthDto {
    fn from(s: ProviderHealthState) -> Self {
        match s {
            ProviderHealthState::Healthy => Self::Healthy,
            ProviderHealthState::Degraded => Self::Degraded,
            ProviderHealthState::MissingCredential => Self::MissingCredential,
            ProviderHealthState::VaultLocked => Self::VaultLocked,
            ProviderHealthState::RateLimited => Self::RateLimited,
            ProviderHealthState::Offline => Self::Offline,
        }
    }
}

/// One provider row of [`HostStatusDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatusDto {
    pub provider_id: String,
    pub state: ProviderHealthDto,
}

/// `host_status()` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusDto {
    pub state: HostStateDto,
    pub reason: Option<String>,
    pub vault_unlocked: bool,
    pub providers: Vec<ProviderStatusDto>,
    pub last_heartbeat_utc: Option<String>,
}

/// `request_ohlcv_sync` outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum OhlcvSyncStateDto {
    Completed,
    Fresh,
    Running,
}

/// `request_ohlcv_sync` result (SPEC-0006 A4.2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OhlcvSyncDto {
    pub state: OhlcvSyncStateDto,
    pub job_id: String,
    pub provider_id: Option<String>,
    pub rows_written: u32,
    pub completed_at_utc: Option<String>,
    pub freshness: FreshnessCodeDto,
}

/// `request_ohlcv_sync` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OhlcvSyncArgs {
    pub figi: String,
    pub ticker: String,
    /// The exchange token the user typed; `None` is refused before any host call.
    pub exchange: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub force: bool,
}

/// `request_fundamentals_sync` arguments (vertical slice 2). The answer is an
/// [`OhlcvSyncDto`]: the same job outcome shape for every dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FundamentalsSyncArgs {
    pub figi: String,
    pub ticker: String,
    /// The exchange token the user typed; `None` is refused before any host call.
    pub exchange: Option<String>,
    pub force: bool,
}

/// `request_macro_sync` arguments (vertical slice 3): a closed dataset
/// (`macro_series` | `econ_calendar`) and region (`BR` | `US`). The UI never sends series
/// ids: the host syncs the region's whole closed catalog. The answer is an
/// [`OhlcvSyncDto`], the job outcome shape shared by every dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MacroSyncArgs {
    pub dataset: String,
    pub region: String,
    pub force: bool,
}

/// One sync request on the wire: `provider.trigger_sync` or
/// `provider.trigger_macro_sync`.
#[derive(Debug, Clone)]
enum SyncRequest {
    Listing(TriggerSyncReq),
    Macro(MacroSyncReq),
}

impl SyncRequest {
    /// The single-flight key: `<dataset>:<figi>` or `<dataset>:<region>`.
    fn key(&self) -> String {
        match self {
            Self::Listing(req) => format!("{}:{}", req.dataset, req.figi),
            Self::Macro(req) => format!("{}:{}", req.dataset, req.region),
        }
    }
}

/// Commands from the handle to the supervisor task.
#[derive(Debug)]
pub enum SupervisorCmd {
    /// `host_restart()`: restart a running host, or reset the breaker and try one fresh spawn.
    Restart,
    /// App exit: `host.shutdown`, bounded; replies when done.
    Shutdown(oneshot::Sender<()>),
}

#[derive(Debug, Clone)]
enum JobOutcome {
    Ready {
        provider_id: String,
        rows: u64,
        completed_at: String,
    },
    Failed(String),
}

type SyncResult = Result<OhlcvSyncDto, IpcError>;

#[derive(Debug)]
struct Status {
    state: HostStateDto,
    reason: Option<String>,
    vault_unlocked: bool,
    providers: BTreeMap<String, ProviderHealthDto>,
    last_heartbeat_utc: Option<String>,
    last_heartbeat_at: Option<Instant>,
}

#[derive(Default)]
struct Jobs {
    waiters: HashMap<String, watch::Sender<Option<JobOutcome>>>,
    recent: VecDeque<(String, JobOutcome)>,
}

struct Inner {
    status: Mutex<Status>,
    conn: Mutex<Option<Connection>>,
    /// Incremented each time a connection is lost (job waiters fail `HOST_RESTARTED`).
    epoch: watch::Sender<u64>,
    jobs: Mutex<Jobs>,
    inflight: Mutex<HashMap<String, watch::Receiver<Option<SyncResult>>>>,
    control: Mutex<Option<mpsc::Sender<SupervisorCmd>>>,
    /// Runs once, after the first successful handshake (A4.2.4 identity port attach).
    on_first_ready: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Incremented by every successful attach (the live bridge replays its topics).
    generation: watch::Sender<u64>,
    /// Where pushed DataHub envelopes go (the broker's publisher, SPEC-0006 A4.5).
    datahub: Mutex<Option<Arc<dyn sentinel_core::DataHubSink>>>,
    /// Pushed envelopes refused by the conversion or the broker.
    datahub_refused: std::sync::atomic::AtomicU64,
}

/// Shared handle on the host bridge. Cheap to clone.
#[derive(Clone)]
pub struct HostHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for HostHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostHandle")
            .field("state", &self.status().state)
            .finish()
    }
}

impl Default for HostHandle {
    fn default() -> Self {
        Self::disabled()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Maps a call failure to the closed `IpcError::Host` code set (SPEC-0006 A4.1.4).
#[must_use]
pub fn map_call_error(error: CallError) -> IpcError {
    match error {
        CallError::Unavailable => IpcError::host("HOST_UNAVAILABLE"),
        CallError::Protocol => IpcError::host("HOST_PROTOCOL"),
        CallError::Timeout => IpcError::host("TIMEOUT"),
        CallError::Code(code) => map_host_code(&code),
        CallError::Rejected(reason) => IpcError::credential_rejected(&reason),
    }
}

/// Host codes passed through unchanged (SPEC-0006 A4.1.4).
const PASS_THROUGH: [&str; 24] = [
    "IDENTITY_UNVERIFIED",
    "IDENTITY_UNAVAILABLE",
    "NO_ROUTE",
    "MISSING_CREDENTIAL",
    "OPT_IN_REQUIRED",
    "BUSY",
    "UPSTREAM",
    "RATE_LIMITED",
    "PRODUCER_STAMP",
    "PRODUCER_DUPLICATE",
    "PRODUCER_BASIS",
    "PRODUCER_PARSE",
    "PROVIDER_PLAN_UNSUPPORTED",
    "IDENTITY_MISMATCH",
    "STORAGE",
    "CANCELLED",
    "HOST_SHUTTING_DOWN",
    "HOST_RESTARTED",
    "QUOTA_EXHAUSTED",
    "QUOTA_RESET_REFUSED",
    "FORCE_TOO_SOON",
    "FORBIDDEN_ROLE",
    "NOT_AVAILABLE",
    "TIMEOUT",
];

/// Maps one host error code.
#[must_use]
pub fn map_host_code(code: &str) -> IpcError {
    match code {
        shp1::VAULT_LOCKED => IpcError::VaultLocked,
        shp1::INVALID_ARGUMENT => IpcError::invalid_argument("host", "refused by the host"),
        c if PASS_THROUGH.contains(&c) => IpcError::host(c),
        _ => IpcError::host("HOST_PROTOCOL"),
    }
}

impl HostHandle {
    /// A handle with no host: every call answers `HOST_UNAVAILABLE`.
    #[must_use]
    pub fn disabled() -> Self {
        Self::with_state(HostStateDto::Disabled, Some("not_started"))
    }

    fn with_state(state: HostStateDto, reason: Option<&str>) -> Self {
        let (epoch, _) = watch::channel(0);
        let (generation, _) = watch::channel(0);
        Self {
            inner: Arc::new(Inner {
                status: Mutex::new(Status {
                    state,
                    reason: reason.map(str::to_owned),
                    vault_unlocked: false,
                    providers: BTreeMap::new(),
                    last_heartbeat_utc: None,
                    last_heartbeat_at: None,
                }),
                conn: Mutex::new(None),
                epoch,
                jobs: Mutex::new(Jobs::default()),
                inflight: Mutex::new(HashMap::new()),
                control: Mutex::new(None),
                on_first_ready: Mutex::new(None),
                generation,
                datahub: Mutex::new(None),
                datahub_refused: std::sync::atomic::AtomicU64::new(0),
            }),
        }
    }

    /// Current status.
    #[must_use]
    pub fn status(&self) -> HostStatusDto {
        let s = lock(&self.inner.status);
        HostStatusDto {
            state: s.state,
            reason: s.reason.clone(),
            vault_unlocked: s.vault_unlocked,
            providers: s
                .providers
                .iter()
                .map(|(id, st)| ProviderStatusDto {
                    provider_id: id.clone(),
                    state: *st,
                })
                .collect(),
            last_heartbeat_utc: s.last_heartbeat_utc.clone(),
        }
    }

    /// Sets the supervisor state and reason (a stable code, never vendor text).
    pub fn set_state(&self, state: HostStateDto, reason: Option<&str>) {
        let mut s = lock(&self.inner.status);
        s.state = state;
        s.reason = reason.map(str::to_owned);
        if state != HostStateDto::Ready {
            s.vault_unlocked = false;
        }
    }

    /// Instant of the last heartbeat (or of the handshake).
    #[must_use]
    pub fn last_heartbeat_at(&self) -> Option<Instant> {
        lock(&self.inner.status).last_heartbeat_at
    }

    pub(crate) fn set_control(&self, tx: mpsc::Sender<SupervisorCmd>) {
        *lock(&self.inner.control) = Some(tx);
    }

    /// Attaches an authenticated connection (the supervisor, or a test's fake host).
    pub fn attach(&self, conn: Connection, ready: &ReadyMsg) {
        {
            let mut s = lock(&self.inner.status);
            s.state = HostStateDto::Ready;
            s.reason = None;
            s.vault_unlocked = ready.vault_unlocked;
            s.last_heartbeat_at = Some(Instant::now());
        }
        *lock(&self.inner.conn) = Some(conn);
        self.inner.generation.send_modify(|g| *g = g.wrapping_add(1));
        let hook = lock(&self.inner.on_first_ready).take();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Watches the connection generation: it changes on every successful attach, so a
    /// subscriber knows the host (re)connected and must replay its topic demand.
    #[must_use]
    pub fn generation(&self) -> watch::Receiver<u64> {
        self.inner.generation.subscribe()
    }

    /// Routes host-pushed DataHub envelopes into `sink` (the broker publisher).
    pub fn set_datahub_sink(&self, sink: Arc<dyn sentinel_core::DataHubSink>) {
        *lock(&self.inner.datahub) = Some(sink);
    }

    /// Pushed envelopes refused so far (diagnostics and tests).
    #[must_use]
    pub fn datahub_refused(&self) -> u64 {
        self.inner
            .datahub_refused
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Registers `hook` to run once, after the first successful handshake.
    pub fn set_on_first_ready(&self, hook: Box<dyn FnOnce() + Send>) {
        *lock(&self.inner.on_first_ready) = Some(hook);
    }

    /// Drops the connection: every job waiter fails with `HOST_RESTARTED`, the vault is
    /// considered locked (nothing caches the passphrase).
    pub fn detach(&self) {
        let had = lock(&self.inner.conn).take().is_some();
        {
            let mut s = lock(&self.inner.status);
            s.vault_unlocked = false;
            s.providers.clear();
        }
        if had {
            self.inner.epoch.send_modify(|e| *e = e.wrapping_add(1));
        }
    }

    /// A push sink feeding this handle.
    #[must_use]
    pub fn push_sink(&self) -> Arc<dyn PushSink> {
        Arc::new(self.clone())
    }

    fn conn(&self) -> Result<Connection, IpcError> {
        lock(&self.inner.conn)
            .clone()
            .filter(|c| !c.is_closed())
            .ok_or_else(|| IpcError::host("HOST_UNAVAILABLE"))
    }

    /// Sends a JSON control op.
    ///
    /// # Errors
    ///
    /// `IpcError::Host` (`HOST_UNAVAILABLE`, `HOST_PROTOCOL`, `TIMEOUT` or a host code),
    /// `VaultLocked`, `InvalidArgument`.
    pub async fn call<Req: Serialize, Resp: serde::de::DeserializeOwned>(
        &self,
        op: ControlOp,
        payload: &Req,
    ) -> Result<Resp, IpcError> {
        self.conn()?
            .call(op, payload, CONTROL_TIMEOUT)
            .await
            .map_err(map_call_error)
    }

    /// `vault.unlock` with a passphrase (binary-secret sub-op 1). The passphrase is moved
    /// into a zeroizing buffer by the caller and never logged.
    ///
    /// # Errors
    ///
    /// See [`Self::call`]; `InvalidArgument` for an empty passphrase.
    pub async fn vault_unlock(&self, passphrase: Zeroizing<String>) -> Result<(), IpcError> {
        if passphrase.is_empty() {
            return Err(IpcError::invalid_argument("passphrase", "empty"));
        }
        let conn = self.conn()?;
        conn.call_secret(
            |id| {
                encode_binary_secret_frame(
                    id,
                    &BinarySecretReq::UnlockPassphrase {
                        passphrase: passphrase.as_str(),
                    },
                )
                .ok()
            },
            UNLOCK_TIMEOUT,
        )
        .await
        .map_err(map_call_error)?;
        lock(&self.inner.status).vault_unlocked = true;
        Ok(())
    }

    /// `vault.lock`.
    ///
    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn vault_lock(&self) -> Result<(), IpcError> {
        let _: EmptyDto = self.call(ControlOp::VaultLock, &EmptyDto {}).await?;
        lock(&self.inner.status).vault_unlocked = false;
        Ok(())
    }

    /// `vault.put_secret` (binary-secret sub-op 3).
    ///
    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn put_secret(
        &self,
        provider_id: &str,
        key_name: &str,
        secret: Zeroizing<String>,
    ) -> Result<(), IpcError> {
        let conn = self.conn()?;
        conn.call_secret(
            |id| {
                encode_binary_secret_frame(
                    id,
                    &BinarySecretReq::PutSecret {
                        provider_id,
                        key_name,
                        secret: secret.as_bytes(),
                    },
                )
                .ok()
            },
            CONTROL_TIMEOUT,
        )
        .await
        .map_err(map_call_error)
    }

    /// `vault.delete_secret`.
    ///
    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn delete_secret(&self, provider_id: &str, key_name: &str) -> Result<(), IpcError> {
        let _: EmptyDto = self
            .call(
                ControlOp::VaultDeleteSecret,
                &VaultDeleteSecretReq {
                    provider_id: provider_id.to_owned(),
                    key_name: key_name.to_owned(),
                },
            )
            .await?;
        Ok(())
    }

    /// `vault.list_metadata`.
    ///
    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn list_metadata(&self) -> Result<Vec<VaultMetadataDto>, IpcError> {
        self.call(ControlOp::VaultListMetadata, &EmptyDto {}).await
    }

    /// `provider.set_enabled`.
    ///
    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn set_provider_enabled(
        &self,
        provider_id: &str,
        enabled: bool,
    ) -> Result<(), IpcError> {
        let _: EmptyDto = self
            .call(
                ControlOp::ProviderSetEnabled,
                &ProviderSetEnabledReq {
                    provider_id: provider_id.to_owned(),
                    enabled,
                },
            )
            .await?;
        Ok(())
    }

    /// `quota.reset_provider`.
    ///
    /// # Errors
    ///
    /// See [`Self::call`].
    pub async fn reset_quota(&self, provider_id: &str) -> Result<(), IpcError> {
        let _: EmptyDto = self
            .call(
                ControlOp::QuotaResetProvider,
                &QuotaResetProviderReq {
                    provider_id: provider_id.to_owned(),
                },
            )
            .await?;
        Ok(())
    }

    /// `host_restart()`: stops a running host gracefully and spawns it again (e.g. after a
    /// settings change), or resets the breaker and spawns once when it is faulted.
    ///
    /// # Errors
    ///
    /// `HOST_UNAVAILABLE` when no supervisor runs (storage not ready, binary missing).
    pub async fn restart(&self) -> Result<(), IpcError> {
        let tx = lock(&self.inner.control).clone();
        match tx {
            Some(tx) => tx
                .send(SupervisorCmd::Restart)
                .await
                .map_err(|_| IpcError::host("HOST_UNAVAILABLE")),
            None => Err(IpcError::host("HOST_UNAVAILABLE")),
        }
    }

    /// App exit: asks the supervisor to shut the host down and waits at most `bound`.
    pub async fn shutdown(&self, bound: Duration) {
        let tx = lock(&self.inner.control).clone();
        let Some(tx) = tx else { return };
        let (done_tx, done_rx) = oneshot::channel();
        let _ = tokio::time::timeout(bound, async {
            if tx.send(SupervisorCmd::Shutdown(done_tx)).await.is_ok() {
                let _ = done_rx.await;
            }
        })
        .await;
    }

    // ------------------------------- A4.2 sync bridge ---------------------------------

    /// `request_ohlcv_sync` (SPEC-0006 A4.2.1): validates, then shares one
    /// `provider.trigger_sync` per FIGI among concurrent callers.
    ///
    /// # Errors
    ///
    /// `InvalidArgument` (before any host call), `IpcError::Host` codes, `VaultLocked`.
    pub async fn request_ohlcv_sync(&self, args: OhlcvSyncArgs) -> SyncResult {
        let Some(exchange) = args.exchange.clone() else {
            return Err(IpcError::invalid_argument(
                "exchange",
                "a qualified symbol is required",
            ));
        };
        let req = TriggerSyncReq {
            dataset: shp1::DATASET_OHLCV_DAILY.to_owned(),
            figi: args.figi.clone(),
            ticker: args.ticker.clone(),
            exchange,
            start: args.start_date.clone(),
            end: args.end_date.clone(),
            force: args.force,
        };
        if req.validate().is_err() {
            return Err(IpcError::invalid_argument(
                "args",
                "figi, ticker, exchange or dates malformed",
            ));
        }
        self.single_flight(SyncRequest::Listing(req)).await
    }

    /// `request_fundamentals_sync` (vertical slice 2): the `fundamentals` dataset of
    /// `provider.trigger_sync` for one listing, then a wait for the job, as
    /// [`Self::request_ohlcv_sync`]. The facts are read afterwards through
    /// `fetch_dataset_arrow`; they never cross this call.
    ///
    /// # Errors
    ///
    /// `InvalidArgument` (before any host call), `IpcError::Host` codes (`MISSING_CREDENTIAL`
    /// when no SEC contact is stored), `VaultLocked`.
    pub async fn request_fundamentals_sync(&self, args: FundamentalsSyncArgs) -> SyncResult {
        let Some(exchange) = args.exchange.clone() else {
            return Err(IpcError::invalid_argument(
                "exchange",
                "a qualified symbol is required",
            ));
        };
        let req = TriggerSyncReq {
            dataset: shp1::DATASET_FUNDAMENTALS.to_owned(),
            figi: args.figi.clone(),
            ticker: args.ticker.clone(),
            exchange,
            start: None,
            end: None,
            force: args.force,
        };
        if req.validate().is_err() {
            return Err(IpcError::invalid_argument(
                "args",
                "figi, ticker or exchange malformed",
            ));
        }
        self.single_flight(SyncRequest::Listing(req)).await
    }

    /// `request_macro_sync` (vertical slice 3): `provider.trigger_macro_sync` for one
    /// closed dataset and region, then a wait for the job, as [`Self::request_ohlcv_sync`].
    /// The rows are read afterwards through the `fetch_macro_*` / `fetch_econ_calendar`
    /// Arrow commands; they never cross this call.
    ///
    /// # Errors
    ///
    /// `InvalidArgument` (before any host call) for a dataset or region outside the
    /// closed sets; `IpcError::Host` codes (`NO_ROUTE` for `US` until the FRED branch).
    pub async fn request_macro_sync(&self, args: MacroSyncArgs) -> SyncResult {
        let req = MacroSyncReq {
            dataset: args.dataset,
            region: args.region,
            force: args.force,
        };
        if req.validate().is_err() {
            return Err(IpcError::invalid_argument(
                "args",
                "dataset must be macro_series or econ_calendar, region BR or US",
            ));
        }
        self.single_flight(SyncRequest::Macro(req)).await
    }

    /// Shares one sync request per single-flight key (dataset and FIGI, or dataset and
    /// region) among concurrent callers.
    async fn single_flight(&self, req: SyncRequest) -> SyncResult {
        let key = req.key();
        let (leader, mut rx) = {
            let mut inflight = lock(&self.inner.inflight);
            if let Some(rx) = inflight.get(&key) {
                (None, rx.clone())
            } else {
                let (tx, rx) = watch::channel(None);
                inflight.insert(key.clone(), rx.clone());
                (Some(tx), rx)
            }
        };
        if let Some(tx) = leader {
            // Removes the entry even if this future is dropped mid-way, so a cancelled
            // leader never leaves a dead entry that later callers would join.
            let _guard = InflightGuard { handle: self, key };
            let result = self.run_sync(req).await;
            let _ = tx.send(Some(result.clone()));
            return result;
        }
        let joined = match rx.wait_for(Option::is_some).await {
            Ok(value) => value
                .clone()
                .unwrap_or_else(|| Err(IpcError::host("HOST_PROTOCOL"))),
            Err(_) => Err(IpcError::host("HOST_RESTARTED")),
        };
        joined
    }

    async fn run_sync(&self, req: SyncRequest) -> SyncResult {
        let conn = self.conn()?;
        // Subscribe to the epoch before the request so a loss is never missed.
        let mut epoch = self.inner.epoch.subscribe();
        let resp: TriggerSyncResp = match &req {
            SyncRequest::Listing(req) => {
                conn.call(ControlOp::ProviderTriggerSync, req, CONTROL_TIMEOUT)
                    .await
            }
            SyncRequest::Macro(req) => {
                conn.call(ControlOp::ProviderTriggerMacroSync, req, CONTROL_TIMEOUT)
                    .await
            }
        }
        .map_err(map_call_error)?;
        if resp.validate().is_err() {
            return Err(IpcError::host("HOST_PROTOCOL"));
        }
        if resp.state == SyncState::Fresh {
            return Ok(OhlcvSyncDto {
                state: OhlcvSyncStateDto::Fresh,
                job_id: String::new(),
                provider_id: None,
                rows_written: 0,
                completed_at_utc: None,
                freshness: FreshnessCodeDto::Eod,
            });
        }
        let job_id = resp.job_id;
        let mut job_rx = self.job_receiver(&job_id);
        let wait = async {
            tokio::select! {
                r = job_rx.wait_for(Option::is_some) => match r {
                    Ok(v) => v.clone(),
                    Err(_) => None,
                },
                _ = epoch.changed() => None,
            }
        };
        let outcome = tokio::time::timeout(SYNC_WAIT, wait).await;
        self.drop_job_waiter(&job_id);
        match outcome {
            Err(_) => Ok(OhlcvSyncDto {
                state: OhlcvSyncStateDto::Running,
                job_id,
                provider_id: None,
                rows_written: 0,
                completed_at_utc: None,
                freshness: FreshnessCodeDto::Eod,
            }),
            Ok(None) => Err(IpcError::host("HOST_RESTARTED")),
            Ok(Some(JobOutcome::Failed(code))) => Err(map_host_code(&code)),
            Ok(Some(JobOutcome::Ready {
                provider_id,
                rows,
                completed_at,
            })) => Ok(OhlcvSyncDto {
                state: OhlcvSyncStateDto::Completed,
                job_id,
                provider_id: Some(provider_id),
                rows_written: u32::try_from(rows).unwrap_or(u32::MAX),
                completed_at_utc: Some(completed_at),
                freshness: FreshnessCodeDto::Eod,
            }),
        }
    }

    fn job_receiver(&self, job_id: &str) -> watch::Receiver<Option<JobOutcome>> {
        let mut jobs = lock(&self.inner.jobs);
        let recent = jobs
            .recent
            .iter()
            .find(|(id, _)| id == job_id)
            .map(|(_, o)| o.clone());
        if let Some(tx) = jobs.waiters.get(job_id) {
            return tx.subscribe();
        }
        let (tx, rx) = watch::channel(recent);
        jobs.waiters.insert(job_id.to_owned(), tx);
        rx
    }

    fn drop_job_waiter(&self, job_id: &str) {
        let mut jobs = lock(&self.inner.jobs);
        if jobs
            .waiters
            .get(job_id)
            .is_some_and(|tx| tx.receiver_count() <= 1)
        {
            jobs.waiters.remove(job_id);
        }
    }

    fn finish_job(&self, job_id: String, outcome: JobOutcome) {
        let mut jobs = lock(&self.inner.jobs);
        if let Some(tx) = jobs.waiters.get(&job_id) {
            let _ = tx.send(Some(outcome.clone()));
        }
        jobs.recent.push_back((job_id, outcome));
        while jobs.recent.len() > RECENT_OUTCOMES {
            jobs.recent.pop_front();
        }
    }
}

struct InflightGuard<'a> {
    handle: &'a HostHandle,
    key: String,
}

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        lock(&self.handle.inner.inflight).remove(&self.key);
    }
}

impl PushSink for HostHandle {
    fn heartbeat(&self, hb: HeartbeatPayload) {
        let mut s = lock(&self.inner.status);
        s.vault_unlocked = hb.vault_unlocked;
        s.providers = hb
            .provider_states
            .into_iter()
            .map(|(id, st)| (id, ProviderHealthDto::from(st)))
            .collect();
        s.last_heartbeat_utc = Some(hb.sent_at);
        s.last_heartbeat_at = Some(Instant::now());
    }

    fn host_event(&self, event: HostEvent) {
        match event {
            HostEvent::ProviderHealthChanged {
                provider_id, state, ..
            } => {
                lock(&self.inner.status)
                    .providers
                    .insert(provider_id, state.into());
            }
            HostEvent::VaultStateChanged { unlocked, .. } => {
                lock(&self.inner.status).vault_unlocked = unlocked;
            }
            HostEvent::DataReady {
                job_id,
                provider_id,
                row_count,
                completed_at,
                ..
            } => self.finish_job(
                job_id,
                JobOutcome::Ready {
                    provider_id,
                    rows: row_count,
                    completed_at,
                },
            ),
            HostEvent::JobFailed { job_id, code, .. } => {
                self.finish_job(job_id, JobOutcome::Failed(code));
            }
            HostEvent::RosettaDeltaAvailable { .. } => {}
        }
    }

    fn datahub_envelope(&self, dto: shp1::DataHubEnvelopeDto) {
        let sink = lock(&self.inner.datahub).clone();
        let published = sentinel_core::MarketTickEnvelope::try_from(&dto)
            .map_err(|_| "convert")
            .and_then(|env| match &sink {
                Some(sink) => sink.try_publish(env).map_err(|_| "publish"),
                None => Err("no_sink"),
            });
        if let Err(stage) = published {
            let total = self
                .inner
                .datahub_refused
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                .saturating_add(1);
            tracing::debug!(target: "sentinel::host", stage, total, "host envelope refused");
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_rejected_credential_carries_only_the_bounded_reason() {
        assert_eq!(
            map_call_error(CallError::Rejected("contact email is a placeholder".into())),
            IpcError::CredentialRejected {
                reason: "contact email is a placeholder".into()
            }
        );
        let IpcError::CredentialRejected { reason } = map_call_error(CallError::Rejected(format!(
            "bad\n\u{7f}\u{e9}{}",
            "x".repeat(500)
        ))) else {
            unreachable!("a Rejected call maps to CredentialRejected");
        };
        assert_eq!(reason.len(), 120);
        assert!(reason.chars().all(|c| (' '..='~').contains(&c)));
        let json = serde_json::to_value(IpcError::credential_rejected(
            "must include a contact email",
        ))
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "kind": "credential_rejected", "detail": { "reason": "must include a contact email" } })
        );
    }

    #[test]
    fn host_codes_map_to_the_closed_set() {
        assert_eq!(map_host_code("VAULT_LOCKED"), IpcError::VaultLocked);
        assert!(matches!(
            map_host_code("INVALID_ARGUMENT"),
            IpcError::InvalidArgument { .. }
        ));
        assert_eq!(map_host_code("UPSTREAM"), IpcError::host("UPSTREAM"));
        assert_eq!(
            map_host_code("QUOTA_RESET_REFUSED"),
            IpcError::host("QUOTA_RESET_REFUSED")
        );
        assert_eq!(
            map_host_code("https://x?token=abc"),
            IpcError::host("HOST_PROTOCOL")
        );
    }

    #[tokio::test]
    async fn a_disabled_handle_answers_host_unavailable() {
        let h = HostHandle::disabled();
        assert_eq!(h.status().state, HostStateDto::Disabled);
        assert_eq!(
            h.list_metadata().await,
            Err(IpcError::host("HOST_UNAVAILABLE"))
        );
        assert_eq!(
            h.vault_unlock(Zeroizing::new("x".to_owned())).await,
            Err(IpcError::host("HOST_UNAVAILABLE"))
        );
    }

    #[tokio::test]
    async fn a_missing_exchange_is_refused_before_any_host_call() {
        let h = HostHandle::disabled();
        let r = h
            .request_ohlcv_sync(OhlcvSyncArgs {
                figi: "BBG000BLNNH6".into(),
                ticker: "PETR4".into(),
                exchange: None,
                start_date: None,
                end_date: None,
                force: false,
            })
            .await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "exchange"));
        let r = h
            .request_fundamentals_sync(FundamentalsSyncArgs {
                figi: "BBG000B9XRY4".into(),
                ticker: "AAPL".into(),
                exchange: None,
                force: false,
            })
            .await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "exchange"));
        let r = h
            .request_fundamentals_sync(FundamentalsSyncArgs {
                figi: "AAPL".into(),
                ticker: "AAPL".into(),
                exchange: Some("US".into()),
                force: false,
            })
            .await;
        assert!(matches!(r, Err(IpcError::InvalidArgument { field, .. }) if field == "args"));
    }
}

/// Test seam for `tests/host_supervisor.rs` (SPEC-0006 A4.1.3). Compiled only with the
/// `test-support` feature, which release builds never enable.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    /// A supervisor of `program` instead of the `current_exe` sibling.
    #[must_use]
    pub fn supervisor_for(program: std::path::PathBuf) -> super::Supervisor {
        super::Supervisor::with_program(program)
    }
}
