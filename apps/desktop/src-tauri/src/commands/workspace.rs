//! Workspace layout persistence (SPEC-0006 §4.3, mapped to `StateStore`).

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use sentinel_storage::state::LayoutProfile;

use crate::ipc_error::IpcError;
use crate::state::AppState;

const MAX_NAME_LEN: usize = 128;
const MAX_LAYOUT_BYTES: usize = 1024 * 1024;

/// Layout profile on the wire: `"16:9"` or `"32:9"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum LayoutProfileDto {
    #[serde(rename = "16:9")]
    Widescreen,
    #[serde(rename = "32:9")]
    SuperUltrawide,
}

impl From<LayoutProfileDto> for LayoutProfile {
    fn from(profile: LayoutProfileDto) -> Self {
        match profile {
            LayoutProfileDto::Widescreen => Self::Widescreen,
            LayoutProfileDto::SuperUltrawide => Self::SuperUltrawide,
        }
    }
}

fn checked_name(name: &str) -> Result<&str, IpcError> {
    if name.trim().is_empty() || name.len() > MAX_NAME_LEN || name.chars().any(char::is_control) {
        return Err(IpcError::invalid_argument("name", "1-128 printable bytes"));
    }
    Ok(name)
}

/// Reads a saved layout (`None` when absent).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`], [`IpcError::NotReady`] or [`IpcError::Storage`].
#[tauri::command]
#[specta::specta]
pub async fn get_workspace_layout(
    state: State<'_, AppState>,
    name: String,
    profile: LayoutProfileDto,
) -> Result<Option<String>, IpcError> {
    let name = checked_name(&name)?;
    let storage = state.storage()?;
    Ok(storage.state.workspace_layout(name, profile.into()).await?)
}

/// Saves (upserts) a layout; `layout_json` must be a JSON document of at most 1 MiB.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`], [`IpcError::NotReady`] or [`IpcError::Storage`].
#[tauri::command]
#[specta::specta]
pub async fn save_workspace_layout(
    state: State<'_, AppState>,
    name: String,
    profile: LayoutProfileDto,
    layout_json: String,
) -> Result<(), IpcError> {
    let name = checked_name(&name)?;
    if layout_json.len() > MAX_LAYOUT_BYTES
        || serde_json::from_str::<serde::de::IgnoredAny>(&layout_json).is_err()
    {
        return Err(IpcError::invalid_argument(
            "layoutJson",
            "must be a JSON document of at most 1 MiB",
        ));
    }
    let storage = state.storage()?;
    Ok(storage
        .state
        .put_workspace_layout(name, profile.into(), &layout_json)
        .await?)
}
