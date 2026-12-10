//! Markets batch D (SPEC-0011 C2 Amendment, SPEC-0021 A6): the intraday branch of
//! `fetch_ohlcv_arrow` (`GIP`, host op `market.intraday`) and the `rates.curves` dataset of
//! `fetch_dataset_arrow` (`GC`, `WIRP`, host op `market.rates`). Rule S4: the host owns the
//! data; this module only validates, routes and encodes Arrow.
//!
//! - Intraday: the canonical OHLCV columns (`timestamp_ns` Int64 UTC ns, `open` … `volume`
//!   Float64; `volume` nullable) and the schema metadata `sentinel.status` (JSON: state,
//!   reason, source, `personal_use`, `known_at`, `forming`, `interval`, `exchange_tz`).
//!   Display-only bars: nothing is stored.
//! - `rates.curves` (key `GC.US` | `GC.BR` | `WIRP.US` | `WIRP.BR`): one row per point
//!   (`curve_id`, `label`, `years`, `value`, `date`, `change_bp`, and for the `WIRP.BR`
//!   Copom path of SPEC-0030 `move_bp`, `prem_bp`, `note`, `prem_note`, `step25_lo_bp`,
//!   `step25_p_lo`, `step25_p_hi`, `step50_lo_bp`, `step50_p_lo`, `step50_p_hi`); the
//!   per-curve state (plus `hypotheses` and `spread_bp`) and the policy rate ride
//!   `sentinel.status` (JSON `{key, refreshing, policy_rate, policy_label, policy_source,
//!   curves: [...]}`).

use std::collections::HashMap;
use std::sync::Arc;

use arrow_array::{ArrayRef, Float64Array, Int64Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use sentinel_core::shp1::{
    ControlOp, IndexRowState, IntradayReq, IntradayResp, MonitorSourceDto, RatesReq, RatesResp,
    INTRADAY_INTERVALS, RATES_KEYS,
};
use sentinel_core::{Figi, PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY};

use crate::arrow_ipc::encode_stream;
use crate::commands::market::STATUS_METADATA_KEY;
use crate::commands::storage::{parse_as_of, DatasetArrowArgs, OhlcvArrowArgs};
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

/// The yield-curve and implied-policy dataset.
pub const DATASET_RATES_CURVES: &str = "rates.curves";

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_rates_dataset(dataset: &str) -> bool {
    dataset == DATASET_RATES_CURVES
}

/// `true` when an OHLCV request asks for an intraday interval (anything but daily).
#[must_use]
pub fn is_intraday(args: &OhlcvArrowArgs) -> bool {
    args.interval.as_deref().is_some_and(|i| i != "1d")
}

fn protocol() -> IpcError {
    IpcError::host("HOST_PROTOCOL")
}

fn state_name(state: IndexRowState) -> &'static str {
    match state {
        IndexRowState::Live => "live",
        IndexRowState::Eod => "eod",
        IndexRowState::Pending => "pending",
        IndexRowState::Unavailable => "unavailable",
    }
}

fn source_json(s: &MonitorSourceDto) -> serde_json::Map<String, serde_json::Value> {
    let v = serde_json::json!({
        "state": state_name(s.state),
        "reason": s.reason,
        "source": s.source,
        "personal_use": s.personal_use,
        "known_at": s.known_at,
        "delay_minutes": s.delay_minutes,
    });
    v.as_object().cloned().unwrap_or_default()
}

fn batch(
    fields: Vec<Field>,
    arrays: Vec<ArrayRef>,
    status: String,
    personal_use: bool,
) -> Result<RecordBatch, IpcError> {
    let mut meta = HashMap::from([(STATUS_METADATA_KEY.to_owned(), status)]);
    if personal_use {
        meta.insert(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        );
    }
    let schema = Schema::new(fields).with_metadata(meta);
    RecordBatch::try_new(Arc::new(schema), arrays).map_err(|_| protocol())
}

// ------------------------------------------------------------------- intraday

