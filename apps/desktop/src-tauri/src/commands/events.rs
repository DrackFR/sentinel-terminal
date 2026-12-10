//! News / events / prediction datasets of `fetch_dataset_arrow` (SPEC-0021 Amendment
//! A7), served by the host's `market.prediction`, `news.security` and `market.events`
//! ops (Rule S4: the host owns the data; this module only validates, routes and encodes
//! Arrow). Each answer's state rides the schema metadata key `sentinel.status`;
//! instants are epoch-millisecond `Float64` columns (`*_ms`).
//!
//! | Dataset | Key | Params | Rows |
//! |---|---|---|---|
//! | `pred.markets` | venue | `category`, `query` | one per outcome |
//! | `pred.book` | `<venue>:<book key>` | — | one per level (`side`) |
//! | `pred.history` | `<venue>:<book key>` | `range` | one per point |
//! | `news.security` | symbol | `figi`, `limit` | C6 news items |
//! | `ipo.calendar` / `halt.list` / `trend.list` | `*` | — | one per deal / halt / ticker |

use std::collections::HashMap;
use std::sync::Arc;

use arrow_array::RecordBatch;
use arrow_schema::Schema;
use sentinel_core::shp1::{
    is_plain_symbol, ControlOp, EventsReq, EventsResp, NewsBacklogResp, NewsSecurityReq,
    PredictionReq, PredictionResp, MAX_NEWS_BACKLOG_LIMIT,
};
use serde_json::Value;

use crate::arrow_ipc::encode_stream;
use crate::commands::derivs::{
    as_of, batch, f64s, only_params, protocol, rfc_ms, source_json, utf8, STATUS_METADATA_KEY,
};
use crate::commands::storage::DatasetArrowArgs;
use crate::host::HostHandle;
use crate::ipc_error::IpcError;

/// Datasets this module serves.
pub const EVENTS_DATASETS: [&str; 7] = [
    "pred.markets",
    "pred.book",
    "pred.history",
    "news.security",
    "ipo.calendar",
    "halt.list",
    "trend.list",
];

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_events_dataset(dataset: &str) -> bool {
    EVENTS_DATASETS.contains(&dataset)
}

fn param(args: &DatasetArrowArgs, name: &str) -> Option<String> {
    args.params
        .get(name)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// `pred.*`: the venue (and book key) from the dataset key.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn prediction_request(args: &DatasetArrowArgs) -> Result<PredictionReq, IpcError> {
    let as_of = as_of(args)?;
    let (venue, key, view) = match args.dataset.as_str() {
        "pred.markets" => {
            only_params(args, &["category", "query"])?;
            (args.key.trim().to_owned(), None, "markets")
        }
        other => {
            only_params(args, &["range"])?;
            let (venue, key) = args
                .key
                .split_once(':')
                .ok_or_else(|| IpcError::invalid_argument("key", "must be <venue>:<book key>"))?;
            let view = if other == "pred.book" {
                "book"
            } else {
                "history"
            };
            (venue.to_owned(), Some(key.to_owned()), view)
        }
    };
    let req = PredictionReq {
        venue,
        view: view.to_owned(),
        key,
        category: param(args, "category").map(|c| c.to_ascii_uppercase()),
        query: param(args, "query"),
        range: param(args, "range").map(|r| r.to_ascii_uppercase()),
        as_of,
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("key", "bad venue, key, category or range"))?;
    Ok(req)
}

/// `news.security`: a symbol key, `figi`, `limit` (default 100).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn news_security_request(args: &DatasetArrowArgs) -> Result<NewsSecurityReq, IpcError> {
    let as_of = as_of(args)?;
    only_params(args, &["figi", "limit"])?;
    let symbol = args.key.trim().to_ascii_uppercase();
    if !is_plain_symbol(&symbol) {
        return Err(IpcError::invalid_argument("key", "must be a plain symbol"));
    }
    let limit = match param(args, "limit") {
        None => 100,
        Some(l) => l
            .parse::<u32>()
            .ok()
            .filter(|v| (1..=MAX_NEWS_BACKLOG_LIMIT).contains(v))
            .ok_or_else(|| IpcError::invalid_argument("limit", "must be 1..=500"))?,
    };
    let req = NewsSecurityReq {
        symbol,
        figi: param(args, "figi"),
        limit,
        as_of,
    };
    req.validate()
        .map_err(|_| IpcError::invalid_argument("figi", "bad figi"))?;
    Ok(req)
}

