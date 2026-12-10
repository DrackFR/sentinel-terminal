//! Core navigation and utility bridge (batch F): one control command that forwards an
//! allow-listed host op (`app.info`, `app.settings`, `user.state`, `alerts.manage`,
//! `security.search`, `provider.list_status`, and the batch I tools `fields.catalog`,
//! `market.clock`, `snapshot.manage`, `table.export`, `prices.import`, the batch M
//! `company.data`, the batch R `portfolio.write` / `portfolio.board`, the batch W `ai.ask`, the batch X `mcp.manage`) with its JSON payload and returns the host's JSON answer (company
//! tables are capped at 1,000 rows, Rule S3). Rule S4: the host owns the state; this module only validates and routes.

use sentinel_core::shp1::ControlOp;
use tauri::State;

use crate::ipc_error::IpcError;
use crate::state::AppState;

/// Host ops this bridge forwards.
pub const UTILITY_OPS: [ControlOp; 16] = [
    ControlOp::AppInfo,
    ControlOp::AppSettings,
    ControlOp::UserState,
    ControlOp::AlertsManage,
    ControlOp::SecuritySearch,
    ControlOp::ProviderListStatus,
    ControlOp::FieldsCatalog,
    ControlOp::MarketClock,
    ControlOp::SnapshotManage,
    ControlOp::TableExport,
    ControlOp::PricesImport,
    ControlOp::CompanyData,
    ControlOp::PortfolioWrite,
    ControlOp::PortfolioBoard,
    ControlOp::AiAsk,
    ControlOp::McpManage,
];

/// Largest payload accepted (a workspace layout plus envelope).
const MAX_PAYLOAD_BYTES: usize = 2 * 1024 * 1024;

/// The allow-listed op of `op`.
///
/// # Errors
///
/// `InvalidArgument { field: "op" }` for any other op.
pub fn utility_op(op: &str) -> Result<ControlOp, IpcError> {
    ControlOp::from_op(op)
        .filter(|o| UTILITY_OPS.contains(o))
        .ok_or_else(|| IpcError::invalid_argument("op", "not a utility op"))
}

/// Forwards a utility op (`payloadJson` is the op's JSON payload) and returns the host's
/// JSON answer.
///
/// # Errors
///
/// `InvalidArgument` (op not allow-listed, payload not JSON or too large), or the host
/// call's error (`IpcError::Host` codes such as `HOST_UNAVAILABLE`, `INVALID_ARGUMENT`).
#[tauri::command]
#[specta::specta]
pub async fn host_utility_call(
    state: State<'_, AppState>,
    op: String,
    payload_json: String,
) -> Result<String, IpcError> {
    let op = utility_op(&op)?;
    if payload_json.len() > MAX_PAYLOAD_BYTES {
        return Err(IpcError::invalid_argument("payloadJson", "too large"));
    }
    let payload: serde_json::Value = serde_json::from_str(&payload_json)
        .map_err(|_| IpcError::invalid_argument("payloadJson", "not JSON"))?;
    let answer: serde_json::Value = state.host.call(op, &payload).await?;
    serde_json::to_string(&answer).map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allow_listed_ops_pass() {
        assert_eq!(utility_op("user.state").ok(), Some(ControlOp::UserState));
        assert_eq!(utility_op("app.info").ok(), Some(ControlOp::AppInfo));
        assert_eq!(
            utility_op("prices.import").ok(),
            Some(ControlOp::PricesImport)
        );
        assert_eq!(
            utility_op("company.data").ok(),
            Some(ControlOp::CompanyData)
        );
        assert_eq!(
            utility_op("portfolio.write").ok(),
            Some(ControlOp::PortfolioWrite)
        );
        assert_eq!(
            utility_op("portfolio.board").ok(),
            Some(ControlOp::PortfolioBoard)
        );
        assert_eq!(utility_op("ai.ask").ok(), Some(ControlOp::AiAsk));
        for refused in [
            "vault.lock",
            "host.shutdown",
            "vault.put_secret",
            "nope",
            "",
        ] {
            assert!(utility_op(refused).is_err(), "{refused}");
        }
    }
}
