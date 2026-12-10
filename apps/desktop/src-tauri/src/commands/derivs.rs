//! Derivatives / FX datasets of `fetch_dataset_arrow` (SPEC-0021 Amendment A5), served by
//! the host's `market.option_chain`, `market.fx_snapshot`, `market.perp_detail` and
//! `market.all_quotes` ops (Rule S4: the host owns the data; this module only validates,
//! routes and encodes Arrow). Each answer's state rides the schema metadata key
//! `sentinel.status` (a small JSON object); instants are epoch-millisecond `Float64`
//! columns (`*_ms`).
//!
//! | Dataset | Key | Params | Rows |
//! |---|---|---|---|
//! | `opt.chain` | underlying | `expiry` (unix s) | one per contract |
//! | `opt.overview` | underlying | — | one per smile point (expiry × strike) |
//! | `fx.snapshot` | `FX.DEFAULT` | — | one per pair |
//! | `perp.book` / `perp.trades` / `perp.funding` | coin | `venue` | levels / trades / settlements |
//! | `allq.quotes` | symbol | `class` (`crypto` \| `equity`) | one per venue line |

use std::collections::HashMap;
use std::sync::Arc;

use arrow_array::{ArrayRef, BooleanArray, Float64Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use sentinel_core::shp1::{
    is_plain_symbol, AllQuotesReq, AllQuotesResp, ControlOp, FxSnapshotReq, FxSnapshotResp,
    IndexRowState, MonitorSourceDto, OptionChainReq, OptionChainResp, OptionSide, OptionView,
    PerpDetailReq, PerpDetailResp, UNIVERSE_FX_DEFAULT,
};
use sentinel_core::{PERSONAL_USE_METADATA_VALUE, USE_CLASS_METADATA_KEY};
use serde_json::{json, Value};

use crate::arrow_ipc::encode_stream;
use crate::commands::storage::{parse_as_of, DatasetArrowArgs};
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

/// Datasets this module serves.
pub const DERIVS_DATASETS: [&str; 8] = [
    "opt.chain",
    "opt.overview",
    "fx.snapshot",
    "perp.book",
    "perp.trades",
    "perp.funding",
    "allq.quotes",
    "perp.context",
];

/// Schema-metadata key of the answer's state (JSON).
pub const STATUS_METADATA_KEY: &str = "sentinel.status";

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_derivs_dataset(dataset: &str) -> bool {
    DERIVS_DATASETS.contains(&dataset)
}

pub(crate) fn protocol() -> IpcError {
    IpcError::host("HOST_PROTOCOL")
}

pub(crate) fn only_params(args: &DatasetArrowArgs, allowed: &[&str]) -> Result<(), IpcError> {
    match args.params.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(name) => Err(IpcError::invalid_argument(name, "unknown parameter")),
        None => Ok(()),
    }
}

pub(crate) fn as_of(args: &DatasetArrowArgs) -> Result<String, IpcError> {
    parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default()).map(|t| t.to_string())
}

/// RFC 3339 → epoch milliseconds.
pub(crate) fn rfc_ms(value: Option<&str>) -> Option<f64> {
    value
        .and_then(|v| v.parse::<jiff::Timestamp>().ok())
        .map(|t| t.as_millisecond() as f64)
}

const fn state_name(state: IndexRowState) -> &'static str {
    match state {
        IndexRowState::Live => "live",
        IndexRowState::Eod => "eod",
        IndexRowState::Pending => "pending",
        IndexRowState::Unavailable => "unavailable",
    }
}

pub(crate) fn source_json(s: &MonitorSourceDto) -> Value {
    json!({
        "state": state_name(s.state),
        "reason": s.reason,
        "source": s.source,
        "personal_use": s.personal_use,
        "known_at_ms": rfc_ms(s.known_at.as_deref()),
        "delay_minutes": s.delay_minutes,
    })
}

pub(crate) fn utf8(name: &str, values: Vec<Option<&str>>) -> (Field, ArrayRef) {
    (
        Field::new(name, DataType::Utf8, true),
        Arc::new(values.into_iter().collect::<StringArray>()),
    )
}

