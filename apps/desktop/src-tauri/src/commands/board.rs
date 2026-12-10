//! Batch K boards of `fetch_dataset_arrow` (PersonalBB parity: `COMM`, `CT`, `CFVL`,
//! `FUTOPT`, `OPTA`, `VXC`, `DSET`, `DEFI`, `COT`, `FG`), served by the host's
//! `market.board` op (Rule S4: the host owns the data; this module only validates,
//! routes and encodes Arrow).
//!
//! Dataset `board.<board>`, key = the board's subject (`*` = default), param `table` =
//! which named table of the answer to encode (default: the first); every other param is
//! forwarded to the board. The schema metadata `sentinel.status` carries the source
//! state, `refreshing`, the answer's `notes` and the names of its `tables`.

use arrow_array::RecordBatch;
use sentinel_core::shp1::{BoardReq, BoardResp, BoardTableDto, ControlOp, BOARDS};
use serde_json::Value;

use crate::arrow_ipc::encode_stream;
use crate::commands::derivs::{as_of, batch, f64s, protocol, source_json, utf8};
use crate::commands::storage::DatasetArrowArgs;
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

/// Dataset prefix.
pub const BOARD_PREFIX: &str = "board.";
/// The request parameter that picks a table (never forwarded).
pub const TABLE_PARAM: &str = "table";

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_board_dataset(dataset: &str) -> bool {
    dataset
        .strip_prefix(BOARD_PREFIX)
        .is_some_and(|b| BOARDS.contains(&b))
}

/// The host request of a `board.*` dataset and the table it asks for.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn board_request(args: &DatasetArrowArgs) -> Result<(BoardReq, Option<String>), IpcError> {
    let board = args
        .dataset
        .strip_prefix(BOARD_PREFIX)
        .filter(|b| BOARDS.contains(b))
        .ok_or_else(|| IpcError::invalid_argument("dataset", "unknown board"))?;
    let mut params = args.params.clone();
    let table = params
        .remove(TABLE_PARAM)
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
    params.retain(|_, v| !v.trim().is_empty());
    let req = BoardReq {
        board: board.to_owned(),
        key: if args.key.trim().is_empty() {
            "*".to_owned()
        } else {
            args.key.trim().to_owned()
        },
        params,
        as_of: as_of(args)?,
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("key", "bad board key or params"))?;
    if table
        .as_deref()
        .is_some_and(|t| !sentinel_core::shp1::is_board_name(t))
    {
        return Err(IpcError::invalid_argument(TABLE_PARAM, "bad table name"));
    }
    Ok((req, table))
}

/// Serves a `board.*` dataset through the host.
///
/// # Errors
///
/// `InvalidArgument`, or the host call's error (`IpcError::Host`, `NotReady`).
pub async fn board_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let (req, table) = board_request(args)?;
    let resp: BoardResp = host.call(ControlOp::MarketBoard, &req).await?;
    resp.validate().map_err(|_| protocol())?;
    let out = board_batch(&resp, table.as_deref())?;
    encode_stream(&out).map_err(|_| protocol())
}

/// One table of a board answer as an Arrow batch (no columns when the answer has no such
/// table), with the answer's status, notes and table names in the metadata.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn board_batch(resp: &BoardResp, table: Option<&str>) -> Result<RecordBatch, IpcError> {
    let mut st = source_json(&resp.source);
    let picked: Option<&BoardTableDto> = match table {
        Some(name) => resp.tables.iter().find(|t| t.name == name),
        None => resp.tables.first(),
    };
    if let Some(obj) = st.as_object_mut() {
        obj.insert("refreshing".into(), resp.refreshing.into());
        obj.insert("board".into(), resp.board.clone().into());
        obj.insert("key".into(), resp.key.clone().into());
        obj.insert(
            "notes".into(),
            Value::Object(
                resp.notes
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect(),
            ),
        );
        obj.insert(
            "tables".into(),
            resp.tables
                .iter()
                .map(|t| Value::String(t.name.clone()))
                .collect(),
        );
        obj.insert("table".into(), picked.map(|t| t.name.clone()).into());
    }
    let columns = picked.map_or_else(Vec::new, |t| {
        t.columns
            .iter()
            .map(|c| match (&c.num, &c.text) {
                (Some(n), _) => f64s(&c.name, n.clone()),
                (None, Some(s)) => utf8(&c.name, s.iter().map(Option::as_deref).collect()),
                (None, None) => f64s(&c.name, Vec::new()),
            })
            .collect()
    });
    if columns.is_empty() {
        return empty_batch(&st, resp.source.personal_use);
    }
    batch(columns, &st, resp.source.personal_use)
}

