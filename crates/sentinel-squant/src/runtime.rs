//! Host-wide SQuant runtime configuration shared by every worker pool.
//!
//! `WorkerPool::new` uses the process-wide runtime installed once at boot with
//! [`SQuantRuntime::install_global`]; `WorkerPool::with_runtime` takes an explicit one (tests,
//! embedding). All pools sharing a runtime obey its host-wide worker cap.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use tokio::sync::{Notify, Semaphore};

use crate::scratch::ScratchStore;
use crate::SQuantError;

/// Default host-wide cap on live worker processes across all pools.
pub const DEFAULT_HOST_WORKER_CAP: usize = 6;
/// Default scratch quota per project (§4.10).
pub const DEFAULT_SCRATCH_QUOTA_MB: u64 = 2_048;

/// Paths and host-wide limits of the SQuant runtime.
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// Root holding `envs/` (see `UvProvisioner`).
    pub squant_home: PathBuf,
    /// Every `JobSpec::project_root` must canonicalize inside this directory.
    pub projects_root: PathBuf,
    /// Production DuckDB file, opened read-only by workers (`SENTINEL_READONLY_DUCKDB`).
    pub readonly_duckdb: Option<PathBuf>,
    /// Immutable Parquet root (`SENTINEL_PARQUET_ROOT`).
    pub parquet_root: Option<PathBuf>,
    /// `squant_scratch` root: `<scratch_root>/<project_id | _session>/`.
    pub scratch_root: PathBuf,
    /// Scratch quota per project in MB.
    pub scratch_quota_mb: u64,
    /// Host-wide cap on live workers across every pool.
    pub host_worker_cap: usize,
}

impl RuntimeConfig {
    /// Defaults: scratch under `<squant_home>/squant_scratch`, 2,048 MB quota, cap 6.
    #[must_use]
    pub fn new(squant_home: PathBuf, projects_root: PathBuf) -> Self {
        Self {
            scratch_root: squant_home.join("squant_scratch"),
            squant_home,
            projects_root,
            readonly_duckdb: None,
            parquet_root: None,
            scratch_quota_mb: DEFAULT_SCRATCH_QUOTA_MB,
            host_worker_cap: DEFAULT_HOST_WORKER_CAP,
        }
    }
}

/// The two roots every sandbox's path lists are computed from (SPEC-0009 §4.8 A2-r2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRoots {
    /// `<squant_home>`.
    pub squant_home: PathBuf,
    /// The SQuant projects root.
    pub projects_root: PathBuf,
}

impl SandboxRoots {
    /// Canonical form; fails when either root is missing or one lies inside the other.
    pub fn validated(&self) -> Result<Self, SQuantError> {
        let canon = |p: &Path, what: &str| {
            if !p.is_absolute() {
                return Err(SQuantError::InvalidJobSpec(format!(
                    "{what} must be absolute"
                )));
            }
            let canonical = dunce::canonicalize(p)
                .map_err(|e| SQuantError::InvalidJobSpec(format!("{what} is not usable: {e}")))?;
            if !canonical.is_dir() {
                return Err(SQuantError::InvalidJobSpec(format!(
                    "{what} is not a directory"
                )));
            }
            Ok(canonical)
        };
        let home = canon(&self.squant_home, "squant_home")?;
        let projects = canon(&self.projects_root, "projects_root")?;
        if home.starts_with(&projects) || projects.starts_with(&home) {
            return Err(SQuantError::InvalidJobSpec(
                "projects_root and squant_home must not contain each other".into(),
            ));
        }
        Ok(Self {
            squant_home: home,
            projects_root: projects,
        })
    }
}

/// Shared runtime state.
#[derive(Debug)]
pub struct SQuantRuntime {
    config: RuntimeConfig,
    projects_root: PathBuf,
    scratch: ScratchStore,
    pub(crate) worker_slots: Arc<Semaphore>,
    pub(crate) slot_freed: Notify,
}

static GLOBAL: OnceLock<Arc<SQuantRuntime>> = OnceLock::new();

impl SQuantRuntime {
    /// Validates the configuration and creates the runtime directories.
    pub fn new(config: RuntimeConfig) -> Result<Arc<Self>, SQuantError> {
        if config.host_worker_cap == 0 {
            return Err(SQuantError::InvalidJobSpec(
                "host_worker_cap must be positive".into(),
            ));
        }
        for dir in [
            &config.squant_home,
            &config.projects_root,
            &config.scratch_root,
        ] {
            std::fs::create_dir_all(dir)
                .map_err(|e| SQuantError::io("create SQuant runtime directory", e))?;
        }
        let projects_root = dunce::canonicalize(&config.projects_root)
            .map_err(|e| SQuantError::io("canonicalize projects root", e))?;
        let home = dunce::canonicalize(&config.squant_home)
            .map_err(|e| SQuantError::io("canonicalize squant_home", e))?;
        crate::shm_bridge::configure_root(&home)?;
        // Interrupted tagged-record writes leave temp files; they are removed at start (§4.8.1).
        for dir in [
            home.join("state").join("python"),
            home.join("state").join("envs"),
            home.join("state").join("policy"),
            home.join("scheduler"),
            home.join("registry"),
        ] {
            crate::integrity::sweep_temp_files(&dir);
        }
        let scratch = ScratchStore::new(
            config.scratch_root.clone(),
            config.scratch_quota_mb.saturating_mul(1024 * 1024),
        );
        Ok(Arc::new(Self {
            worker_slots: Arc::new(Semaphore::new(config.host_worker_cap)),
            slot_freed: Notify::new(),
            projects_root,
            scratch,
            config,
        }))
    }

    /// Installs the process-wide runtime used by `WorkerPool::new` (once).
    pub fn install_global(runtime: Arc<Self>) -> Result<(), SQuantError> {
        GLOBAL
            .set(runtime)
            .map_err(|_| SQuantError::RuntimeAlreadyConfigured)
    }

    /// The process-wide runtime.
    pub fn global() -> Result<Arc<Self>, SQuantError> {
        GLOBAL
            .get()
            .cloned()
            .ok_or(SQuantError::RuntimeNotConfigured)
    }

    /// Configuration.
    #[must_use]
    pub fn config(&self) -> &RuntimeConfig {
        &self.config
    }

    /// Canonical projects root.
    #[must_use]
    pub fn projects_root(&self) -> &Path {
        &self.projects_root
    }

    /// Scratch store.
    #[must_use]
    pub fn scratch(&self) -> &ScratchStore {
        &self.scratch
    }

    /// The sandbox roots of this runtime (for `WorkerPoolConfig::roots`).
    #[must_use]
    pub fn sandbox_roots(&self) -> SandboxRoots {
        SandboxRoots {
            squant_home: self.config.squant_home.clone(),
            projects_root: self.projects_root.clone(),
        }
    }

    /// Canonicalizes `root` and checks it lies inside the projects root.
    pub fn resolve_project_root(&self, root: &Path) -> Result<PathBuf, SQuantError> {
        let canonical = dunce::canonicalize(root)
            .map_err(|_| SQuantError::PathOutsideRoot(root.to_path_buf()))?;
        if canonical.starts_with(&self.projects_root) && canonical.is_dir() {
            Ok(canonical)
        } else {
            Err(SQuantError::PathOutsideRoot(root.to_path_buf()))
        }
    }
}
