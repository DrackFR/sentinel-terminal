//! Market-monitor datasets of `fetch_dataset_arrow` (SPEC-0021 Amendment A2, SPEC-0011
//! §4.8.4 Amendment): `mkt.index_snapshot` and `mkt.bars_sparse` for the universe
//! `WEI.CASH`, served by the host's `market.index_snapshot` op (Rule S4: the host owns
//! the data; this module only routes and encodes Arrow).

use std::collections::HashMap;
use std::sync::Arc;

use arrow_array::{
    ArrayRef, BooleanArray, Float64Array, RecordBatch, StringArray, TimestampNanosecondArray,
    UInt32Array,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use sentinel_core::shp1::{
    ControlOp, IndexRowState, IndexSnapshotReq, IndexSnapshotResp, UNIVERSE_WEI_CASH,
};
use sentinel_core::{PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY};

use crate::arrow_ipc::encode_stream;
use crate::commands::storage::{parse_as_of, DatasetArrowArgs};
use crate::datahub::clock::to_ns;
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

/// One row per index: level, session and reference closes, provenance and state.
pub const DATASET_INDEX_SNAPSHOT: &str = "mkt.index_snapshot";
/// Batched sparkline closes (`instrument`, `ts_ns`, `close`; SPEC-0021 §4.2).
pub const DATASET_BARS_SPARSE: &str = "mkt.bars_sparse";
/// Market datasets this module serves.
pub const MARKET_DATASETS: [&str; 2] = [DATASET_INDEX_SNAPSHOT, DATASET_BARS_SPARSE];
/// Per-row `use_class` of an official source.
const OFFICIAL: &str = "official";

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_market_dataset(dataset: &str) -> bool {
    MARKET_DATASETS.contains(&dataset)
}

/// Validates the arguments: `asOfUtc` (D3), the `WEI.CASH` key and no params.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn snapshot_request(args: &DatasetArrowArgs) -> Result<IndexSnapshotReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    if args.key != UNIVERSE_WEI_CASH {
        return Err(IpcError::invalid_argument("key", "must be WEI.CASH"));
    }
    if let Some(name) = args
        .params
        .keys()
        .find(|k| !matches!(k.as_str(), "interval" | "sessions"))
    {
        return Err(IpcError::invalid_argument(name, "unknown parameter"));
    }
    Ok(IndexSnapshotReq {
        universe: UNIVERSE_WEI_CASH.to_owned(),
        as_of: as_of.to_string(),
    })
}

/// Serves a market dataset through the host.
///
/// # Errors
///
/// `InvalidArgument`, or the host call's error (`IpcError::Host`, `NotReady`).
pub async fn market_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let req = snapshot_request(args)?;
    let resp: IndexSnapshotResp = host.call(ControlOp::MarketIndexSnapshot, &req).await?;
    resp.validate()
        .map_err(|_| IpcError::host("HOST_PROTOCOL"))?;
    let batch = if args.dataset == DATASET_BARS_SPARSE {
        bars_sparse_batch(&resp)?
    } else {
        index_snapshot_batch(&resp)?
    };
    encode_stream(&batch).map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

fn state_name(state: IndexRowState) -> &'static str {
    match state {
        IndexRowState::Live => "live",
        IndexRowState::Eod => "eod",
        IndexRowState::Pending => "pending",
        IndexRowState::Unavailable => "unavailable",
    }
}

fn rfc_ns(value: Option<&str>) -> Option<i64> {
    value
        .and_then(|v| v.parse::<jiff::Timestamp>().ok())
        .map(to_ns)
}

fn ts_ns() -> DataType {
    DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()))
}