/// A batch with no columns and no rows, carrying only the metadata.
fn empty_batch(status: &Value, personal_use: bool) -> Result<RecordBatch, IpcError> {
    let mut meta = std::collections::HashMap::from([(
        crate::commands::derivs::STATUS_METADATA_KEY.to_owned(),
        status.to_string(),
    )]);
    if personal_use {
        meta.insert(
            sentinel_core::USE_CLASS_METADATA_KEY.to_owned(),
            sentinel_core::PERSONAL_USE_METADATA_VALUE.to_owned(),
        );
    }
    let schema = arrow_schema::Schema::empty().with_metadata(meta);
    RecordBatch::try_new_with_options(
        std::sync::Arc::new(schema),
        Vec::new(),
        &arrow_array::RecordBatchOptions::new().with_row_count(Some(0)),
    )
    .map_err(|_| protocol())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::collections::BTreeMap;

    use sentinel_core::shp1::{BoardColumnDto, IndexRowState, MonitorSourceDto};

    use super::*;
    use crate::commands::derivs::STATUS_METADATA_KEY;

    const AS_OF: &str = "2026-12-10T12:00:00Z";

    fn args(dataset: &str, key: &str, params: &[(&str, &str)]) -> DatasetArrowArgs {
        DatasetArrowArgs {
            dataset: dataset.into(),
            key: key.into(),
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            as_of_utc: Some(AS_OF.into()),
        }
    }

    #[test]
    fn requests_pick_the_board_and_strip_the_table() {
        assert!(is_board_dataset("board.comm"));
        assert!(!is_board_dataset("board.nope"));
        let (req, table) = board_request(&args(
            "board.cot",
            "067651",
            &[("table", "history"), ("class", "MM"), ("window", "")],
        ))
        .unwrap();
        assert_eq!(req.board, "cot");
        assert_eq!(table.as_deref(), Some("history"));
        assert_eq!(req.params.len(), 1);
        assert_eq!(
            board_request(&args("board.fg", "", &[])).unwrap().0.key,
            "*"
        );
        assert!(board_request(&args("board.comm", "*", &[("Bad-Name", "x")])).is_err());
        assert!(board_request(&args("board.comm", "*", &[("table", "Bad!")])).is_err());
        assert!(board_request(&args("board.xyz", "*", &[])).is_err());
    }

    #[test]
    fn a_table_encodes_with_notes_and_table_names() {
        let resp = BoardResp {
            board: "vxc".into(),
            key: "*".into(),
            source: MonitorSourceDto {
                state: IndexRowState::Live,
                reason: None,
                source: Some("cboe".into()),
                personal_use: false,
                known_at: Some(AS_OF.into()),
                delay_minutes: None,
            },
            refreshing: false,
            notes: BTreeMap::from([("m1".to_owned(), "18.000".to_owned())]),
            tables: vec![
                BoardTableDto {
                    name: "curve".into(),
                    columns: vec![
                        BoardColumnDto::text("contract", vec![Some("VX Dec".into())]),
                        BoardColumnDto::num("settle", vec![Some(18.0)]),
                    ],
                },
                BoardTableDto {
                    name: "history".into(),
                    columns: vec![BoardColumnDto::num("m1", vec![Some(1.0), None])],
                },
            ],
        };
        let b = board_batch(&resp, None).unwrap();
        assert_eq!((b.num_rows(), b.num_columns()), (1, 2));
        let schema = b.schema();
        let meta = &schema.metadata()[STATUS_METADATA_KEY];
        assert!(meta.contains("\"m1\":\"18.000\""));
        assert!(meta.contains("\"tables\":[\"curve\",\"history\"]"));
        assert_eq!(board_batch(&resp, Some("history")).unwrap().num_rows(), 2);
        assert_eq!(board_batch(&resp, Some("none")).unwrap().num_columns(), 0);
    }
}
