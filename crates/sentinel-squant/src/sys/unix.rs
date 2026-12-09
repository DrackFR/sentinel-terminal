//! Unix process-tree control for sandboxed processes (SPEC-0009 §4.1 A2-r3, MF-2/MF-3e).
//!
//! * Every sandbox starts as a **session and process-group leader** (`setsid` in the forked
//!   child before `exec`). Its session id is its PID.
//! * The host is a **child subreaper** (Linux), so a descendant whose parent died is re-parented
//!   to the host instead of init.
//! * When a sandbox ends, [`sweep_session`] kills every process whose session id (field 6 of
//!   `/proc/<pid>/stat`, readable without ptrace access even for non-dumpable processes) is the
//!   sandbox's, then reaps those that became the host's children.
//! * Before the first secret goes to a worker, [`verify_non_dumpable`] checks that its
//!   `sitecustomize` made it non-dumpable and that nothing traces it.
//!
//! Residual (§4.9.8 "Limits over descendants on Linux and macOS"): a descendant that itself
//! calls `setsid` leaves the session and escapes the sweep.
//!
//! The only unchecked operation here is registering the `pre_exec` closure (SPEC-0009 §4.14).
#![allow(unsafe_code)]
#![deny(
    clippy::undocumented_unsafe_blocks,
    clippy::multiple_unsafe_ops_per_block
)]

#[cfg(target_os = "linux")]
use std::sync::Mutex;

use crate::SQuantError;

/// Makes the spawned process a session (and process-group) leader before `exec`.
pub(crate) fn new_session(command: &mut tokio::process::Command) {
    // SAFETY: the closure runs in the forked child between `fork` and `exec`; it only calls
    // `setsid(2)` through rustix's direct system-call wrapper, which is async-signal-safe,
    // allocates nothing and takes no lock.
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid()
                .map(|_| ())
                .map_err(std::io::Error::from)
        });
    }
}

/// Linux: makes the host a child subreaper (idempotent).
#[cfg(target_os = "linux")]
pub(crate) fn become_subreaper() {
    if let Err(e) = rustix::process::set_child_subreaper(Some(rustix::process::getpid())) {
        tracing::warn!(error = %e, "PR_SET_CHILD_SUBREAPER failed");
    }
}

/// Linux: whether the host is a child subreaper (`PR_GET_CHILD_SUBREAPER`).
#[cfg(target_os = "linux")]
#[must_use]
pub(crate) fn host_is_child_subreaper() -> bool {
    rustix::process::child_subreaper().is_ok_and(|p| p.is_some())
}

/// Linux: descendants killed by a sweep that may become the host's zombies.
#[cfg(target_os = "linux")]
static TO_REAP: Mutex<Vec<i32>> = Mutex::new(Vec::new());

/// `(ppid, session)` of a process from `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn stat_ids(pid: i32) -> Option<(i32, i32)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `comm` may contain spaces and parentheses: fields start after the last ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut fields = rest.split_whitespace();
    let _state = fields.next()?;
    let ppid = fields.next()?.parse().ok()?;
    let _pgrp = fields.next()?;
    let session = fields.next()?.parse().ok()?;
    Some((ppid, session))
}

/// Linux: SIGKILLs the process group and every process of the session `leader`, then reaps
/// the killed processes that are (or became) the host's children — never `leader` itself, which
/// its `tokio::process::Child` reaps.
#[cfg(target_os = "linux")]
pub(crate) fn sweep_session(leader: i32) {
    use rustix::process::{kill_process, kill_process_group, Pid, Signal};
    let Some(leader_pid) = Pid::from_raw(leader) else {
        return;
    };
    let _ = kill_process_group(leader_pid, Signal::KILL);
    if let Ok(entries) = std::fs::read_dir("/proc") {
        let mut killed = Vec::new();
        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<i32>().ok())
            else {
                continue;
            };
            if stat_ids(pid).is_some_and(|(_, session)| session == leader) {
                if let Some(p) = Pid::from_raw(pid) {
                    let _ = kill_process(p, Signal::KILL);
                    if pid != leader {
                        killed.push(pid);
                    }
                }
            }
        }
        if let Ok(mut list) = TO_REAP.lock() {
            list.extend(killed);
        }
    }
    reap_orphans();
}

/// Linux: reaps killed sandbox descendants that were re-parented to the host (subreaper).
#[cfg(target_os = "linux")]
pub(crate) fn reap_orphans() {
    use rustix::process::{waitpid, Pid, WaitOptions};
    let me = rustix::process::getpid().as_raw_nonzero().get();
    let Ok(mut list) = TO_REAP.lock() else {
        return;
    };
    list.retain(|&pid| {
        let Some((ppid, _)) = stat_ids(pid) else {
            return false; // gone (reaped by its own parent)
        };
        if ppid != me {
            return true; // still has another parent; check again later
        }
        match Pid::from_raw(pid).map(|p| waitpid(Some(p), WaitOptions::NOHANG)) {
            Some(Ok(Some(_))) => false,
            Some(Ok(None)) => true,
            _ => false,
        }
    });
}

/// Linux: the worker must be non-dumpable (its `/proc/<pid>/environ` is unreadable to this
/// same-user host) and untraced before any secret is sent to it (§4.1 MF-2).
#[cfg(target_os = "linux")]
pub(crate) fn verify_non_dumpable(pid: u32) -> Result<(), SQuantError> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))
        .map_err(|e| SQuantError::Spawn(format!("cannot read worker status: {e}")))?;
    let tracer = status
        .lines()
        .find_map(|l| l.strip_prefix("TracerPid:"))
        .map(str::trim)
        .unwrap_or("?");
    if tracer != "0" {
        return Err(SQuantError::Spawn(format!(
            "worker is traced (TracerPid {tracer})"
        )));
    }
    if rustix::process::geteuid().is_root() {
        // root reads every /proc file: dumpability cannot be observed this way.
        tracing::warn!(pid, "host runs as root; worker dumpability not verified");
        return Ok(());
    }
    match std::fs::File::open(format!("/proc/{pid}/environ")) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Ok(()),
        Ok(_) => Err(SQuantError::Spawn(
            "worker is dumpable (its sitecustomize did not run PR_SET_DUMPABLE 0)".into(),
        )),
        Err(e) => Err(SQuantError::Spawn(format!(
            "cannot verify worker dumpability: {e}"
        ))),
    }
}