pub(crate) fn f64s(name: &str, values: Vec<Option<f64>>) -> (Field, ArrayRef) {
    (
        Field::new(name, DataType::Float64, true),
        Arc::new(values.into_iter().collect::<Float64Array>()),
    )
}

pub(crate) fn bools(name: &str, values: Vec<Option<bool>>) -> (Field, ArrayRef) {
    (
        Field::new(name, DataType::Boolean, true),
        Arc::new(values.into_iter().collect::<BooleanArray>()),
    )
}

pub(crate) fn batch(
    columns: Vec<(Field, ArrayRef)>,
    status: &Value,
    personal_use: bool,
) -> Result<RecordBatch, IpcError> {
    let (fields, arrays): (Vec<Field>, Vec<ArrayRef>) = columns.into_iter().unzip();
    let mut meta = HashMap::from([(STATUS_METADATA_KEY.to_owned(), status.to_string())]);
    if personal_use {
        meta.insert(
            USE_CLASS_METADATA_KEY.to_owned(),
            PERSONAL_USE_METADATA_VALUE.to_owned(),
        );
    }
    let schema = Schema::new(fields).with_metadata(meta);
    RecordBatch::try_new(Arc::new(schema), arrays).map_err(|_| protocol())
}

// ------------------------------------------------------------------------ requests

/// `opt.chain` / `opt.overview`: an underlying key, `expiry` (chain only), `asOfUtc`.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn option_request(args: &DatasetArrowArgs) -> Result<OptionChainReq, IpcError> {
    let as_of = as_of(args)?;
    let symbol = args.key.trim().to_ascii_uppercase();
    if !is_plain_symbol(&symbol) {
        return Err(IpcError::invalid_argument("key", "must be a plain symbol"));
    }
    let view = if args.dataset == "opt.overview" {
        only_params(args, &[])?;
        OptionView::Overview
    } else {
        only_params(args, &["expiry"])?;
        OptionView::Chain
    };
    let expiry = match args.params.get("expiry").map(|e| e.trim()) {
        None | Some("") => None,
        Some(e) => Some(
            e.parse::<i64>()
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(|| IpcError::invalid_argument("expiry", "must be unix seconds"))?,
        ),
    };
    Ok(OptionChainReq {
        symbol,
        expiry,
        view,
        as_of,
    })
}

/// `perp.*`: a coin key, `venue` (default `hyperliquid`), `asOfUtc`.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn perp_request(args: &DatasetArrowArgs) -> Result<PerpDetailReq, IpcError> {
    let as_of = as_of(args)?;
    only_params(args, &["venue"])?;
    Ok(PerpDetailReq {
        venue: args
            .params
            .get("venue")
            .cloned()
            .unwrap_or_else(|| "hyperliquid".to_owned()),
        coin: args.key.trim().to_ascii_uppercase(),
        as_of,
    })
}

/// `allq.quotes`: a symbol key, `class` (`crypto` | `equity`), `asOfUtc`.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn allq_request(args: &DatasetArrowArgs) -> Result<AllQuotesReq, IpcError> {
    let as_of = as_of(args)?;
    only_params(args, &["class"])?;
    let class = args
        .params
        .get("class")
        .map_or("equity", String::as_str)
        .to_owned();
    if !matches!(class.as_str(), "crypto" | "equity") {
        return Err(IpcError::invalid_argument(
            "class",
            "must be crypto or equity",
        ));
    }
    Ok(AllQuotesReq {
        symbol: args.key.trim().to_ascii_uppercase(),
        asset_class: class,
        as_of,
    })
}

