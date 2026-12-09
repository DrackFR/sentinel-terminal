//! Application state managed by Tauri (SPEC-0006 §4.3).

use std::sync::Arc;

use sentinel_core::EntityResolver;
use sentinel_storage::{AnalyticalStore, StateStore, StorageConfig, StorageProfile, Vault};
use tokio::sync::{OnceCell, RwLock};

use crate::commands::personalbb::{CredentialSource, SystemCredentialSource};
use crate::datahub::DataHubBroker;
use crate::host::HostHandle;
use crate::ipc_error::IpcError;
use crate::windows::DetachedWindowsState;

/// Open storage engines.
#[derive(Clone)]
pub struct StorageHandles {
    pub analytical: AnalyticalStore,
    pub state: StateStore,
}

impl StorageHandles {
    /// Opens both stores under `config` (DuckDB + Parquet, SQLite WAL).
    ///
    /// # Errors
    ///
    /// The mapped storage failure (variant name only, details to `tracing`).
    pub async fn open(config: &StorageConfig) -> Result<Self, IpcError> {
        let analytical = AnalyticalStore::open(config).await?;
        let state = StateStore::open(config).await?;
        Ok(Self { analytical, state })
    }
}

/// Shared desktop state: the DataHub, storage, the (always locked in Wave 3) vault and the
/// optional entity resolver.
pub struct AppState {
    pub broker: DataHubBroker,
    pub storage: OnceCell<StorageHandles>,
    /// Never set by production code: the unlocked vault lives in the SPEC-0026 host
    /// (SPEC-0006 A4.1.4, gate `DESKTOP_NO_VAULT_OPEN_OK`). Tests may attach one.
    pub vault: RwLock<Option<Vault>>,
    /// Rosetta entity-resolution state (SPEC-0025 §4.5.1).
    pub identity: crate::commands::identity::IdentityState,
    /// Defaults to `Some(identity.index())`; stays `pub` as an injection seam (A1.5).
    pub entity_resolver: Option<Arc<dyn EntityResolver + Send + Sync>>,
    /// The host bridge (SPEC-0006 A4.1.4); `HostHandle::disabled()` until `setup` starts
    /// the supervisor.
    pub host: HostHandle,
    /// The storage profile, set once storage opened. Unset reads as dev for "Import from
    /// PersonalBB" (never the real keys).
    pub profile: std::sync::OnceLock<StorageProfile>,
    /// Read-only view of the OS credential store for "Import from PersonalBB" (an injection
    /// seam: tests never touch the real Credential Manager).
    pub personalbb: Arc<dyn CredentialSource>,
    /// Detached Launchpad windows registry (SPEC-0020 A8).
    pub windows: DetachedWindowsState,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new(DataHubBroker::default())
    }
}

impl AppState {
    /// State around `broker`, storage not open yet, vault locked, Rosetta identity index ready.
    #[must_use]
    pub fn new(broker: DataHubBroker) -> Self {
        let identity = crate::commands::identity::IdentityState::default();
        let entity_resolver = Some(identity.index());
        Self {
            broker,
            storage: OnceCell::new(),
            vault: RwLock::new(None),
            identity,
            entity_resolver,
            host: HostHandle::disabled(),
            profile: std::sync::OnceLock::new(),
            personalbb: Arc::new(SystemCredentialSource),
            windows: DetachedWindowsState::default(),
        }
    }

    /// Open storage, or [`IpcError::NotReady`] before `setup` finished opening it.
    ///
    /// # Errors
    ///
    /// [`IpcError::NotReady`] with component `storage`.
    pub fn storage(&self) -> Result<&StorageHandles, IpcError> {
        self.storage
            .get()
            .ok_or_else(|| IpcError::not_ready("storage"))
    }
}