/// Validates an intraday `fetch_ohlcv_arrow` request (C2): `interval` `1m` | `5m` | `15m`,
/// the listing (`ticker` + `exchange`, D1: the host verifies it against the FIGI), `Raw`
/// or `SplitAdjusted` prices (intraday bars are as traded) and `asOfUtc` (D3).
///
/// # Errors
///
/// [`IpcError::NotReady`] `fetch_ohlcv_arrow.interval` for an interval or listing the
/// host cannot serve (the widget keeps its labelled fallback), `InvalidArgument` otherwise,
/// `AdjustmentUnavailable` for total-return prices.
pub fn intraday_request(args: &OhlcvArrowArgs) -> Result<IntradayReq, IpcError> {
    let interval = args.interval.clone().unwrap_or_default();
    let (Some(ticker), Some(exchange)) = (args.ticker.clone(), args.exchange.clone()) else {
        return Err(IpcError::not_ready("fetch_ohlcv_arrow.interval"));
    };
    if !INTRADAY_INTERVALS.contains(&interval.as_str()) {
        return Err(IpcError::not_ready("fetch_ohlcv_arrow.interval"));
    }
    Figi::parse(&args.figi).map_err(|_| IpcError::invalid_argument("figi", "not a valid FIGI"))?;
    let as_of = parse_as_of("asOfUtc", &args.as_of_utc)?;
    if matches!(
        args.mode,
        crate::commands::storage::PriceAdjustmentModeDto::TotalReturn
    ) {
        return Err(IpcError::AdjustmentUnavailable);
    }
    let req = IntradayReq {
        figi: args.figi.clone(),
        ticker: ticker.trim().to_uppercase(),
        exchange: exchange.trim().to_uppercase(),
        interval,
        as_of: as_of.to_string(),
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("ticker", "not a valid listing"))?;
    Ok(req)
}

/// The intraday answer as OHLCV Arrow columns, bars within `[startNs, endNs]`.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn intraday_batch(
    resp: &IntradayResp,
    start_ns: i64,
    end_ns: i64,
) -> Result<RecordBatch, IpcError> {
    let bars: Vec<_> = resp
        .bars
        .iter()
        .filter_map(|b| {
            let ns = b.at.checked_mul(1_000_000_000)?;
            (start_ns..=end_ns).contains(&ns).then_some((ns, b))
        })
        .collect();
    let col = |get: fn(&sentinel_core::shp1::IntradayBarDto) -> f64| -> ArrayRef {
        Arc::new(bars.iter().map(|(_, b)| get(b)).collect::<Float64Array>())
    };
    let mut status = source_json(&resp.source);
    status.insert("forming".into(), resp.forming.into());
    status.insert("interval".into(), resp.interval.clone().into());
    status.insert(
        "exchange_tz".into(),
        resp.exchange_tz
            .clone()
            .map_or(serde_json::Value::Null, Into::into),
    );
    let personal = resp.source.personal_use && !bars.is_empty();
    batch(
        vec![
            Field::new("timestamp_ns", DataType::Int64, false),
            Field::new("open", DataType::Float64, false),
            Field::new("high", DataType::Float64, false),
            Field::new("low", DataType::Float64, false),
            Field::new("close", DataType::Float64, false),
            Field::new("volume", DataType::Float64, true),
        ],
        vec![
            Arc::new(bars.iter().map(|(ns, _)| *ns).collect::<Int64Array>()),
            col(|b| b.open),
            col(|b| b.high),
            col(|b| b.low),
            col(|b| b.close),
            Arc::new(bars.iter().map(|(_, b)| b.volume).collect::<Float64Array>()),
        ],
        serde_json::Value::Object(status).to_string(),
        personal,
    )
}

/// Intraday bars of a listing through the host (`market.intraday`).
///
/// # Errors
///
/// See [`intraday_request`]; the host call's error.
pub async fn intraday_arrow_bytes(
    host: &HostHandle,
    args: &OhlcvArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let req = intraday_request(args)?;
    let start = crate::commands::storage::parse_ns("startNs", &args.start_ns)?;
    let end = crate::commands::storage::parse_ns("endNs", &args.end_ns)?;
    if start > end {
        return Err(IpcError::invalid_argument(
            "startNs",
            "must not exceed endNs",
        ));
    }
    let resp: IntradayResp = host.call(ControlOp::MarketIntraday, &req).await?;
    resp.validate().map_err(|_| protocol())?;
    let batch = intraday_batch(&resp, start, end)?;
    encode_stream(&batch).map_err(|_| protocol())
}

// ---------------------------------------------------------------------- rates

/// `GC.US` | `GC.BR` | `WIRP.US` | `WIRP.BR`, `asOfUtc` (D3), no params.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn rates_request(args: &DatasetArrowArgs) -> Result<RatesReq, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    if let Some(name) = args.params.keys().next() {
        return Err(IpcError::invalid_argument(name, "unknown parameter"));
    }
    if !RATES_KEYS.contains(&args.key.as_str()) {
        return Err(IpcError::invalid_argument(
            "key",
            "must be GC.US, GC.BR, WIRP.US or WIRP.BR",
        ));
    }
    Ok(RatesReq {
        key: args.key.clone(),
        as_of: as_of.to_string(),
    })
}