/// `ipo.calendar` / `halt.list` / `trend.list` (key `*`).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`].
pub fn events_request(args: &DatasetArrowArgs) -> Result<EventsReq, IpcError> {
    only_params(args, &[])?;
    if args.key != "*" {
        return Err(IpcError::invalid_argument("key", "must be *"));
    }
    let kind = match args.dataset.as_str() {
        "ipo.calendar" => "ipo",
        "halt.list" => "halts",
        _ => "trending",
    };
    Ok(EventsReq {
        kind: kind.to_owned(),
        as_of: as_of(args)?,
    })
}

/// Serves a news / events / prediction dataset through the host.
///
/// # Errors
///
/// `InvalidArgument`, or the host call's error (`IpcError::Host`, `NotReady`).
pub async fn events_dataset_bytes(
    host: &HostHandle,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let out = match args.dataset.as_str() {
        "pred.markets" | "pred.book" | "pred.history" => {
            let req = prediction_request(args)?;
            let resp: PredictionResp = host.call(ControlOp::MarketPrediction, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            prediction_batch(&resp)?
        }
        "news.security" => {
            let req = news_security_request(args)?;
            let resp: NewsBacklogResp = host.call(ControlOp::NewsSecurity, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            news_security_batch(&resp)?
        }
        _ => {
            let req = events_request(args)?;
            let resp: EventsResp = host.call(ControlOp::MarketEvents, &req).await?;
            resp.validate().map_err(|_| protocol())?;
            events_batch(&resp)?
        }
    };
    encode_stream(&out).map_err(|_| protocol())
}

// ------------------------------------------------------------------------- batches

fn status(source: &sentinel_core::shp1::MonitorSourceDto, refreshing: bool) -> Value {
    let mut s = source_json(source);
    if let Some(obj) = s.as_object_mut() {
        obj.insert("refreshing".into(), refreshing.into());
    }
    s
}

/// The `pred.*` batch: markets, book levels or history points, by the view.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn prediction_batch(resp: &PredictionResp) -> Result<RecordBatch, IpcError> {
    let mut st = status(&resp.source, resp.refreshing);
    if let Some(obj) = st.as_object_mut() {
        obj.insert("venue".into(), resp.venue.clone().into());
        obj.insert("view".into(), resp.view.clone().into());
        obj.insert("category".into(), resp.category.clone().into());
        // The unified board (PRED): one source block per venue.
        obj.insert(
            "venues".into(),
            Value::Array(resp.venues.iter().map(source_json).collect()),
        );
    }
    let columns = match resp.view.as_str() {
        "markets" => {
            let m = &resp.markets;
            if let (Some(obj), Some(first)) = (st.as_object_mut(), m.first()) {
                obj.insert("volume_unit".into(), first.volume_unit.clone().into());
            }
            vec![
                utf8(
                    "event_id",
                    m.iter().map(|r| Some(r.event_id.as_str())).collect(),
                ),
                utf8(
                    "event_title",
                    m.iter().map(|r| Some(r.event_title.as_str())).collect(),
                ),
                utf8(
                    "market_id",
                    m.iter().map(|r| Some(r.market_id.as_str())).collect(),
                ),
                utf8(
                    "outcome",
                    m.iter().map(|r| Some(r.outcome.as_str())).collect(),
                ),
                utf8(
                    "category",
                    m.iter().map(|r| r.category.as_deref()).collect(),
                ),
                f64s("probability", m.iter().map(|r| r.probability).collect()),
                f64s("bid", m.iter().map(|r| r.bid).collect()),
                f64s("ask", m.iter().map(|r| r.ask).collect()),
                f64s("last", m.iter().map(|r| r.last).collect()),
                f64s("change_24h", m.iter().map(|r| r.change_24h).collect()),
                f64s("volume", m.iter().map(|r| r.volume).collect()),
                f64s("volume_24h", m.iter().map(|r| r.volume_24h).collect()),
                f64s("liquidity", m.iter().map(|r| r.liquidity).collect()),
                f64s("open_interest", m.iter().map(|r| r.open_interest).collect()),
                f64s(
                    "close_ms",
                    m.iter().map(|r| rfc_ms(r.close_time.as_deref())).collect(),
                ),
                utf8("url", m.iter().map(|r| r.url.as_deref()).collect()),
                utf8(
                    "book_key",
                    m.iter().map(|r| r.book_key.as_deref()).collect(),
                ),
                utf8(
                    "venue",
                    m.iter()
                        .map(|r| r.venue.as_deref().or(Some(resp.venue.as_str())))
                        .collect(),
                ),
                utf8(
                    "volume_unit",
                    m.iter().map(|r| Some(r.volume_unit.as_str())).collect(),
                ),
                f64s(
                    "volume_24h_usd",
                    m.iter().map(|r| r.volume_24h_usd).collect(),
                ),
            ]
        }
        "book" => {
            let levels: Vec<(&str, f64, f64)> = resp
                .bids
                .iter()
                .map(|l| ("bid", l.price, l.size))
                .chain(resp.asks.iter().map(|l| ("ask", l.price, l.size)))
                .collect();
            vec![
                utf8("side", levels.iter().map(|l| Some(l.0)).collect()),
                f64s("price", levels.iter().map(|l| Some(l.1)).collect()),
                f64s("size", levels.iter().map(|l| Some(l.2)).collect()),
            ]
        }
        _ => {
            let h = &resp.history;
            vec![
                f64s(
                    "at_ms",
                    h.iter().map(|p| Some(p.at as f64 * 1000.0)).collect(),
                ),
                f64s(
                    "probability",
                    h.iter().map(|p| Some(p.probability)).collect(),
                ),
            ]
        }
    };
    batch(columns, &st, resp.source.personal_use)
}

/// The `news.security` batch: the C6 schema of `news.backlog`, with the source state
/// (`sentinel.status`: the single source row) added to the schema metadata.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn news_security_batch(resp: &NewsBacklogResp) -> Result<RecordBatch, IpcError> {
    let b = crate::commands::monitors::news_backlog_batch(resp)?;
    let source = resp.sources.first();
    let st = serde_json::json!({
        "state": source.map(|s| s.state.as_str()),
        "reason": source.and_then(|s| s.reason.as_deref()),
        "source": source.map(|s| s.provider.as_str()),
        "personal_use": source.is_some_and(|s| s.personal_use),
        "known_at_ms": rfc_ms(source.and_then(|s| s.last_ok_at.as_deref())),
        "refreshing": resp.refreshing,
    });
    let mut meta: HashMap<String, String> = b.schema().metadata().clone().into();
    meta.insert(STATUS_METADATA_KEY.to_owned(), st.to_string());
    if source.is_some_and(|s| s.personal_use) {
        meta.insert(
            sentinel_core::USE_CLASS_METADATA_KEY.to_owned(),
            sentinel_core::PERSONAL_USE_METADATA_VALUE.to_owned(),
        );
    }
    let schema = Schema::new(b.schema().fields().clone()).with_metadata(meta);
    b.with_schema(Arc::new(schema)).map_err(|_| protocol())
}

