//! Host bridge control commands (SPEC-0006 A4.1.4 and A4.2.1).
//!
//! Rule S5: a passphrase or API key typed into the WebView enters the desktop once,
//! inbound only. It is moved into a `Zeroizing<String>` at once, sent only as a
//! binary-secret `SHP1` frame, and never logged, echoed, stored or returned. No command
//! here ever returns a secret.

use sentinel_core::ProviderId;
use serde::Deserialize;
use specta::Type;
use tauri::State;
use zeroize::Zeroizing;

use crate::host::{
    FundamentalsSyncArgs, HostStatusDto, MacroSyncArgs, OhlcvSyncArgs, OhlcvSyncDto,
};
use crate::ipc_error::IpcError;
use crate::state::AppState;

/// `byok_put_secret` arguments. `Debug` never prints `secret`.
#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ByokPutArgs {
    pub provider_id: String,
    pub key_name: String,
    pub secret: String,
}

impl std::fmt::Debug for ByokPutArgs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ByokPutArgs")
            .field("provider_id", &self.provider_id)
            .field("key_name", &self.key_name)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

fn check_provider(provider_id: &str) -> Result<(), IpcError> {
    ProviderId::new(provider_id)
        .map(|_| ())
        .map_err(|_| IpcError::invalid_argument("providerId", "not a provider id"))
}

fn check_key_name(key_name: &str) -> Result<(), IpcError> {
    let ok = (1..=32).contains(&key_name.len())
        && key_name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(IpcError::invalid_argument(
            "keyName",
            "must match ^[a-z0-9_]{1,32}$",
        ))
    }
}

/// Supervisor state, vault flag and provider health.
#[tauri::command]
#[specta::specta]
pub fn host_status(state: State<'_, AppState>) -> HostStatusDto {
    state.host.status()
}

/// From `faulted`: resets the breaker and tries one fresh spawn.
///
/// # Errors
///
/// `HOST_UNAVAILABLE` when no supervisor runs.
#[tauri::command]
#[specta::specta]
pub async fn host_restart(state: State<'_, AppState>) -> Result<(), IpcError> {
    state.host.restart().await
}

/// Unlocks the host's vault with a passphrase (binary-secret `vault.unlock` sub-op 1).
///
/// # Errors
///
/// `VaultLocked` on a wrong passphrase, `IpcError::Host` codes, `InvalidArgument`.
#[tauri::command]
#[specta::specta]
pub async fn vault_unlock(state: State<'_, AppState>, passphrase: String) -> Result<(), IpcError> {
    let passphrase = Zeroizing::new(passphrase);
    state.host.vault_unlock(passphrase).await
}

/// Locks the host's vault.
///
/// # Errors
///
/// `IpcError::Host` codes.
#[tauri::command]
#[specta::specta]
pub async fn vault_lock(state: State<'_, AppState>) -> Result<(), IpcError> {
    state.host.vault_lock().await
}

/// Stores or replaces one key (binary-secret `vault.put_secret` sub-op 3).
///
/// # Errors
///
/// `InvalidArgument` (provider id, key name, empty secret), `VaultLocked`,
/// `IpcError::Host` codes.
#[tauri::command]
#[specta::specta]
pub async fn byok_put_secret(
    state: State<'_, AppState>,
    args: ByokPutArgs,
) -> Result<(), IpcError> {
    let ByokPutArgs {
        provider_id,
        key_name,
        secret,
    } = args;
    let secret = Zeroizing::new(secret);
    check_provider(&provider_id)?;
    check_key_name(&key_name)?;
    if secret.is_empty() {
        return Err(IpcError::invalid_argument("secret", "empty"));
    }
    state.host.put_secret(&provider_id, &key_name, secret).await
}

/// Deletes one key.
///
/// # Errors
///
/// `InvalidArgument`, `VaultLocked`, `IpcError::Host` codes.
#[tauri::command]
#[specta::specta]
pub async fn byok_delete_secret(
    state: State<'_, AppState>,
    provider_id: String,
    key_name: String,
) -> Result<(), IpcError> {
    check_provider(&provider_id)?;
    check_key_name(&key_name)?;
    state.host.delete_secret(&provider_id, &key_name).await
}

