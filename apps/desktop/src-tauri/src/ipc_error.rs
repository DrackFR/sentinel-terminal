//! The single IPC error type of the desktop shell (SPEC-0006 §4.3).
//!
//! Serialized as `{ "kind": "<snake_case variant>", "detail": { ... } }`. Errors never echo
//! user-typed command text or secret material, and storage errors expose only the stable
//! `StorageError` variant name: the full message (which may contain filesystem paths) goes
//! to `tracing`, never to the WebView (Rule S5).

use serde::Serialize;
use specta::Type;

/// Error returned by every fallible desktop command.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Type)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum IpcError {
    /// Not a canonical DataHub topic (or longer than 256 bytes).
    #[error("invalid datahub topic")]
    InvalidTopic { topic: String },
    /// No live subscription has this handle.
    #[error("unknown subscription")]
    UnknownSubscription { handle_id: u32 },
    /// The coalescing cadence must be 8 or 16 ms.
    #[error("invalid coalesce interval")]
    InvalidCoalesceInterval { interval_ms: u16 },
    /// A command argument failed validation.
    #[error("invalid argument `{field}`: {reason}")]
    InvalidArgument { field: String, reason: String },
    /// More than 1,000 analytical rows requested over JSON (Rules S3, D4).
    #[error("analytical payload of {rows} rows must travel as Arrow IPC")]
    JsonAnalyticalPayloadForbidden { rows: u32 },
    /// Adjusted OHLCV needs a corporate-action reader storage does not expose yet.
    #[error("price adjustment unavailable")]
    AdjustmentUnavailable,
    /// A component (e.g. storage) is not open yet.
    #[error("{component} is not ready")]
    NotReady { component: String },
    /// The BYOK vault is locked (no vault in this session).
    #[error("vault is locked")]
    VaultLocked,
    /// Persistence failure; `code` is the `StorageError` variant name only.
    #[error("storage error {code}")]
    Storage { code: String },
    /// Internal failure; `code` is a stable identifier.
    #[error("internal error {code}")]
    Internal { code: String },
    /// SPEC-0006 A4.1.4: the host bridge failed; `code` is from one closed set
    /// (`HOST_UNAVAILABLE`, `HOST_RESTARTED`, `HOST_PROTOCOL`, `TIMEOUT` or a host code
    /// passed through), never vendor text, a path or a secret.
    #[error("host error {code}")]
    Host { code: String },
    /// The host refused a credential and said why (`INVALID_CREDENTIAL`): an SEC contact that
    /// is not "<app name> <email>". `reason` is the host's static phrase, never the input.
    #[error("credential rejected")]
    CredentialRejected { reason: String },
}

/// Leading Rust identifier of a `Debug` rendering (`"DuckDb(Error { .. })"` → `"DuckDb"`).
fn variant_name(debug: &str) -> String {
    let name: String = debug
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(64)
        .collect();
    if name.is_empty() {
        "Unknown".to_owned()
    } else {
        name
    }
}

impl IpcError {
    /// Maps a storage failure to its stable variant name; the details go to `tracing`.
    #[must_use]
    pub fn from_storage(error: &sentinel_storage::StorageError) -> Self {
        let code = variant_name(&format!("{error:?}"));
        tracing::warn!(target: "sentinel::ipc", code = %code, error = %error, "storage operation failed");
        Self::Storage { code }
    }

    /// Internal failure with a stable code.
    #[must_use]
    pub fn internal(code: &str) -> Self {
        Self::Internal {
            code: code.to_owned(),
        }
    }

    /// A credential the host refused. The host's reason is trusted for content but bounded
    /// here: printable ASCII only, at most 120 characters.
    #[must_use]
    pub fn credential_rejected(reason: &str) -> Self {
        let reason: String = reason
            .chars()
            .filter(|c| (' '..='~').contains(c))
            .take(120)
            .collect();
        Self::CredentialRejected { reason }
    }

    /// Invalid argument with a fixed reason (never the offending value).
    #[must_use]
    pub fn invalid_argument(field: &str, reason: &str) -> Self {
        Self::InvalidArgument {
            field: field.to_owned(),
            reason: reason.to_owned(),
        }
    }

    /// Host bridge failure with a code from the closed set (see [`IpcError::Host`]).
    #[must_use]
    pub fn host(code: &str) -> Self {
        Self::Host {
            code: code.to_owned(),
        }
    }

    /// Component not ready.
    #[must_use]
    pub fn not_ready(component: &str) -> Self {
        Self::NotReady {
            component: component.to_owned(),
        }
    }
}

impl From<sentinel_storage::StorageError> for IpcError {
    fn from(error: sentinel_storage::StorageError) -> Self {
        Self::from_storage(&error)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn serializes_as_tagged_snake_case() {
        let json = serde_json::to_value(IpcError::InvalidTopic { topic: "x".into() }).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "kind": "invalid_topic", "detail": { "topic": "x" } })
        );
        let json = serde_json::to_value(IpcError::VaultLocked).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "vault_locked" }));
        let json = serde_json::to_value(IpcError::UnknownSubscription { handle_id: 3 }).unwrap();
        assert_eq!(json["detail"]["handle_id"], 3);
    }

    #[test]
    fn variant_names_are_identifiers_only() {
        assert_eq!(
            variant_name("DuckDb(Error { path: \"C:\\\\x\" })"),
            "DuckDb"
        );
        assert_eq!(variant_name("PoisonedConnection"), "PoisonedConnection");
        assert_eq!(variant_name("(weird"), "Unknown");
    }
}
