//! Fund and FII datasets of `fetch_dataset_arrow` (parity batch L), served by the host's
//! `market.funds` op (Rule S4: the host owns the data; this module only validates, routes
//! and encodes Arrow).
//!
//! The dataset is `funds.<board>` (`funds.fii`, `funds.fflow`, …); the key is the board's
//! key (a ticker, CNPJ, index code or `*`). The `table` param picks which of the answer's
//! tables becomes the batch (default: the first one); every other param is forwarded to
//! the host. The schema metadata `sentinel.status` carries the source state, the answer's
//! `notes`, `refreshing` and the names of every table in the answer.

use std::collections::BTreeMap;

use arrow_array::RecordBatch;
use sentinel_core::shp1::{ControlOp, FundsReq, FundsResp, FundsTableDto, FUNDS_BOARDS};

use crate::arrow_ipc::encode_stream;
use crate::commands::derivs::{as_of, batch, f64s, protocol, source_json, utf8};
use crate::commands::storage::DatasetArrowArgs;
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

/// Dataset prefix of the fund boards.
pub const FUNDS_PREFIX: &str = "funds.";

/// The board a `funds.<board>` dataset names, if it is one.
#[must_use]
pub fn funds_board(dataset: &str) -> Option<&'static str> {
    let board = dataset.strip_prefix(FUNDS_PREFIX)?;
    FUNDS_BOARDS.iter().copied().find(|b| *b == board)
}

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_funds_dataset(dataset: &str) -> bool {
    funds_board(dataset).is_some()
}

/// The host request for a `funds.<board>` dataset and the table to return.
///
/// # Errors
///
/// `INVALID_ARGUMENT` for an unknown dataset, a bad key, param or `asOfUtc`.
pub fn funds_request(args: &DatasetArrowArgs) -> Result<(FundsReq, Option<String>), IpcError> {
    let board = funds_board(&args.dataset)
        .ok_or_else(|| IpcError::invalid_argument("dataset", "unknown fund board"))?;
    let mut params: BTreeMap<String, String> = args.params.clone();
    let table = params
        .remove("table")
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
    let req = FundsReq {
        board: board.to_owned(),
        key: args.key.trim().to_owned(),
        params,
        as_of: as_of(args)?,
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("key", "bad key or parameter"))?;
    Ok((req, table))
}

fn table_batch(
    table: Option<&FundsTableDto>,
    status: &serde_json::Value,
    personal: bool,
) -> Result<RecordBatch, IpcError> {
    let Some(table) = table.filter(|t| !t.columns.is_empty()) else {
        // No table (an unavailable / pending answer): an empty batch that still carries
        // the status metadata.
        let one = batch(vec![f64s("_", vec![None])], status, personal)?;
        let schema = arrow_schema::Schema::new(Vec::<arrow_schema::Field>::new())
            .with_metadata(one.schema().metadata().clone());
        return RecordBatch::try_new_with_options(
            std::sync::Arc::new(schema),
            Vec::new(),
            &arrow_array::RecordBatchOptions::new().with_row_count(Some(0)),
        )
        .map_err(|_| protocol());
    };
    let rows = table.rows();
    let columns = table
        .columns
        .iter()
        .map(|c| {
            if let Some(text) = &c.text {
                utf8(
                    &c.name,
                    (0..rows)
                        .map(|i| text.get(i).and_then(|v| v.as_deref()))
                        .collect(),
                )
            } else {
                f64s(&c.name, (0..rows).map(|i| c.num_at(i)).collect())
            }
        })
        .collect();
    batch(columns, status, personal)
}

