//! BYOK credential metadata (Rule S5): metadata only, never a decrypted value.

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use sentinel_storage::SecretMetadata;

use crate::arrow_ipc::json_guard;
use crate::ipc_error::IpcError;
use crate::state::AppState;

/// One stored credential, without its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SecretMetadataDto {
    pub provider_id: String,
    pub key_name: String,
    pub updated_at_utc: String,
}

impl From<&SecretMetadata> for SecretMetadataDto {
    fn from(m: &SecretMetadata) -> Self {
        Self {
            provider_id: m.provider_id.as_str().to_owned(),
            key_name: m.key_name.clone(),
            updated_at_utc: m.updated_at.to_string(),
        }
    }
}

/// Metadata of every stored credential.
///
/// # Errors
///
/// [`IpcError::VaultLocked`] when the session holds no vault (always in Wave 3),
/// [`IpcError::Storage`] on a read failure, [`IpcError::JsonAnalyticalPayloadForbidden`]
/// above 1,000 rows.
pub async fn byok_metadata(state: &AppState) -> Result<Vec<SecretMetadataDto>, IpcError> {
    let vault = state.vault.read().await.clone();
    let Some(vault) = vault else {
        return Err(IpcError::VaultLocked);
    };
    let list = vault.list_secret_metadata().await?;
    json_guard(list.len())?;
    tracing::debug!(target: "sentinel::ipc", entries = list.len(), "byok metadata listed");
    Ok(list.iter().map(SecretMetadataDto::from).collect())
}

/// Typed command: see [`byok_metadata`].
///
/// # Errors
///
/// See [`byok_metadata`].
#[tauri::command]
#[specta::specta]
pub async fn list_byok_metadata(
    state: State<'_, AppState>,
) -> Result<Vec<SecretMetadataDto>, IpcError> {
    byok_metadata(&state).await
}
