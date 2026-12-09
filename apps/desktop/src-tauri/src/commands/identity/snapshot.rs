//! Lazy snapshot loader and non-blocking background delta refresher for desktop
//! `IdentityState` (SPEC-0025 §4.5.2).

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use sentinel_core::rosetta::{RosettaIndex, RosettaStore};
use tokio::time::Instant;

use crate::state::AppState;

const DELTA_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

/// Loads the initial Entity Master snapshot from `StateStore` into `state.identity`.
///
/// Returns `Err(())` (never surfaced to the IPC caller) when storage is not initialised
/// yet (`IpcError::NotReady`) or when `snapshot` / `from_snapshot` fails, keeping
/// `OnceCell` unset so the next call retries (§4.5.2 step 1).
pub(super) async fn load_initial(state: &AppState) -> Result<(), ()> {
    let snap = if let Some(hook) = state.identity.snapshot_hook() {
        match hook().await {
            Ok(s) => s,
            Err(_) => {
                tracing::warn!(
                    target: "sentinel::ipc",
                    status = "snapshot_error",
                    "rosetta snapshot load failed; will retry"
                );
                return Err(());
            }
        }
    } else {
        let Ok(handles) = state.storage() else {
            tracing::debug!(
                target: "sentinel::ipc",
                status = "storage_not_ready",
                "rosetta snapshot deferred"
            );
            return Err(());
        };
        match handles.state.snapshot().await {
            Ok(s) => s,
            Err(_) => {
                tracing::warn!(
                    target: "sentinel::ipc",
                    status = "snapshot_error",
                    "rosetta snapshot load failed; will retry"
                );
                return Err(());
            }
        }
    };
    let gen = snap.generation.0;
    let index = match RosettaIndex::from_snapshot(snap) {
        Ok(idx) => idx,
        Err(_) => {
            tracing::warn!(
                target: "sentinel::ipc",
                status = "snapshot_invalid",
                "rosetta snapshot validation failed; will retry"
            );
            return Err(());
        }
    };
    state.identity.replace_index(index);
    state.identity.mark_refreshed(Instant::now());
    tracing::debug!(
        target: "sentinel::ipc",
        generation = gen,
        "rosetta snapshot loaded"
    );
    Ok(())
}

/// If the initial snapshot is loaded and `last_refresh` is older than 30 s, spawns a
/// background `delta_since` refresh that is never awaited by the caller (§4.5.2 step 1).
pub(super) fn maybe_spawn_background_refresh(state: &AppState) {
    if !state.identity.is_loaded() {
        return;
    }
    let Ok(handles) = state.storage() else {
        return;
    };
    let should_refresh = {
        let mut guard = state
            .identity
            .last_refresh_lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        match *guard {
            Some(prev) if now.saturating_duration_since(prev) < DELTA_REFRESH_INTERVAL => false,
            _ => {
                *guard = Some(now);
                true
            }
        }
    };
    if !should_refresh {
        return;
    }
    let store = handles.state.clone();
    let index = Arc::clone(state.identity.shared_index());
    tokio::spawn(async move {
        let since = index.load().generation();
        if let Ok(delta) = store.delta_since(since).await {
            if delta.generation > since {
                let gen = delta.generation.0;
                if index.apply_delta(delta).is_ok() {
                    tracing::debug!(
                        target: "sentinel::ipc",
                        generation = gen,
                        "rosetta background delta applied"
                    );
                }
            }
        }
    });
}