/// The `mkt.index_snapshot` batch. Personal-use rows are labelled per row
/// (`use_class`) and, when any row is, on the schema (`sentinel.use_class`).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn index_snapshot_batch(resp: &IndexSnapshotResp) -> Result<RecordBatch, IpcError> {
    let rows = &resp.rows;
    let f64_col = |get: fn(&sentinel_core::shp1::IndexSnapshotRowDto) -> Option<f64>| -> ArrayRef {
        Arc::new(rows.iter().map(get).collect::<Float64Array>())
    };
    let columns: Vec<(Field, ArrayRef)> = vec![
        (
            Field::new("instrument", DataType::Utf8, false),
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.index_id.as_str()),
            )),
        ),
        (
            Field::new("source", DataType::Utf8, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.source.as_deref())
                    .collect::<StringArray>(),
            ),
        ),
        (
            Field::new("use_class", DataType::Utf8, false),
            Arc::new(StringArray::from_iter_values(rows.iter().map(|r| {
                if r.personal_use {
                    PERSONAL_USE_METADATA_VALUE
                } else {
                    OFFICIAL
                }
            }))),
        ),
        (
            Field::new("state", DataType::Utf8, false),
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| state_name(r.state)),
            )),
        ),
        (
            Field::new("reason", DataType::Utf8, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.reason.as_deref())
                    .collect::<StringArray>(),
            ),
        ),
        (
            Field::new("last", DataType::Float64, true),
            f64_col(|r| r.last),
        ),
        (
            Field::new("last_ns", ts_ns(), true),
            Arc::new(
                rows.iter()
                    .map(|r| rfc_ns(r.last_at.as_deref()))
                    .collect::<TimestampNanosecondArray>()
                    .with_timezone("UTC"),
            ),
        ),
        (
            Field::new("session_date", DataType::Utf8, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.session_date.as_deref())
                    .collect::<StringArray>(),
            ),
        ),
        (
            Field::new("prev_close", DataType::Float64, true),
            f64_col(|r| r.prev_close),
        ),
        (
            Field::new("open", DataType::Float64, true),
            f64_col(|r| r.open),
        ),
        (
            Field::new("day_high", DataType::Float64, true),
            f64_col(|r| r.day_high),
        ),
        (
            Field::new("day_low", DataType::Float64, true),
            f64_col(|r| r.day_low),
        ),
        (
            Field::new("ytd_base", DataType::Float64, true),
            f64_col(|r| r.ytd_base),
        ),
        (
            Field::new("close_5d", DataType::Float64, true),
            f64_col(|r| r.close_5d),
        ),
        (
            Field::new("close_1m", DataType::Float64, true),
            f64_col(|r| r.close_1m),
        ),
        (
            Field::new("close_3m", DataType::Float64, true),
            f64_col(|r| r.close_3m),
        ),
        (
            Field::new("close_1y", DataType::Float64, true),
            f64_col(|r| r.close_1y),
        ),
        (
            Field::new("vol_30d", DataType::Float64, true),
            f64_col(|r| r.vol_30d),
        ),
        (
            Field::new("delay_min", DataType::UInt32, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.delay_minutes)
                    .collect::<UInt32Array>(),
            ),
        ),
        (
            Field::new("known_at_ns", ts_ns(), true),
            Arc::new(
                rows.iter()
                    .map(|r| rfc_ns(r.known_at.as_deref()))
                    .collect::<TimestampNanosecondArray>()
                    .with_timezone("UTC"),
            ),
        ),
        (
            Field::new("spark_interval", DataType::Utf8, true),
            Arc::new(
                rows.iter()
                    .map(|r| r.spark_interval.as_deref())
                    .collect::<StringArray>(),
            ),
        ),
        (
            Field::new("refreshing", DataType::Boolean, false),
            Arc::new(BooleanArray::from(vec![resp.refreshing; rows.len()])),
        ),
    ];
    let (fields, arrays): (Vec<Field>, Vec<ArrayRef>) = columns.into_iter().unzip();
    let mut schema = Schema::new(fields);
    if rows.iter().any(|r| r.personal_use) {
        schema = schema.with_metadata(HashMap::from([(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        )]));
    }
    RecordBatch::try_new(Arc::new(schema), arrays).map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

