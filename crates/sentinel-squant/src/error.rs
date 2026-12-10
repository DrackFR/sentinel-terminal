//! Error type of the SQuant runtime.

/// Every failure of the runtime. Messages never carry secrets (the sandboxed process gets no
/// secret to leak) and stay short enough for a panel status line.
#[derive(Debug, thiserror::Error)]
pub enum SQuantError {
    /// `uv` was not found (set `SENTINEL_UV` or put `uv` on `PATH`).
    #[error("uv not found: set SENTINEL_UV or install uv 0.13")]
    UvMissing,
    /// The requested Python environment is not provisioned (or is stale).
    #[error("python environment `{0}` is not provisioned")]
    EnvNotReady(String),
    /// Provisioning failed.
    #[error("provisioning failed: {0}")]
    Provision(String),
    /// A sandboxed process could not be started or confined.
    #[error("spawn failed: {0}")]
    Spawn(String),
    /// The worker channel carried a malformed or oversized frame.
    #[error("worker protocol error: {0}")]
    Protocol(String),
    /// An invalid argument (job spec, widget spec, path).
    #[error("invalid argument: {0}")]
    Invalid(String),
    /// The pool is shut down.
    #[error("the worker pool is closed")]
    Closed,
    /// An I/O error.
    #[error("{what}: {source}")]
    Io {
        /// What was being done.
        what: &'static str,
        /// The cause.
        source: std::io::Error,
    },
}

impl SQuantError {
    pub(crate) fn io(what: &'static str, source: std::io::Error) -> Self {
        Self::Io { what, source }
    }
}