/// The `ipo.calendar` / `halt.list` / `trend.list` batch, by the kind.
///
/// # Errors
///
/// `IpcError::Host("HOST_PROTOCOL")` if Arrow rejects the columns.
pub fn events_batch(resp: &EventsResp) -> Result<RecordBatch, IpcError> {
    let mut st = status(&resp.source, resp.refreshing);
    if let Some(obj) = st.as_object_mut() {
        obj.insert("kind".into(), resp.kind.clone().into());
    }
    let columns = match resp.kind.as_str() {
        "ipo" => {
            let r = &resp.ipos;
            vec![
                utf8(
                    "status",
                    r.iter().map(|d| Some(d.status.as_str())).collect(),
                ),
                utf8("symbol", r.iter().map(|d| d.symbol.as_deref()).collect()),
                utf8(
                    "company",
                    r.iter().map(|d| Some(d.company.as_str())).collect(),
                ),
                utf8(
                    "exchange",
                    r.iter().map(|d| d.exchange.as_deref()).collect(),
                ),
                f64s("price", r.iter().map(|d| d.price).collect()),
                utf8(
                    "price_range",
                    r.iter().map(|d| d.price_range.as_deref()).collect(),
                ),
                f64s("shares", r.iter().map(|d| d.shares).collect()),
                f64s("amount", r.iter().map(|d| d.amount).collect()),
                utf8("date", r.iter().map(|d| d.date.as_deref()).collect()),
            ]
        }
        "halts" => {
            let r = &resp.halts;
            vec![
                utf8(
                    "symbol",
                    r.iter().map(|h| Some(h.symbol.as_str())).collect(),
                ),
                utf8("name", r.iter().map(|h| h.name.as_deref()).collect()),
                utf8("market", r.iter().map(|h| h.market.as_deref()).collect()),
                utf8(
                    "reason",
                    r.iter().map(|h| Some(h.reason.as_str())).collect(),
                ),
                f64s(
                    "halted_ms",
                    r.iter().map(|h| rfc_ms(h.halted_at.as_deref())).collect(),
                ),
                f64s(
                    "resume_quote_ms",
                    r.iter()
                        .map(|h| rfc_ms(h.resume_quote_at.as_deref()))
                        .collect(),
                ),
                f64s(
                    "resumed_ms",
                    r.iter().map(|h| rfc_ms(h.resumed_at.as_deref())).collect(),
                ),
            ]
        }
        _ => {
            let r = &resp.trending;
            vec![
                f64s("rank", r.iter().map(|t| Some(f64::from(t.rank))).collect()),
                utf8(
                    "symbol",
                    r.iter().map(|t| Some(t.symbol.as_str())).collect(),
                ),
                utf8("name", r.iter().map(|t| t.name.as_deref()).collect()),
                f64s("price", r.iter().map(|t| t.price).collect()),
                f64s("change_pct", r.iter().map(|t| t.change_pct).collect()),
                f64s("volume", r.iter().map(|t| t.volume).collect()),
                f64s("market_cap", r.iter().map(|t| t.market_cap).collect()),
                utf8(
                    "currency",
                    r.iter().map(|t| t.currency.as_deref()).collect(),
                ),
            ]
        }
    };
    batch(columns, &st, resp.source.personal_use)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::collections::BTreeMap;

    use sentinel_core::shp1::{IndexRowState, MonitorSourceDto, PredictionMarketDto};

    use super::*;

    const AS_OF: &str = "2026-12-09T12:00:00Z";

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

    fn source() -> MonitorSourceDto {
        MonitorSourceDto {
            state: IndexRowState::Live,
            reason: None,
            source: Some("polymarket".into()),
            personal_use: true,
            known_at: Some(AS_OF.into()),
            delay_minutes: None,
        }
    }

    #[test]
    fn requests_validate_keys_and_params() {
        let m = prediction_request(&args(
            "pred.markets",
            "polymarket",
            &[("category", "fed"), ("query", "rate cut")],
        ))
        .unwrap();
        assert_eq!(m.view, "markets");
        assert_eq!(m.category.as_deref(), Some("FED"));
        let b = prediction_request(&args("pred.book", "kalshi:KXFED-26DEC-T4.00", &[])).unwrap();
        assert_eq!(
            (b.venue.as_str(), b.key.as_deref()),
            ("kalshi", Some("KXFED-26DEC-T4.00"))
        );
        assert!(prediction_request(&args("pred.book", "kalshi", &[])).is_err());
        assert!(prediction_request(&args("pred.markets", "nyse", &[])).is_err());
        assert!(
            prediction_request(&args("pred.history", "polymarket:1", &[("range", "2Y")])).is_err()
        );
        assert!(news_security_request(&args("news.security", "aapl", &[("limit", "20")])).is_ok());
        assert!(news_security_request(&args("news.security", "AAPL", &[("limit", "0")])).is_err());
        assert!(events_request(&args("halt.list", "*", &[])).is_ok());
        assert!(events_request(&args("halt.list", "AAPL", &[])).is_err());
    }

    #[test]
    fn batches_encode_with_status() {
        let resp = PredictionResp {
            venue: "polymarket".into(),
            view: "markets".into(),
            refreshing: false,
            source: source(),
            category: Some("TOP".into()),
            markets: vec![PredictionMarketDto {
                event_id: "e1".into(),
                event_title: "Fed decision".into(),
                market_id: "m1".into(),
                outcome: "Cut".into(),
                category: Some("FED".into()),
                probability: Some(0.4),
                bid: Some(0.39),
                ask: Some(0.41),
                last: None,
                change_24h: None,
                volume: Some(10.0),
                volume_24h: None,
                liquidity: None,
                open_interest: None,
                volume_unit: "usd".into(),
                close_time: Some(AS_OF.into()),
                url: None,
                book_key: Some("123".into()),
                venue: Some("polymarket".into()),
                volume_24h_usd: None,
            }],
            bids: vec![],
            asks: vec![],
            history: vec![],
            venues: vec![source()],
        };
        let b = prediction_batch(&resp).unwrap();
        assert_eq!(b.num_rows(), 1);
        assert!(b.schema().metadata()[STATUS_METADATA_KEY].contains("\"volume_unit\":\"usd\""));
        assert!(b.schema().metadata()[STATUS_METADATA_KEY].contains("\"venues\":[{"));
        assert!(b.schema().field_with_name("venue").is_ok());
        assert!(b.schema().field_with_name("volume_24h_usd").is_ok());
        let empty = NewsBacklogResp {
            refreshing: false,
            sources: vec![],
            items: vec![],
        };
        assert_eq!(news_security_batch(&empty).unwrap().num_rows(), 0);
    }
}