/// `rates.curves`: one row per curve point.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn rates_batch(resp: &RatesResp) -> Result<RecordBatch, IpcError> {
    let mut curve_id: Vec<&str> = Vec::new();
    let mut label: Vec<&str> = Vec::new();
    let mut years = Vec::new();
    let mut value = Vec::new();
    let mut date: Vec<Option<&str>> = Vec::new();
    let mut change = Vec::new();
    let mut move_bp = Vec::new();
    let mut prem = Vec::new();
    let mut note: Vec<Option<&str>> = Vec::new();
    let mut prem_note: Vec<Option<&str>> = Vec::new();
    // Per grid (25, 50 bp): lower point, P(lower), P(upper).
    let mut steps: [[Vec<Option<f64>>; 3]; 2] = Default::default();
    for c in &resp.curves {
        for p in &c.points {
            curve_id.push(&c.id);
            label.push(&p.label);
            years.push(p.years);
            value.push(p.value);
            date.push(p.date.as_deref());
            change.push(p.change_bp);
            move_bp.push(p.move_bp);
            prem.push(p.prem_bp);
            note.push(p.note.as_deref());
            prem_note.push(p.prem_note.as_deref());
            for (grid, cols) in [25.0, 50.0].iter().zip(steps.iter_mut()) {
                let s = p.steps.iter().find(|s| (s.grid_bp - grid).abs() < 1e-9);
                cols[0].push(s.map(|s| s.lo_bp));
                cols[1].push(s.map(|s| s.p_lo));
                cols[2].push(s.map(|s| s.p_hi));
            }
        }
    }
    let curves: Vec<serde_json::Value> = resp
        .curves
        .iter()
        .map(|c| {
            let mut v = source_json(&c.source);
            v.insert("id".into(), c.id.clone().into());
            v.insert("label".into(), c.label.clone().into());
            v.insert(
                "date".into(),
                c.date.clone().map_or(serde_json::Value::Null, Into::into),
            );
            if !c.hypotheses.is_empty() {
                v.insert("hypotheses".into(), c.hypotheses.clone().into());
            }
            if let Some(s) = c.spread_bp {
                v.insert("spread_bp".into(), s.into());
            }
            serde_json::Value::Object(v)
        })
        .collect();
    let status = serde_json::json!({
        "key": resp.key,
        "refreshing": resp.refreshing,
        "policy_rate": resp.policy_rate,
        "policy_label": resp.policy_label,
        "policy_source": resp.policy_source,
        "curves": curves,
    });
    let personal = resp
        .curves
        .iter()
        .any(|c| c.source.personal_use && c.points.iter().any(|p| p.value.is_some()));
    let mut fields = vec![
        Field::new("curve_id", DataType::Utf8, false),
        Field::new("label", DataType::Utf8, false),
        Field::new("years", DataType::Float64, false),
        Field::new("value", DataType::Float64, true),
        Field::new("date", DataType::Utf8, true),
        Field::new("change_bp", DataType::Float64, true),
        Field::new("move_bp", DataType::Float64, true),
        Field::new("prem_bp", DataType::Float64, true),
        Field::new("note", DataType::Utf8, true),
        Field::new("prem_note", DataType::Utf8, true),
    ];
    let mut arrays: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(curve_id)),
        Arc::new(StringArray::from(label)),
        Arc::new(Float64Array::from(years)),
        Arc::new(Float64Array::from(value)),
        Arc::new(StringArray::from(date)),
        Arc::new(Float64Array::from(change)),
        Arc::new(Float64Array::from(move_bp)),
        Arc::new(Float64Array::from(prem)),
        Arc::new(StringArray::from(note)),
        Arc::new(StringArray::from(prem_note)),
    ];
    for (grid, cols) in ["25", "50"].iter().zip(steps) {
        for (name, col) in ["lo_bp", "p_lo", "p_hi"].iter().zip(cols) {
            fields.push(Field::new(
                format!("step{grid}_{name}"),
                DataType::Float64,
                true,
            ));
            arrays.push(Arc::new(Float64Array::from(col)));
        }
    }
    batch(fields, arrays, status.to_string(), personal)
}