/// The `mkt.bars_sparse` batch: every row's sparkline closes, oldest first.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn bars_sparse_batch(resp: &IndexSnapshotResp) -> Result<RecordBatch, IpcError> {
    let points = resp
        .rows
        .iter()
        .flat_map(|r| r.spark.iter().map(move |p| (r.index_id.as_str(), p)));
    let (mut instrument, mut ts, mut close) = (Vec::new(), Vec::new(), Vec::new());
    for (id, p) in points {
        instrument.push(id);
        ts.push(p.at.saturating_mul(1_000_000_000));
        close.push(p.close);
    }
    let schema = Schema::new(vec![
        Field::new("instrument", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("close", DataType::Float64, false),
    ]);
    RecordBatch::try_new(
        Arc::new(schema),
        vec![
            Arc::new(StringArray::from(instrument)),
            Arc::new(arrow_array::Int64Array::from(ts)),
            Arc::new(Float64Array::from(close)),
        ],
    )
    .map_err(|_| IpcError::host("HOST_PROTOCOL"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use arrow_array::Array;
    use sentinel_core::shp1::{IndexSnapshotRowDto, SparkPointDto};

    fn row(id: &str, personal: bool) -> IndexSnapshotRowDto {
        IndexSnapshotRowDto {
            index_id: id.to_owned(),
            state: if personal {
                IndexRowState::Live
            } else {
                IndexRowState::Unavailable
            },
            source: personal.then(|| "yahoo".to_owned()),
            personal_use: personal,
            reason: (!personal).then(|| "NO_SOURCE".to_owned()),
            last: personal.then_some(6_000.0),
            last_at: personal.then(|| "2026-12-08T17:45:00Z".to_owned()),
            session_date: personal.then(|| "2026-12-08".to_owned()),
            prev_close: personal.then_some(5_950.0),
            open: None,
            day_high: None,
            day_low: None,
            ytd_base: personal.then_some(5_500.0),
            close_5d: None,
            close_1m: None,
            close_3m: None,
            close_1y: None,
            vol_30d: None,
            delay_minutes: personal.then_some(0),
            known_at: personal.then(|| "2026-12-08T18:00:00Z".to_owned()),
            spark_interval: personal.then(|| "15m".to_owned()),
            spark: if personal {
                vec![
                    SparkPointDto {
                        at: 1_765_200_000,
                        close: 5_990.0,
                    },
                    SparkPointDto {
                        at: 1_765_200_900,
                        close: 5_991.0,
                    },
                ]
            } else {
                Vec::new()
            },
        }
    }

    fn args(dataset: &str, key: &str, as_of: Option<&str>) -> DatasetArrowArgs {
        DatasetArrowArgs {
            dataset: dataset.to_owned(),
            key: key.to_owned(),
            params: std::collections::BTreeMap::new(),
            as_of_utc: as_of.map(str::to_owned),
        }
    }

    #[test]
    fn requests_need_the_universe_and_a_cutoff() {
        let at = Some("2026-12-08T18:00:00Z");
        assert!(matches!(
            snapshot_request(&args(DATASET_INDEX_SNAPSHOT, "WEI.CASH", None)),
            Err(IpcError::InvalidArgument { field, .. }) if field == "asOfUtc"
        ));
        assert!(matches!(
            snapshot_request(&args(DATASET_INDEX_SNAPSHOT, "WEI.FUT", at)),
            Err(IpcError::InvalidArgument { field, .. }) if field == "key"
        ));
        let mut bad = args(DATASET_BARS_SPARSE, "WEI.CASH", at);
        bad.params.insert("figi".into(), "x".into());
        assert!(snapshot_request(&bad).is_err());
        let ok = snapshot_request(&args(DATASET_BARS_SPARSE, "WEI.CASH", at)).unwrap();
        assert_eq!(ok.universe, "WEI.CASH");
        assert_eq!(ok.as_of, "2026-12-08T18:00:00Z");
        assert!(is_market_dataset("mkt.bars_sparse") && !is_market_dataset("mkt.session_ref"));
    }

    #[test]
    fn snapshot_batch_labels_personal_use_and_keeps_nulls() {
        let resp = IndexSnapshotResp {
            universe: "WEI.CASH".into(),
            refreshing: true,
            rows: vec![row("idx:SPX", true), row("idx:DAX", false)],
        };
        let batch = index_snapshot_batch(&resp).unwrap();
        assert_eq!(batch.num_rows(), 2);
        assert_eq!(
            batch
                .schema()
                .metadata()
                .get(USE_CLASS_METADATA_KEY)
                .map(String::as_str),
            Some(PERSONAL_USE_METADATA_VALUE)
        );
        let text = |name: &str| {
            batch
                .column_by_name(name)
                .unwrap()
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
                .clone()
        };
        assert_eq!(text("use_class").value(0), "personal_use");
        assert_eq!(text("use_class").value(1), "official");
        assert_eq!(text("state").value(1), "unavailable");
        assert_eq!(text("reason").value(1), "NO_SOURCE");
        let last = batch.column_by_name("last").unwrap();
        assert!(last.is_null(1));
        let last_ns = batch
            .column_by_name("last_ns")
            .unwrap()
            .as_any()
            .downcast_ref::<TimestampNanosecondArray>()
            .unwrap();
        assert_eq!(last_ns.value(0), 1_796_751_900_000_000_000);
        // An all-official snapshot carries no personal-use label.
        let official = IndexSnapshotResp {
            universe: "WEI.CASH".into(),
            refreshing: false,
            rows: vec![row("idx:DAX", false)],
        };
        assert!(index_snapshot_batch(&official)
            .unwrap()
            .schema()
            .metadata()
            .is_empty());
    }

    #[test]
    fn bars_sparse_batch_flattens_every_row() {
        let resp = IndexSnapshotResp {
            universe: "WEI.CASH".into(),
            refreshing: false,
            rows: vec![row("idx:SPX", true), row("idx:DAX", false)],
        };
        let batch = bars_sparse_batch(&resp).unwrap();
        assert_eq!(batch.num_rows(), 2);
        assert_eq!(batch.schema().field(1).name(), "ts_ns");
        let ts = batch
            .column(1)
            .as_any()
            .downcast_ref::<arrow_array::Int64Array>()
            .unwrap();
        assert_eq!(ts.value(1), 1_765_200_900_000_000_000);
    }
}
