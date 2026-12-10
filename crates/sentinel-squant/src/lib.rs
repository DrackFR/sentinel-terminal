//! # sentinel-squant
//!
//! Sentinel SQuant runtime: a Rust-supervised persistent Python worker pool provisioned with
//! `uv`, the lean sandbox spawn primitive, the framed worker channel (control JSON + Arrow
//! IPC payloads), the job model and the dot-widget (`.NAME`) store. Python always runs out of
//! process; this crate depends only on `sentinel-core` (Rule S1). The composition host
//! (`sentinel-host`) owns the pools and answers worker data requests through [`HostBridge`].
//!
//! Module map (SQ-1; later SQuant batches add their own modules next to these):
//! * [`env`] — uv provisioning of `core`/`notebook` (and external projects' profiles).
//! * [`sandbox`] — lean sandboxed spawn (env allowlist, scratch dir, Windows Job Object).
//! * [`pool`] / [`jobs`] — warm pool, scheduler, job events, host bridge.
//! * [`dot_widgets`] — `.NAME` widget declarations, validation and store.

mod channel;
pub mod dot_widgets;
pub mod env;
mod error;
pub mod jobs;
pub mod pool;
pub mod sandbox;
mod sys;

pub use dot_widgets::{
    DotWidgetSpec, OutputKind, OutputSpec, ParamKind, ParamSpec, RefreshPolicy, WidgetEntry,
    WidgetStore,
};
pub use env::{EnvState, InstalledEnv, Profile, ProvisionEvent, PythonProject, UvProvisioner};
pub use error::SQuantError;
pub use jobs::{
    BridgeFuture, BridgeReply, CallContext, HostBridge, JobCanceller, JobEvent, JobExit, JobHandle,
    JobId, JobKind, JobOutput, JobPriority, JobSpec, JobSummary, NoBridge,
};
pub use pool::{WorkerPool, WorkerPoolConfig};
pub use sandbox::{SandboxLimits, SandboxSpec, SandboxedChild};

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
