//! Error type of the SQuant runtime.

use std::path::PathBuf;

/// Every fallible SQuant operation returns this error.
///
/// Messages never contain secrets, capability nonces or uncontrolled host environment values
/// (Rule S5).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SQuantError {
    /// The `uv` executable could not be located.
    #[error("uv executable not found (set SQUANT_UV or put uv on PATH)")]
    UvNotFound,
    /// A host-held record (policy, scheduler, registry, interpreter manifest, env start-up
    /// files) failed verification or is missing (SPEC-0009 §4.8.1): nothing runs.
    #[error("SQuant host state failed verification ({scope})")]
    PolicyTampered {
        /// Scope of the record (project id, `scheduler`, `registry`, install or `env:<dir>`).
        scope: String,
    },
    /// The policy MAC key is not available (no source installed, vault locked, host down).
    #[error("SQuant policy key unavailable (unlock the vault)")]
    PolicyKeyUnavailable,
    /// `uv` or an environment operation failed.
    #[error("environment provisioning failed: {0}")]
    Provision(String),
    /// A core or pre-installed layer package carries a forbidden licence (Rule S6).
    #[error("licence gate rejected package `{package}` ({license})")]
    LicenseViolation {
        /// Distribution name.
        package: String,
        /// Detected licence expression or classifier.
        license: String,
    },
    /// An `EnvLayer` name is malformed or not an optional-dependency group of the project.
    #[error("invalid environment layer `{0}`")]
    InvalidEnvLayer(String),
    /// A project or service identifier does not match its required pattern.
    #[error("invalid identifier `{0}`")]
    InvalidIdentifier(String),
    /// No ready environment exists for a fingerprint.
    #[error("no provisioned environment for fingerprint {0}")]
    EnvNotFound(String),
    /// The requested feature is not available in this milestone or on this platform.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The process-wide runtime has not been installed (see `SQuantRuntime::install_global`).
    #[error("SQuant runtime is not configured")]
    RuntimeNotConfigured,
    /// The process-wide runtime was already installed.
    #[error("SQuant runtime is already configured")]
    RuntimeAlreadyConfigured,
    /// The job specification is invalid.
    #[error("invalid job spec: {0}")]
    InvalidJobSpec(String),
    /// A job's `project_root` (or script entry) does not resolve inside its allowed root.
    #[error("path escapes the SQuant projects root: {0}")]
    PathOutsideRoot(PathBuf),
    /// A control payload exceeds its size limit.
    #[error("control payload of {len} bytes exceeds the {max} byte limit")]
    ControlPayloadTooLarge {
        /// Observed size.
        len: usize,
        /// Limit.
        max: usize,
    },
    /// Analytical rows were sent as JSON instead of Arrow IPC (Rules S3, D4).
    #[error("JSON analytical payload forbidden: {elements} elements exceed the {threshold}-row Arrow-only threshold")]
    JsonAnalyticalPayloadForbidden {
        /// Largest JSON array length found.
        elements: usize,
        /// `sentinel_core::ARROW_ONLY_ROW_THRESHOLD`.
        threshold: usize,
    },
    /// A worker process could not be spawned or failed its start-up handshake.
    #[error("worker spawn failed: {0}")]
    Spawn(String),
    /// A worker broke the framed control protocol.
    #[error("worker protocol violation: {0}")]
    Protocol(String),
    /// The pool has been shut down.
    #[error("worker pool is closed")]
    PoolClosed,
    /// Shared-memory region failure.
    #[error("shared-memory region error: {0}")]
    Shm(String),
    /// A region's decoded schema does not match its descriptor.
    #[error("schema fingerprint mismatch for shared-memory region")]
    SchemaFingerprintMismatch,
    /// Arrow encoding or decoding failed.
    #[error("arrow error: {0}")]
    Arrow(String),
    /// A host service with the same name is already registered on the pool.
    #[error("host service `{0}` is already registered")]
    HostServiceAlreadyRegistered(String),
    /// A job called a host service absent from its `JobSpec::host_services` allowlist.
    #[error("host service `{0}` is not allowlisted for this job")]
    HostServiceDenied(String),
    /// A host call carried a stale or foreign capability nonce.
    #[error("host call rejected: invalid capability")]
    InvalidCapability,
    /// The allowlisted host service is not registered on the pool.
    #[error("host service `{0}` is not registered")]
    HostServiceNotFound(String),
    /// A host service implementation failed.
    #[error("host service failed: {0}")]
    HostServiceFailed(String),
    /// A scratch store exceeded its quota.
    #[error("scratch quota exceeded for `{project}`: {used_bytes} of {quota_bytes} bytes")]
    ScratchQuotaExceeded {
        /// Project id or `_session`.
        project: String,
        /// Bytes currently used.
        used_bytes: u64,
        /// Configured quota.
        quota_bytes: u64,
    },
    /// An egress rule is malformed.
    #[error("invalid egress rule: {0}")]
    InvalidEgressRule(String),
    /// A dot-widget name violates `^[A-Z][A-Z0-9_]{1,15}$`.
    #[error("invalid dot-widget name `{0}`")]
    InvalidWidgetName(String),
    /// A dot-widget spec or parameter set is invalid.
    #[error("invalid dot-widget `{widget}`: {reason}")]
    InvalidWidget {
        /// Widget name.
        widget: String,
        /// Reason.
        reason: String,
    },
    /// The job is unknown to the pool.
    #[error("job not found")]
    JobNotFound,
    /// I/O failure with context.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
}

impl SQuantError {
    /// Wraps an I/O error with a short context string.
    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }
}

impl From<arrow_schema::ArrowError> for SQuantError {
    fn from(e: arrow_schema::ArrowError) -> Self {
        Self::Arrow(e.to_string())
    }
}