/// Serves `rates.curves` through the host.
///
/// # Errors
///
/// `InvalidArgument`, or the host call's error.
pub async fn rates_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let req = rates_request(args)?;
    let resp: RatesResp = host.call(ControlOp::MarketRates, &req).await?;
    resp.validate().map_err(|_| protocol())?;
    let batch = rates_batch(&resp)?;
    encode_stream(&batch).map_err(|_| protocol())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::commands::storage::PriceAdjustmentModeDto;
    use sentinel_core::shp1::{IntradayBarDto, RateCurveDto, RatePointDto};

    const FIGI: &str = "BBG000BNSZP1";

    fn ohlcv(interval: Option<&str>, listing: bool) -> OhlcvArrowArgs {
        OhlcvArrowArgs {
            figi: FIGI.into(),
            start_ns: "0".into(),
            end_ns: "9000000000000000000".into(),
            mode: PriceAdjustmentModeDto::Raw,
            as_of_utc: "2026-12-08T18:00:00Z".into(),
            interval: interval.map(Into::into),
            ticker: listing.then(|| "petr4".into()),
            exchange: listing.then(|| "b3".into()),
        }
    }

    fn src(personal: bool) -> MonitorSourceDto {
        MonitorSourceDto {
            state: IndexRowState::Live,
            reason: None,
            source: Some("yahoo".into()),
            personal_use: personal,
            known_at: Some("2026-12-08T18:00:00Z".into()),
            delay_minutes: Some(15),
        }
    }

    #[test]
    fn intraday_requests_need_a_listing_and_a_served_interval() {
        assert!(!is_intraday(&ohlcv(None, true)));
        assert!(!is_intraday(&ohlcv(Some("1d"), true)));
        assert!(is_intraday(&ohlcv(Some("5m"), true)));
        let req = intraday_request(&ohlcv(Some("5m"), true)).unwrap();
        assert_eq!(
            (req.ticker.as_str(), req.exchange.as_str()),
            ("PETR4", "B3")
        );
        for bad in [ohlcv(Some("5m"), false), ohlcv(Some("1h"), true)] {
            assert!(matches!(
                intraday_request(&bad),
                Err(IpcError::NotReady { ref component }) if component == "fetch_ohlcv_arrow.interval"
            ));
        }
        let mut tr = ohlcv(Some("1m"), true);
        tr.mode = PriceAdjustmentModeDto::TotalReturn;
        assert!(matches!(
            intraday_request(&tr),
            Err(IpcError::AdjustmentUnavailable)
        ));
    }

    #[test]
    fn intraday_batch_keeps_the_ohlcv_columns_and_labels_status() {
        let bar = |at: i64| IntradayBarDto {
            at,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: None,
        };
        let resp = IntradayResp {
            figi: FIGI.into(),
            interval: "1m".into(),
            source: src(true),
            bars: vec![bar(100), bar(160), bar(220)],
            forming: true,
            exchange_tz: Some("America/Sao_Paulo".into()),
        };
        let b = intraday_batch(&resp, 150 * 1_000_000_000, 10_000 * 1_000_000_000).unwrap();
        assert_eq!(b.num_rows(), 2);
        assert_eq!(b.schema().field(0).name(), "timestamp_ns");
        let meta = b.schema().metadata().clone();
        assert_eq!(
            meta.get(USE_CLASS_METADATA_KEY).map(String::as_str),
            Some(PERSONAL_USE_METADATA_VALUE)
        );
        let status: serde_json::Value =
            serde_json::from_str(meta.get(STATUS_METADATA_KEY).unwrap()).unwrap();
        assert_eq!(status["forming"], true);
        assert_eq!(status["exchange_tz"], "America/Sao_Paulo");
        assert!(encode_stream(&b).is_ok());
    }

    #[test]
    fn rates_rows_and_status() {
        assert!(rates_request(&DatasetArrowArgs {
            dataset: DATASET_RATES_CURVES.into(),
            key: "GC.XX".into(),
            params: std::collections::BTreeMap::new(),
            as_of_utc: Some("2026-12-08T18:00:00Z".into()),
        })
        .is_err());
        let resp = RatesResp {
            key: "GC.US".into(),
            refreshing: false,
            policy_rate: Some(3.375),
            policy_label: Some("Fed funds target 3.25–3.50".into()),
            policy_source: Some("fred".into()),
            curves: vec![RateCurveDto {
                id: "latest".into(),
                label: "Latest".into(),
                date: Some("2026-12-07".into()),
                source: src(false),
                points: vec![RatePointDto {
                    label: "10Y".into(),
                    years: 10.0,
                    value: Some(4.1),
                    date: Some("2026-12-07".into()),
                    change_bp: None,
                    ..Default::default()
                }],
                hypotheses: Vec::new(),
                spread_bp: None,
            }],
        };
        let b = rates_batch(&resp).unwrap();
        assert_eq!(b.num_rows(), 1);
        assert_eq!(b.num_columns(), 16);
        assert_eq!(b.schema().field(15).name(), "step50_p_hi");
        assert!(b.schema().metadata().get(USE_CLASS_METADATA_KEY).is_none());
        let status: serde_json::Value =
            serde_json::from_str(b.schema().metadata().get(STATUS_METADATA_KEY).unwrap()).unwrap();
        assert_eq!(status["curves"][0]["id"], "latest");
        assert_eq!(status["policy_rate"], 3.375);
    }
}