/// Serves a derivatives / FX dataset through the host.
///
/// # Errors
///
/// `InvalidArgument`, or the host call's error (`IpcError::Host`, `NotReady`).
pub async fn derivs_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let out = match args.dataset.as_str() {
        "opt.chain" | "opt.overview" => {
            let req = option_request(args)?;
            let resp: OptionChainResp = host.call(ControlOp::MarketOptionChain, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            if args.dataset == "opt.chain" {
                option_chain_batch(&resp)?
            } else {
                option_overview_batch(&resp)?
            }
        }
        "fx.snapshot" => {
            only_params(args, &[])?;
            if args.key != UNIVERSE_FX_DEFAULT {
                return Err(IpcError::invalid_argument("key", "must be FX.DEFAULT"));
            }
            let req = FxSnapshotReq {
                universe: args.key.clone(),
                as_of: as_of(args)?,
            };
            let resp: FxSnapshotResp = host.call(ControlOp::MarketFxSnapshot, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            fx_batch(&resp)?
        }
        "allq.quotes" => {
            let req = allq_request(args)?;
            let resp: AllQuotesResp = host.call(ControlOp::MarketAllQuotes, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            allq_batch(&resp)?
        }
        _ => {
            let req = perp_request(args)?;
            let resp: PerpDetailResp = host.call(ControlOp::MarketPerpDetail, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            perp_batch(&resp, args.dataset.as_str())?
        }
    };
    encode_stream(&out).map_err(|_| protocol())
}

// ------------------------------------------------------------------------- batches

fn underlying_json(resp: &OptionChainResp) -> Value {
    let u = &resp.underlying;
    json!({
        "price": u.price,
        "prev_close": u.prev_close,
        "currency": u.currency,
        "price_at_ms": rfc_ms(u.price_at.as_deref()),
        "name": u.name,
    })
}

/// The `opt.chain` batch: one row per contract.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn option_chain_batch(resp: &OptionChainResp) -> Result<RecordBatch, IpcError> {
    let c = &resp.contracts;
    let mut status = source_json(&resp.source);
    if let Some(obj) = status.as_object_mut() {
        obj.insert("symbol".into(), resp.symbol.clone().into());
        obj.insert("refreshing".into(), resp.refreshing.into());
        obj.insert("underlying".into(), underlying_json(resp));
        obj.insert("expiries".into(), json!(resp.expiries));
        obj.insert("expiry".into(), json!(resp.expiry));
    }
    let columns = vec![
        utf8(
            "contract",
            c.iter().map(|r| Some(r.contract.as_str())).collect(),
        ),
        utf8(
            "side",
            c.iter()
                .map(|r| {
                    Some(match r.side {
                        OptionSide::Call => "call",
                        OptionSide::Put => "put",
                    })
                })
                .collect(),
        ),
        f64s("strike", c.iter().map(|r| Some(r.strike)).collect()),
        f64s("bid", c.iter().map(|r| r.bid).collect()),
        f64s("ask", c.iter().map(|r| r.ask).collect()),
        f64s("last", c.iter().map(|r| r.last).collect()),
        f64s("change", c.iter().map(|r| r.change).collect()),
        f64s("volume", c.iter().map(|r| r.volume).collect()),
        f64s("open_interest", c.iter().map(|r| r.open_interest).collect()),
        f64s("iv", c.iter().map(|r| r.iv).collect()),
        bools("itm", c.iter().map(|r| r.in_the_money).collect()),
        f64s(
            "last_trade_ms",
            c.iter()
                .map(|r| rfc_ms(r.last_trade_at.as_deref()))
                .collect(),
        ),
    ];
    batch(columns, &status, resp.source.personal_use)
}

/// The `opt.overview` batch: one row per smile point; the per-expiry totals ride
/// `sentinel.status` (`summaries`).
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn option_overview_batch(resp: &OptionChainResp) -> Result<RecordBatch, IpcError> {
    let mut status = source_json(&resp.source);
    let summaries: Vec<Value> = resp
        .summaries
        .iter()
        .map(|s| {
            json!({
                "expiry": s.expiry,
                "call_volume": s.call_volume,
                "put_volume": s.put_volume,
                "call_open_interest": s.call_open_interest,
                "put_open_interest": s.put_open_interest,
                "atm_iv": s.atm_iv,
            })
        })
        .collect();
    if let Some(obj) = status.as_object_mut() {
        obj.insert("symbol".into(), resp.symbol.clone().into());
        obj.insert("refreshing".into(), resp.refreshing.into());
        obj.insert("underlying".into(), underlying_json(resp));
        obj.insert("expiries".into(), json!(resp.expiries));
        obj.insert("summaries".into(), Value::Array(summaries));
    }
    let points: Vec<(i64, &sentinel_core::shp1::SmilePointDto)> = resp
        .summaries
        .iter()
        .flat_map(|s| s.smile.iter().map(move |p| (s.expiry, p)))
        .collect();
    let columns = vec![
        f64s(
            "expiry_s",
            points.iter().map(|(e, _)| Some(*e as f64)).collect(),
        ),
        f64s(
            "strike",
            points.iter().map(|(_, p)| Some(p.strike)).collect(),
        ),
        f64s("call_iv", points.iter().map(|(_, p)| p.call_iv).collect()),
        f64s("put_iv", points.iter().map(|(_, p)| p.put_iv).collect()),
    ];
    batch(columns, &status, resp.source.personal_use)
}

/// The `fx.snapshot` batch: one row per pair.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn fx_batch(resp: &FxSnapshotResp) -> Result<RecordBatch, IpcError> {
    let r = &resp.rows;
    let status = json!({ "universe": resp.universe, "refreshing": resp.refreshing });
    let personal = r.iter().any(|x| x.personal_use);
    let columns = vec![
        utf8("pair", r.iter().map(|x| Some(x.pair.as_str())).collect()),
        utf8("base", r.iter().map(|x| Some(x.base.as_str())).collect()),
        utf8("quote", r.iter().map(|x| Some(x.quote.as_str())).collect()),
        utf8("group", r.iter().map(|x| Some(x.group.as_str())).collect()),
        utf8(
            "state",
            r.iter().map(|x| Some(state_name(x.state))).collect(),
        ),
        utf8("reason", r.iter().map(|x| x.reason.as_deref()).collect()),
        utf8("source", r.iter().map(|x| x.source.as_deref()).collect()),
        bools(
            "personal_use",
            r.iter().map(|x| Some(x.personal_use)).collect(),
        ),
        f64s("last", r.iter().map(|x| x.last).collect()),
        f64s("prev_close", r.iter().map(|x| x.prev_close).collect()),
        f64s("open", r.iter().map(|x| x.open).collect()),
        f64s("day_high", r.iter().map(|x| x.day_high).collect()),
        f64s("day_low", r.iter().map(|x| x.day_low).collect()),
        f64s("year_high", r.iter().map(|x| x.year_high).collect()),
        f64s("year_low", r.iter().map(|x| x.year_low).collect()),
        f64s(
            "price_at_ms",
            r.iter().map(|x| rfc_ms(x.price_at.as_deref())).collect(),
        ),
        utf8(
            "ref_date",
            r.iter().map(|x| x.ref_date.as_deref()).collect(),
        ),
        f64s(
            "known_at_ms",
            r.iter().map(|x| rfc_ms(x.known_at.as_deref())).collect(),
        ),
        f64s(
            "delay_minutes",
            r.iter().map(|x| x.delay_minutes.map(f64::from)).collect(),
        ),
    ];
    batch(columns, &status, personal)
}

fn perp_status(resp: &PerpDetailResp) -> Value {
    json!({
        "venue": resp.venue,
        "coin": resp.coin,
        "refreshing": resp.refreshing,
        "state": state_name(resp.state),
        "reason": resp.reason,
        "mark": resp.mark,
        "oracle": resp.oracle,
        "mid": resp.mid,
        "funding_rate": resp.funding_rate,
        "funding_interval_hours": resp.funding_interval_hours,
        "funding_8h": resp.funding_8h,
        "funding_apr": resp.funding_apr,
        "premium": resp.premium,
        "open_interest_base": resp.open_interest_base,
        "open_interest_usd": resp.open_interest_usd,
        "prev_day_px": resp.prev_day_px,
        "day_notional_volume": resp.day_notional_volume,
        "known_at_ms": rfc_ms(resp.known_at.as_deref()),
        "book_at_ms": rfc_ms(resp.book_at.as_deref()),
        "book_known_at_ms": rfc_ms(resp.book_known_at.as_deref()),
        "trades_known_at_ms": rfc_ms(resp.trades_known_at.as_deref()),
        "funding_known_at_ms": rfc_ms(resp.funding_known_at.as_deref()),
    })
}

/// The `perp.book` / `perp.trades` / `perp.funding` / `perp.context` batches; the
/// perpetual's context rides `sentinel.status`.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn perp_batch(resp: &PerpDetailResp, dataset: &str) -> Result<RecordBatch, IpcError> {
    let status = perp_status(resp);
    let columns = match dataset {
        "perp.book" => {
            let levels: Vec<(&str, f64, &sentinel_core::shp1::PerpBookLevelDto)> = resp
                .bids
                .iter()
                .enumerate()
                .map(|(i, l)| ("bid", i as f64, l))
                .chain(
                    resp.asks
                        .iter()
                        .enumerate()
                        .map(|(i, l)| ("ask", i as f64, l)),
                )
                .collect();
            vec![
                utf8("side", levels.iter().map(|(s, ..)| Some(*s)).collect()),
                f64s("level", levels.iter().map(|(_, i, _)| Some(*i)).collect()),
                f64s("px", levels.iter().map(|(.., l)| Some(l.px)).collect()),
                f64s("sz", levels.iter().map(|(.., l)| Some(l.sz)).collect()),
                f64s(
                    "orders",
                    levels.iter().map(|(.., l)| l.n.map(f64::from)).collect(),
                ),
            ]
        }
        "perp.trades" => {
            let t = &resp.trades;
            vec![
                f64s("at_ms", t.iter().map(|x| Some(x.at_ms as f64)).collect()),
                f64s("px", t.iter().map(|x| Some(x.px)).collect()),
                f64s("sz", t.iter().map(|x| Some(x.sz)).collect()),
                bools("buy", t.iter().map(|x| Some(x.buy)).collect()),
            ]
        }
        "perp.funding" => {
            let f = &resp.funding;
            vec![
                f64s("at_ms", f.iter().map(|x| Some(x.at_ms as f64)).collect()),
                f64s("rate", f.iter().map(|x| Some(x.rate)).collect()),
                f64s("premium", f.iter().map(|x| x.premium).collect()),
            ]
        }
        _ => vec![f64s("mark", vec![resp.mark])],
    };
    batch(columns, &status, false)
}