/// The batch of one answer: the chosen table plus the status metadata.
///
/// # Errors
///
/// `INVALID_ARGUMENT` when `table` names a table the answer does not have (and the answer
/// has tables); `HOST_PROTOCOL` if Arrow rejects the columns.
pub fn funds_batch(resp: &FundsResp, table: Option<&str>) -> Result<RecordBatch, IpcError> {
    let names: Vec<&str> = resp.tables.iter().map(|t| t.name.as_str()).collect();
    let chosen = match table {
        Some(name) => match resp.table(name) {
            Some(t) => Some(t),
            None if resp.tables.is_empty() => None,
            None => return Err(IpcError::invalid_argument("table", "not in this answer")),
        },
        None => resp.tables.first(),
    };
    let mut status = source_json(&resp.source);
    if let Some(obj) = status.as_object_mut() {
        obj.insert("refreshing".into(), resp.refreshing.into());
        obj.insert("board".into(), resp.board.clone().into());
        obj.insert("key".into(), resp.key.clone().into());
        obj.insert("tables".into(), names.into());
        obj.insert("table".into(), chosen.map(|t| t.name.clone()).into());
        obj.insert(
            "notes".into(),
            serde_json::to_value(&resp.notes).unwrap_or_default(),
        );
    }
    table_batch(chosen, &status, resp.source.personal_use)
}

/// Serves one `funds.<board>` dataset.
///
/// # Errors
///
/// Request validation errors, the host call's error, or `HOST_PROTOCOL` for a malformed
/// answer.
pub async fn funds_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let (req, table) = funds_request(args)?;
    let resp: FundsResp = host.call(ControlOp::MarketFunds, &req).await?;
    resp.validate().map_err(|_| protocol())?;
    if resp.board != req.board {
        return Err(protocol());
    }
    let out = funds_batch(&resp, table.as_deref())?;
    encode_stream(&out).map_err(|_| protocol())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use arrow_array::{Array, Float64Array, StringArray};
    use sentinel_core::shp1::{FundsTableBuilder, IndexRowState, MonitorSourceDto};

    fn args(dataset: &str, key: &str, params: &[(&str, &str)]) -> DatasetArrowArgs {
        DatasetArrowArgs {
            dataset: dataset.into(),
            key: key.into(),
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            as_of_utc: Some("2026-12-10T15:00:00Z".into()),
        }
    }

    fn resp() -> FundsResp {
        let (req, _) = funds_request(&args("funds.fii", "HGLG11", &[])).unwrap();
        let mut r = FundsResp::empty(
            &req,
            MonitorSourceDto {
                state: IndexRowState::Live,
                reason: None,
                source: Some("brapi".into()),
                personal_use: false,
                known_at: Some("2026-12-10T14:00:00Z".into()),
                delay_minutes: None,
            },
        );
        r.tables.push(
            FundsTableBuilder::new("profile")
                .text("symbol", vec![Some("HGLG11".into())])
                .num("dy_12m", vec![Some(0.087)])
                .build(),
        );
        r.tables.push(
            FundsTableBuilder::new("dividends")
                .num("rate", vec![Some(1.1), None])
                .build(),
        );
        r.notes.insert("property_count".into(), "36".into());
        r
    }

    #[test]
    fn datasets_are_the_known_boards() {
        assert!(is_funds_dataset("funds.fii"));
        assert!(is_funds_dataset("funds.crowd"));
        assert!(!is_funds_dataset("funds.nope"));
        assert!(!is_funds_dataset("fii"));
    }

    #[test]
    fn table_param_is_split_from_forwarded_params() {
        let (req, table) = funds_request(&args(
            "funds.fflow",
            "*",
            &[("table", "top_in"), ("window", "3")],
        ))
        .unwrap();
        assert_eq!(req.board, "fflow");
        assert_eq!(table.as_deref(), Some("top_in"));
        assert_eq!(req.params.get("window").map(String::as_str), Some("3"));
        assert!(!req.params.contains_key("table"));
        assert!(funds_request(&args("funds.fii", "bad key!", &[])).is_err());
    }

    #[test]
    fn batch_picks_the_table_and_carries_status() {
        let r = resp();
        let first = funds_batch(&r, None).unwrap();
        assert_eq!(first.num_columns(), 2);
        let sym = first
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        assert_eq!(sym.value(0), "HGLG11");
        let status: serde_json::Value =
            serde_json::from_str(first.schema().metadata().get("sentinel.status").unwrap())
                .unwrap();
        assert_eq!(status["table"], "profile");
        assert_eq!(status["tables"][1], "dividends");
        assert_eq!(status["notes"]["property_count"], "36");
        let div = funds_batch(&r, Some("dividends")).unwrap();
        let rate = div
            .column(0)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert_eq!(rate.len(), 2);
        assert!(rate.is_null(1));
        assert!(funds_batch(&r, Some("missing")).is_err());
    }
}
