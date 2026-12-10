//! Boot health stub (SPEC-0001), migrated to tauri-specta (SPEC-0006 §4.3).

use serde::{Deserialize, Serialize};
use specta::Type;

/// Boot health snapshot returned to the WebView by [`boot_health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BootHealth {
    /// Desktop shell version (`CARGO_PKG_VERSION`).
    pub version: String,
    /// Number of canonical commands registered in the `sentinel-core` catalog.
    pub commands_total: u32,
    /// Backend layers linked into this shell, in dependency order: core, storage, squant.
    pub layers: [String; 3],
}

/// Builds the boot health snapshot without any I/O.
#[must_use]
pub fn health_snapshot() -> BootHealth {
    BootHealth {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commands_total: u32::try_from(sentinel_core::commands::catalog().len()).unwrap_or(u32::MAX),
        layers: [
            sentinel_core::CRATE_ID.to_owned(),
            sentinel_storage::CRATE_ID.to_owned(),
            sentinel_squant::CRATE_ID.to_owned(),
        ],
    }
}

/// Minimal health/version boot stub.
#[tauri::command]
#[specta::specta]
pub fn boot_health() -> BootHealth {
    health_snapshot()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_snapshot_reports_full_catalog_and_layers() {
        let health = health_snapshot();
        assert_eq!(health.commands_total, 219);
        assert_eq!(
            health.layers,
            ["sentinel-core", "sentinel-storage", "sentinel-squant"]
        );
        assert!(!health.version.is_empty());
    }
}
