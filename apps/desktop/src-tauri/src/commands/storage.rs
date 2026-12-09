//! Storage health and the binary Arrow analytical commands (SPEC-0006 §4.4; Rules S3, D3,
//! D4). Results travel as Arrow IPC stream bytes in a `tauri::ipc::Response`, never JSON.

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Response;
use tauri::State;

use sentinel_core::{ohlcv_arrow_schema, Figi, PointInTimeQuery, PriceAdjustmentMode, SeriesId};
use sentinel_storage::export_batch_to_arrow_ipc;

use crate::arrow_ipc::schema_only_stream;
use crate::datahub::clock::to_ns;
use crate::ipc_error::IpcError;
use crate::state::{AppState, StorageHandles};

const MAX_TIMESTAMP_LEN: usize = 64;

/// Storage readiness (no filesystem paths, Rule S5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StorageHealthDto {
    pub analytical_ready: bool,
    pub state_ready: bool,
    pub vault_unlocked: bool,
    pub duckdb_memory_limit_mb: Option<u32>,
}

/// Price adjustment mode on the wire (`"Raw"`, `"SplitAdjusted"`, `"TotalReturn"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum PriceAdjustmentModeDto {
    Raw,
    SplitAdjusted,
    TotalReturn,
}

impl From<PriceAdjustmentModeDto> for PriceAdjustmentMode {
    fn from(mode: PriceAdjustmentModeDto) -> Self {
        match mode {
            PriceAdjustmentModeDto::Raw => Self::Raw,
            PriceAdjustmentModeDto::SplitAdjusted => Self::SplitAdjusted,
            PriceAdjustmentModeDto::TotalReturn => Self::TotalReturn,
        }
    }
}

/// Arguments of `fetch_ohlcv_arrow` (the A2 `'ohlcv'` query; ns bounds as decimal strings).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OhlcvArrowArgs {
    pub figi: String,
    pub start_ns: String,
    pub end_ns: String,
    pub mode: PriceAdjustmentModeDto,
    pub as_of_utc: String,
}

/// Arguments of `fetch_macro_pit_arrow` (the A2 `'macro_pit'` query).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MacroPitArrowArgs {
    pub series_id: String,
    pub as_of_utc: String,
    pub include_preliminary: bool,
}

/// Parses `^-?[0-9]{1,19}$` into an `i64`.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for any other shape or an out-of-range value.
pub fn parse_ns(field: &str, value: &str) -> Result<i64, IpcError> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || digits.len() > 19 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(IpcError::invalid_argument(
            field,
            "must match ^-?[0-9]{1,19}$",
        ));
    }
    value
        .parse::<i64>()
        .map_err(|_| IpcError::invalid_argument(field, "out of the i64 range"))
}

/// Parses an RFC 3339 instant (with `Z` or an explicit offset).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] when empty, too long or not RFC 3339 with an offset.
pub fn parse_as_of(field: &str, value: &str) -> Result<jiff::Timestamp, IpcError> {
    if value.is_empty() || value.len() > MAX_TIMESTAMP_LEN {
        return Err(IpcError::invalid_argument(
            field,
            "required RFC 3339 timestamp",
        ));
    }
    value
        .parse::<jiff::Timestamp>()
        .map_err(|_| IpcError::invalid_argument(field, "must be RFC 3339 with Z or an offset"))
}

/// Arrow IPC stream of raw OHLCV bars for `args` that were complete at `asOfUtc`
/// (`known_at_ns <= asOfUtc`, Rule D3; SPEC-0006 A3). `startNs`/`endNs` bound the bar label.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for malformed inputs, [`IpcError::AdjustmentUnavailable`]
/// for adjusted modes (no corporate-action reader in storage yet), [`IpcError::NotReady`]
/// before storage is open, [`IpcError::Storage`] on a read failure.
pub async fn ohlcv_arrow_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &OhlcvArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let figi = Figi::parse(&args.figi)
        .map_err(|_| IpcError::invalid_argument("figi", "not a valid FIGI"))?;
    let start = parse_ns("startNs", &args.start_ns)?;
    let end = parse_ns("endNs", &args.end_ns)?;
    if start > end {
        return Err(IpcError::invalid_argument(
            "startNs",
            "must not exceed endNs",
        ));
    }
    let as_of_ns = to_ns(parse_as_of("asOfUtc", &args.as_of_utc)?);
    if args.mode != PriceAdjustmentModeDto::Raw {
        // Needs `AnalyticalStore::query_corporate_actions` (storage amendment request).
        return Err(IpcError::AdjustmentUnavailable);
    }
    let storage = storage?;
    if as_of_ns < start {
        return schema_only_stream(&ohlcv_arrow_schema())
            .map_err(|_| IpcError::internal("arrow_encode"));
    }
    // A bar's label precedes its knowable instant, so `as_of` also bounds the label range.
    let end = end.min(as_of_ns);
    let batch = storage
        .analytical
        .query_raw_ohlcv_arrow(&figi, start, end, as_of_ns)
        .await?;
    Ok(export_batch_to_arrow_ipc(&batch).await?)
}

