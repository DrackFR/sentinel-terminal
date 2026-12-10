//! `SQuant` (SPEC-0009, SQ-1): the desktop ↔ host ops of the Python runtime.
//!
//! The host owns the `uv` environments and the worker pool (`sentinel-squant`); the
//! desktop never spawns Python. Every op is `Desktop` only. Payloads are JSON objects
//! the host parses itself (free-form widget params and output metadata); this module
//! freezes the op strings, the closed action lists and the one host event of the data
//! relay ([`crate::shp1::HostEvent::SquantDataRequest`]).
//!
//! Shapes (request → response payload):
//! - `squant.env.status` `{}` → `{uv_available, project_dir, profiles:[{profile, state,
//!   python, installed_at, progress, error}], pool:{live, idle, queued}}`
//! - `squant.env.provision` `{profile}` → the status (provisioning runs in the background;
//!   poll `squant.env.status`)
//! - `squant.job.run` `{kind:"widget"|"script", widget?, code?, params?, as_of?,
//!   timeout_s?}` → `{job_id}`
//! - `squant.job.status` `{job_id}` → `{job_id, state, exit, error, progress, outputs,
//!   logs, result, wall_ms, as_of}`
//! - `squant.job.cancel` `{job_id}` → `{cancelled}`
//! - `squant.job.output` `{job_id, output_id}` → `{path, rows}`: an Arrow IPC stream file
//!   under `<data_root>/squant/jobs/` the desktop reads and hands to the `WebView`
//! - `squant.widget.manage` `{action, name?, source?}` (see [`WIDGET_ACTIONS`])
//! - `squant.data.reply` `{request_id, ok, error?, meta?}` → `{}`: the desktop's answer
//!   to a [`crate::shp1::HostEvent::SquantDataRequest`]; on `ok` the Arrow IPC stream is
//!   in the request's `out_path`.

/// `squant.env.status` (Desktop only).
pub const OP_SQUANT_ENV_STATUS: &str = "squant.env.status";
/// `squant.env.provision` (Desktop only).
pub const OP_SQUANT_ENV_PROVISION: &str = "squant.env.provision";
/// `squant.job.run` (Desktop only).
pub const OP_SQUANT_JOB_RUN: &str = "squant.job.run";
/// `squant.job.status` (Desktop only).
pub const OP_SQUANT_JOB_STATUS: &str = "squant.job.status";
/// `squant.job.cancel` (Desktop only).
pub const OP_SQUANT_JOB_CANCEL: &str = "squant.job.cancel";
/// `squant.job.output` (Desktop only).
pub const OP_SQUANT_JOB_OUTPUT: &str = "squant.job.output";
/// `squant.widget.manage` (Desktop only).
pub const OP_SQUANT_WIDGET_MANAGE: &str = "squant.widget.manage";
/// `squant.data.reply` (Desktop only).
pub const OP_SQUANT_DATA_REPLY: &str = "squant.data.reply";

/// Actions of `squant.widget.manage`.
pub const WIDGET_ACTIONS: [&str; 4] = ["list", "get", "save", "delete"];

/// Data methods the host relays to the desktop through
/// [`crate::shp1::HostEvent::SquantDataRequest`]; the desktop answers each from its own
/// storage paths, clamped to the request's `as_of`.
pub const RELAY_METHODS: [&str; 4] = [
    "data.ohlcv",
    "data.dataset",
    "data.macro",
    "data.resolve",
];

/// Directory of relay transfer files, relative to the data root.
pub const SQUANT_XFER_DIR: &str = "squant/xfer";
/// Directory of job output files, relative to the data root.
pub const SQUANT_JOBS_DIR: &str = "squant/jobs";
