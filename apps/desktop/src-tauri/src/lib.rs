//! Sentinel desktop shell (Tauri 2).
//!
//! `SPEC-0001` scope: a minimal boot shell exposing a single health/version IPC
//! stub. Typed `tauri-specta` IPC, DataHub subscriptions and Arrow IPC streams
//! land in later specs. This crate never depends on `sentinel-providers` or on
//! direct HTTP clients (Rule S1).

use serde::Serialize;

/// Boot health snapshot returned to the WebView by [`boot_health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BootHealth {
    /// Desktop shell version (`CARGO_PKG_VERSION`).
    pub version: &'static str,
    /// Number of canonical commands registered in the `sentinel-core` catalog.
    pub commands_total: usize,
    /// Backend layers linked into this shell, in dependency order.
    pub layers: [&'static str; 3],
}

/// Builds the boot health snapshot without any I/O.
#[must_use]
pub fn health_snapshot() -> BootHealth {
    BootHealth {
        version: env!("CARGO_PKG_VERSION"),
        commands_total: sentinel_core::commands::catalog().len(),
        layers: [
            sentinel_core::CRATE_ID,
            sentinel_storage::CRATE_ID,
            sentinel_squant::CRATE_ID,
        ],
    }
}

/// Minimal health/version boot stub exposed over IPC.
#[tauri::command]
fn boot_health() -> BootHealth {
    health_snapshot()
}

/// Builds and runs the Tauri application.
///
/// # Errors
///
/// Returns the underlying [`tauri::Error`] if the runtime fails to start.
pub fn run() -> Result<(), tauri::Error> {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![boot_health])
        .run(tauri::generate_context!())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_snapshot_reports_full_catalog_and_layers() {
        let health = health_snapshot();
        assert_eq!(health.commands_total, 82);
        assert_eq!(
            health.layers,
            ["sentinel-core", "sentinel-storage", "sentinel-squant"]
        );
        assert!(!health.version.is_empty());
    }
}