/// The `allq.quotes` batch: one row per venue line.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn allq_batch(resp: &AllQuotesResp) -> Result<RecordBatch, IpcError> {
    let r = &resp.rows;
    let status = json!({
        "symbol": resp.symbol,
        "asset_class": resp.asset_class,
        "refreshing": resp.refreshing,
        "usd_brl": resp.usd_brl,
    });
    let personal = r.iter().any(|x| x.personal_use);
    let columns = vec![
        utf8("venue", r.iter().map(|x| Some(x.venue.as_str())).collect()),
        utf8(
            "instrument",
            r.iter().map(|x| Some(x.instrument.as_str())).collect(),
        ),
        utf8("kind", r.iter().map(|x| Some(x.kind.as_str())).collect()),
        utf8(
            "currency",
            r.iter().map(|x| x.currency.as_deref()).collect(),
        ),
        utf8(
            "state",
            r.iter().map(|x| Some(state_name(x.state))).collect(),
        ),
        utf8("reason", r.iter().map(|x| x.reason.as_deref()).collect()),
        utf8("source", r.iter().map(|x| x.source.as_deref()).collect()),
        bools(
            "personal_use",
            r.iter().map(|x| Some(x.personal_use)).collect(),
        ),
        f64s("last", r.iter().map(|x| x.last).collect()),
        f64s("prev_close", r.iter().map(|x| x.prev_close).collect()),
        f64s("mark", r.iter().map(|x| x.mark).collect()),
        f64s("index_price", r.iter().map(|x| x.index_price).collect()),
        f64s("funding_8h", r.iter().map(|x| x.funding_8h).collect()),
        f64s(
            "open_interest_usd",
            r.iter().map(|x| x.open_interest_usd).collect(),
        ),
        f64s(
            "shares_per_unit",
            r.iter().map(|x| x.shares_per_unit).collect(),
        ),
        f64s(
            "price_at_ms",
            r.iter().map(|x| rfc_ms(x.price_at.as_deref())).collect(),
        ),
        f64s(
            "known_at_ms",
            r.iter().map(|x| rfc_ms(x.known_at.as_deref())).collect(),
        ),
        f64s(
            "delay_minutes",
            r.iter().map(|x| x.delay_minutes.map(f64::from)).collect(),
        ),
    ];
    batch(columns, &status, personal)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::collections::BTreeMap;

    use super::*;
    use arrow_array::Array;
    use sentinel_core::shp1::{OptionContractDto, OptionUnderlyingDto};

    fn args(dataset: &str, key: &str, params: &[(&str, &str)]) -> DatasetArrowArgs {
        DatasetArrowArgs {
            dataset: dataset.to_owned(),
            key: key.to_owned(),
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            as_of_utc: Some("2026-12-08T18:00:00Z".to_owned()),
        }
    }

    #[test]
    fn requests_validate_keys_and_params() {
        let r = option_request(&args("opt.chain", "aapl", &[("expiry", "1766102400")])).unwrap();
        assert_eq!(r.symbol, "AAPL");
        assert_eq!(r.expiry, Some(1_766_102_400));
        assert_eq!(r.view, OptionView::Chain);
        assert!(option_request(&args("opt.chain", "A B", &[])).is_err());
        assert!(option_request(&args("opt.chain", "AAPL", &[("expiry", "soon")])).is_err());
        assert!(option_request(&args("opt.overview", "AAPL", &[("expiry", "1")])).is_err());
        let mut no_cutoff = args("opt.chain", "AAPL", &[]);
        no_cutoff.as_of_utc = None;
        assert!(option_request(&no_cutoff).is_err());
        assert!(allq_request(&args("allq.quotes", "BTC", &[("class", "bond")])).is_err());
        assert_eq!(
            perp_request(&args("perp.book", "btc", &[])).unwrap().coin,
            "BTC"
        );
        assert!(is_derivs_dataset("fx.snapshot"));
        assert!(!is_derivs_dataset("crypto.snapshot"));
    }

    #[test]
    fn chain_batch_carries_contracts_and_personal_use_status() {
        let resp = OptionChainResp {
            symbol: "XYZ".into(),
            view: OptionView::Chain,
            source: MonitorSourceDto {
                state: IndexRowState::Live,
                reason: None,
                source: Some("yahoo".into()),
                personal_use: true,
                known_at: Some("2026-12-08T18:00:00Z".into()),
                delay_minutes: None,
            },
            refreshing: false,
            underlying: OptionUnderlyingDto {
                price: Some(200.0),
                ..OptionUnderlyingDto::default()
            },
            expiries: vec![1, 2],
            expiry: Some(1),
            contracts: vec![OptionContractDto {
                contract: "XYZC200".into(),
                side: OptionSide::Call,
                strike: 200.0,
                bid: None,
                ask: Some(2.2),
                last: None,
                change: None,
                volume: None,
                open_interest: None,
                iv: Some(0.2),
                in_the_money: Some(false),
                last_trade_at: None,
            }],
            summaries: Vec::new(),
        };
        let b = option_chain_batch(&resp).unwrap();
        assert_eq!(b.num_rows(), 1);
        let meta = b.schema().metadata().clone();
        assert_eq!(
            meta.get(USE_CLASS_METADATA_KEY).map(String::as_str),
            Some(PERSONAL_USE_METADATA_VALUE)
        );
        let status: Value = serde_json::from_str(&meta[STATUS_METADATA_KEY]).unwrap();
        assert_eq!(status["underlying"]["price"], 200.0);
        assert_eq!(status["known_at_ms"], 1_796_752_800_000.0);
        let bid = b
            .column_by_name("bid")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert!(bid.is_null(0));
    }
}