/// `quota.reset_provider`: recovers a fail-closed quota ledger (the UI confirms first).
///
/// # Errors
///
/// `QUOTA_RESET_REFUSED` on a healthy ledger, other `IpcError::Host` codes.
#[tauri::command]
#[specta::specta]
pub async fn reset_quota_ledger(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<(), IpcError> {
    check_provider(&provider_id)?;
    state.host.reset_quota(&provider_id).await
}

/// `provider.set_enabled` (the host allows `b3_cotahist` only in M1).
///
/// # Errors
///
/// `InvalidArgument`, `IpcError::Host` codes.
#[tauri::command]
#[specta::specta]
pub async fn set_provider_opt_in(
    state: State<'_, AppState>,
    provider_id: String,
    enabled: bool,
) -> Result<(), IpcError> {
    check_provider(&provider_id)?;
    state.host.set_provider_enabled(&provider_id, enabled).await
}

/// Asks the host to sync daily bars for one listing, then waits for the job (A4.2.1).
/// The bars are read afterwards through `fetch_ohlcv_arrow`; they never cross this call.
///
/// # Errors
///
/// `InvalidArgument { field: "exchange" }` when the symbol was not qualified;
/// `IpcError::Host` codes; `VaultLocked`.
#[tauri::command]
#[specta::specta]
pub async fn request_ohlcv_sync(
    state: State<'_, AppState>,
    args: OhlcvSyncArgs,
) -> Result<OhlcvSyncDto, IpcError> {
    state.host.request_ohlcv_sync(args).await
}

/// Asks the host to sync one listing's issuer fundamentals (filings facts, profile and
/// issuer link), then waits for the job. The facts are read afterwards through
/// `fetch_dataset_arrow` (`ref.profile`, `ref.snapshot`, `fa.statements`).
///
/// # Errors
///
/// `InvalidArgument { field: "exchange" }` when the symbol was not qualified;
/// `IpcError::Host` codes (`MISSING_CREDENTIAL` without an SEC contact in KEYS,
/// `NO_ROUTE` outside the US, `IDENTITY_MISMATCH`); `VaultLocked`.
#[tauri::command]
#[specta::specta]
pub async fn request_fundamentals_sync(
    state: State<'_, AppState>,
    args: FundamentalsSyncArgs,
) -> Result<OhlcvSyncDto, IpcError> {
    state.host.request_fundamentals_sync(args).await
}

/// Asks the host to sync one closed macro dataset (`macro_series` | `econ_calendar`) for
/// one region (`BR` | `US`), then waits for the job. The rows are read afterwards through
/// `fetch_macro_monitor_arrow`, `fetch_macro_vintages_arrow`, `fetch_macro_pit_arrow` and
/// `fetch_econ_calendar_arrow`; they never cross this call.
///
/// # Errors
///
/// `InvalidArgument` outside the closed values; `IpcError::Host` codes (`NO_ROUTE` for
/// `US` until the FRED branch, `UPSTREAM`, `PRODUCER_*`, `STORAGE`).
#[tauri::command]
#[specta::specta]
pub async fn request_macro_sync(
    state: State<'_, AppState>,
    args: MacroSyncArgs,
) -> Result<OhlcvSyncDto, IpcError> {
    state.host.request_macro_sync(args).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_and_debug() {
        assert!(check_key_name("api_key").is_ok());
        assert!(check_key_name("API_KEY").is_err());
        assert!(check_key_name("").is_err());
        assert!(check_key_name(&"a".repeat(33)).is_err());
        let args = ByokPutArgs {
            provider_id: "brapi".into(),
            key_name: "api_key".into(),
            secret: "CANARY-API-KEY-88".into(),
        };
        assert!(!format!("{args:?}").contains("CANARY"));
    }
}