/// Arrow IPC stream of a point-in-time macro series (`asOfUtc` is mandatory, Rule D3).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for a malformed series id or a missing / malformed
/// `asOfUtc`, [`IpcError::NotReady`] before storage is open, [`IpcError::Storage`] on a
/// read failure.
pub async fn macro_pit_arrow_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &MacroPitArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let series_id = SeriesId::new(args.series_id.as_str())
        .map_err(|_| IpcError::invalid_argument("seriesId", "not a valid series id"))?;
    let as_of_date = parse_as_of("asOfUtc", &args.as_of_utc)?;
    let storage = storage?;
    let query = PointInTimeQuery {
        series_id,
        as_of_date,
        start_observation: None,
        end_observation: None,
        include_preliminary: args.include_preliminary,
    };
    let batch = storage.analytical.query_macro_pit_arrow(&query).await?;
    Ok(export_batch_to_arrow_ipc(&batch).await?)
}

/// Raw OHLCV as Arrow IPC (binary command).
///
/// # Errors
///
/// See [`ohlcv_arrow_bytes`].
#[tauri::command]
pub async fn fetch_ohlcv_arrow(
    state: State<'_, AppState>,
    args: OhlcvArrowArgs,
) -> Result<Response, IpcError> {
    ohlcv_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
}

/// Point-in-time macro series as Arrow IPC (binary command).
///
/// # Errors
///
/// See [`macro_pit_arrow_bytes`].
#[tauri::command]
pub async fn fetch_macro_pit_arrow(
    state: State<'_, AppState>,
    args: MacroPitArrowArgs,
) -> Result<Response, IpcError> {
    macro_pit_arrow_bytes(state.storage(), &args)
        .await
        .map(Response::new)
}

/// Storage readiness, without paths.
///
/// # Errors
///
/// Never fails today; the `Result` keeps the wire contract stable.
#[tauri::command]
#[specta::specta]
pub async fn get_storage_health(state: State<'_, AppState>) -> Result<StorageHealthDto, IpcError> {
    // SPEC-0006 A4.1.4: from the host's last heartbeat (a test may attach a local vault).
    let vault_unlocked = state.host.status().vault_unlocked || state.vault.read().await.is_some();
    let Some(handles) = state.storage.get() else {
        return Ok(StorageHealthDto {
            analytical_ready: false,
            state_ready: false,
            vault_unlocked,
            duckdb_memory_limit_mb: None,
        });
    };
    let limit = handles.analytical.effective_memory_limit_bytes().await;
    Ok(StorageHealthDto {
        analytical_ready: limit.is_ok(),
        state_ready: true,
        vault_unlocked,
        duckdb_memory_limit_mb: limit
            .ok()
            .map(|bytes| u32::try_from(bytes / 1_000_000).unwrap_or(u32::MAX)),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn ns_bounds_follow_the_decimal_grammar() {
        assert_eq!(parse_ns("startNs", "0"), Ok(0));
        assert_eq!(parse_ns("startNs", "-12"), Ok(-12));
        assert_eq!(parse_ns("startNs", "9223372036854775807"), Ok(i64::MAX));
        for bad in [
            "",
            "-",
            "+1",
            "1.0",
            "1e9",
            " 1",
            "12345678901234567890",
            "9223372036854775808",
            "0x10",
        ] {
            assert!(
                matches!(
                    parse_ns("startNs", bad),
                    Err(IpcError::InvalidArgument { .. })
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn as_of_requires_an_offset() {
        assert!(parse_as_of("asOfUtc", "2026-01-02T03:04:05Z").is_ok());
        assert!(parse_as_of("asOfUtc", "2026-01-02T03:04:05-03:00").is_ok());
        for bad in ["", "2026-01-02", "2026-01-02T03:04:05", "yesterday"] {
            assert!(parse_as_of("asOfUtc", bad).is_err(), "{bad}");
        }
    }
}
