//! # sentinel-squant
//!
//! Sentinel SQuant runtime foundation (SPEC-0009, milestone M1): a Rust-supervised persistent
//! Python worker pool provisioned with `uv`, a zero-copy shared-memory Apache Arrow IPC
//! bridge, the job API, host-service reverse calls, per-job network egress policy, per-project
//! scratch stores and the declarative `.CMD` widget runner. Python always runs out of process
//! (never embedded in the host); this crate depends only on `sentinel-core` (Rule S1).
//!
//! Module map:
//! * [`uv_env`] — layered environment provisioning, fingerprints and the licence gate.
//! * [`pool`] / [`jobs`] — warm worker pool, scheduler, job events and exits.
//! * [`shm_bridge`] — Arrow IPC regions (`write_batch`, `read_batch`).
//! * [`host_services`] — capability-checked reverse calls from worker code into the host.
//! * [`egress`], [`scratch`], [`dot_widgets`], [`limits`], [`runtime`].
//!
//! The sandboxed-process bootstrap (`sandbox`) is shared with the notebook kernel broker that
//! lands in milestone M2.

pub mod dot_widgets;
pub mod egress;
mod error;
pub mod host_services;
pub mod integrity;
pub mod jobs;
pub mod json_guard;
pub mod limits;
pub mod pool;
mod protocol;
pub mod redact;
pub mod runtime;
mod sandbox;
pub mod scratch;
mod shm;
pub mod shm_bridge;
#[cfg(unix)]
#[doc(hidden)]
pub mod unix_proc;
pub mod uv_env;
#[cfg(windows)]
mod win_job;
mod worker;

pub use dot_widgets::{
    DotWidgetRunner, DotWidgetSpec, OutputKind, OutputSpec, ParamKind, ParamSpec, RefreshPolicy,
};
pub use egress::{EgressRule, NetworkPolicy};
pub use error::SQuantError;
pub use host_services::{HostCallContext, HostCallReply, HostFuture, HostService};
pub use integrity::{
    install_policy_key_source, read_record, write_record, PolicyKeySource, PolicyMacKey, RecordType,
};
pub use jobs::{JobEvent, JobExit, JobHandle, JobId, JobKind, JobPriority, JobSpec, LogLevel};
pub use limits::WorkerResourceLimits;
pub use pool::{WorkerPool, WorkerPoolConfig};
pub use redact::SecretString;
pub use runtime::{RuntimeConfig, SQuantRuntime, SandboxRoots};
pub use scratch::ScratchStore;
pub use shm_bridge::{read_batch, write_batch, ShmBatch, ShmBatchDescriptor};
pub use uv_env::{
    EnvFingerprint, EnvLayer, InstalledEnv, ProvisionEvent, ProvisionRequest, PythonProject,
    UvBinary, UvProvisioner, VenvProfile,
};

/// Stable identifier of this layer, surfaced by the desktop boot health stub.
pub const CRATE_ID: &str = "sentinel-squant";

/// Name of the upstream layer this crate builds on (compile-time proof of the S1 edge).
pub const UPSTREAM: &str = sentinel_core::CRATE_ID;

#[cfg(test)]
mod tests {
    #[test]
    fn depends_only_on_core() {
        assert_eq!(super::UPSTREAM, "sentinel-core");
    }
}
