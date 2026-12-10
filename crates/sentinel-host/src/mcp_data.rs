//! The data tools of the MCP bridge (SPEC-0014 §4.5, finishing pass 2026-12-10):
//! `sentinel_catalog_search`, `sentinel_prices_ohlcv`, `sentinel_macro_series_pit` and
//! `sentinel_corporate_actions`, answered from the host's own Parquet store through the
//! read-only [`AnalyticalReader`] (SPEC-0003 A3.2): an in-memory DuckDB locked to the
//! parquet root, which never opens `analytical.duckdb` and never writes.
//!
//! * `as_of` is mandatory (RFC 3339 or `now`, capped at the host clock) and is the
//!   SQL cutoff of every query: bars by `known_at_ns`, macro vintages through
//!   `pit_guard::SELECTION`, corporate actions by `known_at` (D3).
//! * Every answer carries `provenance` (rows per provider with the personal-use flag,
//!   `known_at` range, vintages, file count, a root-relative dataset fingerprint; never a
//!   path) and a `page` (S3/D4: summary by default, at most 1,000 JSON rows a page).
//! * Pages chain through an opaque cursor: hex of `{tool, args hash, pinned as_of,
//!   fingerprint, offset}` plus a 16-byte HMAC under a per-process key. A cursor from
//!   other arguments, a forged one or one from an earlier host run is `CURSOR_INVALID`;
//!   if new files changed the dataset since page one, `CURSOR_STALE`.

use hmac::{Hmac, KeyInit, Mac};
use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::mcp_wire::{
    MCP_ACTION_KINDS, MCP_ADJUSTMENTS, MCP_CATALOG_KINDS, MCP_DEFAULT_CATALOG_PAGE,
    MCP_DEFAULT_PAGE_SIZE, MCP_MAX_CATALOG_PAGE, MCP_MAX_CURSOR_LEN, MCP_MAX_JSON_ROWS,
    MCP_SUMMARY_SAMPLE,
};
use sentinel_core::shp1::{INVALID_ARGUMENT, STORAGE};
use sentinel_core::{
    compute_adjusted_ohlcv, is_personal_use_provider_id, CorporateActionEvent,
    CorporateActionKind, Figi, PointInTimeQuery, PriceAdjustmentMode, RawOhlcvBar, SeriesId,
};
use sentinel_storage::{CatalogKind, ReadProvenance};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::mcp::McpBridge;

/// A cursor that does not belong to this call (other arguments, forged, or minted by an
/// earlier host run).
pub const CURSOR_INVALID: &str = "CURSOR_INVALID";
/// The dataset changed since the first page (new files); start again without a cursor.
pub const CURSOR_STALE: &str = "CURSOR_STALE";

/// A refused data-tool call: an `SHP1` error code and a message that never echoes
/// argument values or storage internals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError {
    pub code: &'static str,
    pub message: String,
}

fn bad(message: &str) -> ToolError {
    ToolError {
        code: INVALID_ARGUMENT,
        message: message.to_owned(),
    }
}

fn storage_error(_: sentinel_storage::StorageError) -> ToolError {
    ToolError {
        code: STORAGE,
        message: "stored data could not be read".to_owned(),
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// SHA-256 (hex) of the canonical JSON of `args` (`serde_json` maps are key-sorted), the
/// only trace of a call's arguments the bridge keeps.
#[must_use]
pub fn args_sha256(args: &Map<String, Value>) -> String {
    hex(&Sha256::digest(Value::Object(args.clone()).to_string().as_bytes()))
}

fn args_digest(args: &Map<String, Value>) -> [u8; 16] {
    let mut without = args.clone();
    without.remove("cursor");
    let full = Sha256::digest(Value::Object(without).to_string().as_bytes());
    let mut out = [0_u8; 16];
    out.copy_from_slice(&full[..16]);
    out
}

fn short(fingerprint: &[u8; 32]) -> String {
    hex(&fingerprint[..16])
}

/// The pinned state of a paged call.
struct Page {
    as_of: Timestamp,
    offset: usize,
    /// The fingerprint the cursor was minted for (`None` on page one).
    fingerprint: Option<String>,
}

fn mac(key: &[u8; 32], payload: &[u8]) -> [u8; 16] {
    let mut out = [0_u8; 16];
    if let Ok(mut m) = <Hmac<Sha256> as KeyInit>::new_from_slice(key) {
        m.update(payload);
        out.copy_from_slice(&m.finalize().into_bytes()[..16]);
    }
    out
}

fn mint_cursor(
    key: &[u8; 32],
    tool: &str,
    args: &Map<String, Value>,
    as_of: Timestamp,
    fingerprint: &str,
    offset: usize,
) -> String {
    let payload = json!({
        "v": 1,
        "t": tool,
        "a": hex(&args_digest(args)),
        "s": as_of.as_nanosecond().to_string(),
        "f": fingerprint,
        "o": offset,
    })
    .to_string();
    let tag = mac(key, payload.as_bytes());
    format!("{}{}", hex(payload.as_bytes()), hex(&tag))
}

fn open_cursor(
    key: &[u8; 32],
    tool: &str,
    args: &Map<String, Value>,
    cursor: &str,
) -> Result<Page, ToolError> {
    let invalid = || ToolError {
        code: CURSOR_INVALID,
        message: "the cursor does not belong to this call; repeat it without cursor".to_owned(),
    };
    if cursor.len() < 16 || cursor.len() > MCP_MAX_CURSOR_LEN {
        return Err(invalid());
    }
    let bytes = unhex(cursor).ok_or_else(invalid)?;
    if bytes.len() <= 16 {
        return Err(invalid());
    }
    let (payload, tag) = bytes.split_at(bytes.len() - 16);
    let Ok(mut m) = <Hmac<Sha256> as KeyInit>::new_from_slice(key) else {
        return Err(invalid());
    };
    m.update(payload);
    if m.verify_truncated_left(tag).is_err() {
        return Err(invalid());
    }
    let v: Value = serde_json::from_slice(payload).map_err(|_| invalid())?;
    if v["v"] != 1 || v["t"] != tool || v["a"] != hex(&args_digest(args)) {
        return Err(invalid());
    }
    let ns: i128 = v["s"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(invalid)?;
    let as_of = Timestamp::from_nanosecond(ns).map_err(|_| invalid())?;
    let offset = v["o"]
        .as_u64()
        .and_then(|o| usize::try_from(o).ok())
        .ok_or_else(invalid)?;
    let fingerprint = v["f"].as_str().ok_or_else(invalid)?.to_owned();
    Ok(Page {
        as_of,
        offset,
        fingerprint: Some(fingerprint),
    })
}

fn check_keys(args: &Map<String, Value>, allowed: &[&str]) -> Result<(), ToolError> {
    match args.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(_) => Err(bad("unknown argument (see the tool's input schema)")),
        None => Ok(()),
    }
}

fn opt_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.len() <= 512 => Ok(Some(s.as_str())),
        Some(_) => Err(bad(&format!("{key} must be a short string"))),
    }
}

fn req_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, ToolError> {
    opt_str(args, key)?.ok_or_else(|| bad(&format!("{key} is required")))
}

fn page_size(args: &Map<String, Value>, max: usize, default: usize) -> Result<usize, ToolError> {
    match args.get("page_size") {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=max).contains(n))
            .ok_or_else(|| bad(&format!("page_size must be 1..={max}"))),
    }
}

fn summary_mode(args: &Map<String, Value>) -> Result<bool, ToolError> {
    match opt_str(args, "mode")? {
        None | Some("summary") => Ok(true),
        Some("rows") => Ok(false),
        Some("export") => Err(bad("export is not offered over MCP; page with mode rows")),
        Some(_) => Err(bad("mode must be summary or rows")),
    }
}

fn parse_date(text: &str, key: &str) -> Result<Date, ToolError> {
    text.parse::<Date>()
        .map_err(|_| bad(&format!("{key} must be YYYY-MM-DD")))
}

fn opt_date(args: &Map<String, Value>, key: &str) -> Result<Option<Date>, ToolError> {
    opt_str(args, key)?.map(|t| parse_date(t, key)).transpose()
}

/// `as_of`: required, RFC 3339 or `now`, never later than the host clock.
fn resolve_as_of(args: &Map<String, Value>, now: Timestamp) -> Result<Timestamp, ToolError> {
    let text = opt_str(args, "as_of")?
        .ok_or_else(|| bad("as_of is required: an RFC 3339 instant or \"now\""))?;
    if text == "now" {
        return Ok(now);
    }
    let at: Timestamp = text
        .parse()
        .map_err(|_| bad("as_of must be RFC 3339 (e.g. 2026-12-10T21:00:00Z) or \"now\""))?;
    Ok(at.min(now))
}

fn ts_ns(at: Timestamp) -> i64 {
    i64::try_from(at.as_nanosecond()).unwrap_or(if at.as_nanosecond() < 0 {
        i64::MIN
    } else {
        i64::MAX
    })
}

fn ns_text(ns: i64) -> Value {
    Timestamp::from_nanosecond(i128::from(ns))
        .map(|t| Value::String(t.to_string()))
        .unwrap_or(Value::Null)
}

/// A bar bound: `YYYY-MM-DD` (start or end of that UTC day) or an RFC 3339 instant.
fn bar_bound(text: &str, key: &str, end_of_day: bool) -> Result<i64, ToolError> {
    if let Ok(at) = text.parse::<Timestamp>() {
        return Ok(ts_ns(at));
    }
    let day = parse_date(text, key)?;
    let time = if end_of_day {
        day.at(23, 59, 59, 999_999_999)
    } else {
        day.at(0, 0, 0, 0)
    };
    jiff::tz::TimeZone::UTC
        .to_timestamp(time)
        .map(ts_ns)
        .map_err(|_| bad(&format!("{key} is out of range")))
}

fn provenance(p: &ReadProvenance, extra: Option<(&str, Value)>) -> Value {
    let sources: Vec<Value> = p
        .providers
        .iter()
        .map(|(id, rows)| {
            json!({
                "provider_id": id.as_str(),
                "rows": rows,
                "personal_use": is_personal_use_provider_id(id.as_str()),
            })
        })
        .collect();
    let mut out = json!({
        "pit_enforced": true,
        "sources": sources,
        "known_at_min": p.known_at_min.map(|t| t.to_string()),
        "known_at_max": p.known_at_max.map(|t| t.to_string()),
        "distinct_vintages": p.distinct_vintages,
        "file_count": p.file_count,
        "dataset_fingerprint": hex(&p.dataset_fingerprint),
    });
    if let (Some((k, v)), Some(obj)) = (extra, out.as_object_mut()) {
        obj.insert(k.to_owned(), v);
    }
    out
}

struct Paged<T> {
    rows: Vec<T>,
    next_cursor: Option<String>,
    total: usize,
}

/// One page of `all` from `page.offset`, with the cursor of the next page.
fn paginate<T: Clone>(
    bridge: &McpBridge,
    tool: &str,
    args: &Map<String, Value>,
    page: &Page,
    fingerprint: &str,
    all: &[T],
    size: usize,
) -> Result<Paged<T>, ToolError> {
    if page
        .fingerprint
        .as_deref()
        .is_some_and(|f| f != fingerprint)
    {
        return Err(ToolError {
            code: CURSOR_STALE,
            message: "the stored data changed since the first page; start again without cursor"
                .to_owned(),
        });
    }
    let start = page.offset.min(all.len());
    let end = start.saturating_add(size).min(all.len());
    let next_cursor = (end < all.len()).then(|| {
        mint_cursor(
            bridge.cursor_key(),
            tool,
            args,
            page.as_of,
            fingerprint,
            end,
        )
    });
    Ok(Paged {
        rows: all[start..end].to_vec(),
        next_cursor,
        total: all.len(),
    })
}

fn page_json(mode: &str, returned: usize, total: usize, size: usize, next: Option<String>) -> Value {
    json!({
        "mode": mode,
        "returned": returned,
        "total": total,
        "page_size": size,
        "next_cursor": next,
    })
}

/// Runs data tool `tool` (one of `MCP_DATA_TOOLS`) with `args`. Returns the `data`
/// object and the resolved `as_of`.
///
/// # Errors
/// [`ToolError`] for invalid arguments, a bad cursor or a storage failure.
pub async fn run(
    bridge: &McpBridge,
    tool: &str,
    args: &Map<String, Value>,
) -> Result<(Value, Timestamp), ToolError> {
    let page = match opt_str(args, "cursor")? {
        Some(cursor) => open_cursor(bridge.cursor_key(), tool, args, cursor)?,
        None => Page {
            as_of: resolve_as_of(args, bridge.now())?,
            offset: 0,
            fingerprint: None,
        },
    };
    if page.fingerprint.is_some() {
        // The pinned `as_of` replaces the given one; it must still parse.
        resolve_as_of(args, bridge.now())?;
    }
    let data = match tool {
        "sentinel_catalog_search" => catalog(bridge, tool, args, &page).await?,
        "sentinel_prices_ohlcv" => prices(bridge, tool, args, &page).await?,
        "sentinel_macro_series_pit" => macro_pit(bridge, tool, args, &page).await?,
        "sentinel_corporate_actions" => actions(bridge, tool, args, &page).await?,
        _ => return Err(bad("unknown data tool")),
    };
    Ok((data, page.as_of))
}

fn catalog_kind(name: &str) -> Option<CatalogKind> {
    match name {
        "macro_series" => Some(CatalogKind::MacroSeries),
        "ohlcv_instrument" => Some(CatalogKind::OhlcvInstrument),
        "corporate_actions" => Some(CatalogKind::CorporateActions),
        _ => None,
    }
}

async fn catalog(
    bridge: &McpBridge,
    tool: &str,
    args: &Map<String, Value>,
    page: &Page,
) -> Result<Value, ToolError> {
    check_keys(
        args,
        &["as_of", "query", "kind", "provider_id", "page_size", "cursor"],
    )?;
    let size = page_size(args, MCP_MAX_CATALOG_PAGE, MCP_DEFAULT_CATALOG_PAGE)?;
    let kinds: Vec<&str> = match opt_str(args, "kind")? {
        Some(k) if MCP_CATALOG_KINDS.contains(&k) => vec![k],
        Some(_) => return Err(bad("kind must be one of the catalog kinds")),
        None => MCP_CATALOG_KINDS.to_vec(),
    };
    let query = opt_str(args, "query")?.map(str::to_ascii_lowercase);
    if query.as_ref().is_some_and(|q| q.len() > 64) {
        return Err(bad("query is at most 64 characters"));
    }
    let provider = opt_str(args, "provider_id")?;
    let reader = bridge.reader().await.map_err(storage_error)?;
    let mut items = Vec::new();
    let mut fingerprint = Sha256::new();
    let mut entries_total = 0_u64;
    for kind_name in kinds {
        let Some(kind) = catalog_kind(kind_name) else {
            continue;
        };
        let entries = reader
            .catalog_entries(kind, page.as_of)
            .await
            .map_err(storage_error)?;
        if let Some(e) = entries.first() {
            fingerprint.update(kind_name.as_bytes());
            fingerprint.update(e.dataset_fingerprint);
        }
        for e in entries {
            entries_total += 1;
            if query
                .as_ref()
                .is_some_and(|q| !e.id.to_ascii_lowercase().contains(q.as_str()))
            {
                continue;
            }
            if provider.is_some_and(|p| !e.provider_ids.iter().any(|id| id.as_str() == p)) {
                continue;
            }
            items.push(json!({
                "kind": kind_name,
                "id": e.id,
                "provider_ids": e.provider_ids.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
                "personal_use": e.provider_ids.iter().any(|p| is_personal_use_provider_id(p.as_str())),
                "observation_min": e.observation_min,
                "observation_max": e.observation_max,
                "known_at_min": e.known_at_min.map(|t| t.to_string()),
                "known_at_max": e.known_at_max.map(|t| t.to_string()),
                "rows": e.rows,
                "pit_vintages": e.pit_vintages,
            }));
        }
    }
    let full: [u8; 32] = fingerprint.finalize().into();
    let fp = short(&full);
    let paged = paginate(bridge, tool, args, page, &fp, &items, size)?;
    Ok(json!({
        "kind": "catalog",
        "items": paged.rows,
        "page": page_json("rows", paged.rows.len(), paged.total, size, paged.next_cursor),
        "provenance": {
            "pit_enforced": true,
            "datasets_listed": entries_total,
            "dataset_fingerprint": hex(&full),
        },
    }))
}

fn bar_json(b: &RawOhlcvBar) -> Value {
    json!({
        "ts": ns_text(b.timestamp_ns),
        "open": b.open,
        "high": b.high,
        "low": b.low,
        "close": b.close,
        "volume": b.volume,
    })
}

async fn prices(
    bridge: &McpBridge,
    tool: &str,
    args: &Map<String, Value>,
    page: &Page,
) -> Result<Value, ToolError> {
    check_keys(
        args,
        &[
            "as_of",
            "figi",
            "adjustment",
            "start",
            "end",
            "mode",
            "page_size",
            "cursor",
        ],
    )?;
    let figi = Figi::parse(req_str(args, "figi")?).map_err(|_| bad("figi is not a valid FIGI"))?;
    let adjustment = req_str(args, "adjustment")?;
    let mode = match adjustment {
        "raw" => PriceAdjustmentMode::Raw,
        "split_adjusted" => PriceAdjustmentMode::SplitAdjusted,
        "total_return" => PriceAdjustmentMode::TotalReturn,
        _ => {
            return Err(bad(&format!(
                "adjustment must be one of {}",
                MCP_ADJUSTMENTS.join(", ")
            )))
        }
    };
    let summary = summary_mode(args)?;
    let size = page_size(args, MCP_MAX_JSON_ROWS, MCP_DEFAULT_PAGE_SIZE)?;
    let as_of_ns = ts_ns(page.as_of);
    let start = opt_str(args, "start")?
        .map(|t| bar_bound(t, "start", false))
        .transpose()?
        .unwrap_or(0);
    let end = opt_str(args, "end")?
        .map(|t| bar_bound(t, "end", true))
        .transpose()?
        .unwrap_or(as_of_ns)
        .min(as_of_ns);
    if start > end {
        return Err(bad("start is after end (or after as_of)"));
    }
    let reader = bridge.reader().await.map_err(storage_error)?;
    let (batch, prov) = reader
        .query_raw_ohlcv_arrow(&figi, start, end, as_of_ns)
        .await
        .map_err(storage_error)?;
    let raw = batch.to_ohlcv_bars().map_err(|_| ToolError {
        code: STORAGE,
        message: "stored bars could not be decoded".to_owned(),
    })?;
    let (bars, applied, fp) = if mode == PriceAdjustmentMode::Raw {
        (raw, 0_usize, short(&prov.dataset_fingerprint))
    } else {
        let (events, aprov) = reader
            .query_corporate_actions(&figi, page.as_of, None, None)
            .await
            .map_err(storage_error)?;
        let first = raw.first().map_or(i64::MAX, |b| b.timestamp_ns);
        let last = raw.last().map_or(i64::MIN, |b| b.timestamp_ns);
        let applied = events
            .iter()
            .filter(|e| {
                bar_bound(&e.ex_date.to_string(), "ex_date", false)
                    .is_ok_and(|ns| ns > first && ns <= last)
            })
            .count();
        let adjusted = compute_adjusted_ohlcv(&raw, &events, mode, page.as_of)
            .map_err(|_| bad("the stored corporate actions cannot adjust these bars"))?;
        let mut both = prov.dataset_fingerprint.to_vec();
        both.extend_from_slice(&aprov.dataset_fingerprint);
        let full: [u8; 32] = Sha256::digest(&both).into();
        (adjusted, applied, short(&full))
    };
    let extra = Some(("actions_applied", json!(applied)));
    if summary {
        let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
        let first_close = closes.first().copied();
        let last_close = closes.last().copied();
        let period_return = match (first_close, last_close) {
            (Some(f), Some(l)) if f != 0.0 => Some(l / f - 1.0),
            _ => None,
        };
        let avg_volume = if bars.is_empty() {
            None
        } else {
            #[allow(clippy::cast_precision_loss)]
            Some(bars.iter().map(|b| b.volume).sum::<f64>() / bars.len() as f64)
        };
        let sample: Vec<Value> = bars
            .iter()
            .rev()
            .take(MCP_SUMMARY_SAMPLE)
            .rev()
            .map(bar_json)
            .collect();
        return Ok(json!({
            "kind": "ohlcv_summary",
            "figi": figi.as_str(),
            "adjustment": adjustment,
            "bars": bars.len(),
            "first_ts": bars.first().map(|b| ns_text(b.timestamp_ns)),
            "last_ts": bars.last().map(|b| ns_text(b.timestamp_ns)),
            "first_close": first_close,
            "last_close": last_close,
            "period_return": period_return,
            "min_close": closes.iter().copied().reduce(f64::min),
            "max_close": closes.iter().copied().reduce(f64::max),
            "avg_volume": avg_volume,
            "actions_applied": applied,
            "sample": sample,
            "page": page_json("summary", sample.len(), bars.len(), MCP_SUMMARY_SAMPLE, None),
            "provenance": provenance(&prov, extra),
        }));
    }
    let paged = paginate(bridge, tool, args, page, &fp, &bars, size)?;
    Ok(json!({
        "kind": "ohlcv_rows",
        "figi": figi.as_str(),
        "adjustment": adjustment,
        "actions_applied": applied,
        "bars": paged.rows.iter().map(bar_json).collect::<Vec<_>>(),
        "page": page_json("rows", paged.rows.len(), paged.total, size, paged.next_cursor),
        "provenance": provenance(&prov, extra),
    }))
}

#[derive(Clone)]
struct Obs {
    date: String,
    value: f64,
    known_at: String,
    realtime_end: Option<String>,
    vintage_id: String,
    is_preliminary: bool,
    source_provider: String,
}

impl Obs {
    fn json(&self) -> Value {
        json!({
            "observation_date": self.date,
            "value": self.value,
            "known_at": self.known_at,
            "realtime_end": self.realtime_end,
            "vintage_id": self.vintage_id,
            "is_preliminary": self.is_preliminary,
            "source_provider": self.source_provider,
            "personal_use": is_personal_use_provider_id(&self.source_provider),
        })
    }
}

fn observations(batch: &sentinel_core::AnalyticalBatch) -> Result<Vec<Obs>, ToolError> {
    use arrow_array::{
        Array, BooleanArray, Date32Array, Float64Array, StringArray, TimestampNanosecondArray,
    };
    let rb = batch.record_batch();
    let decode = || ToolError {
        code: STORAGE,
        message: "stored observations could not be decoded".to_owned(),
    };
    let dates = rb
        .column(1)
        .as_any()
        .downcast_ref::<Date32Array>()
        .ok_or_else(decode)?;
    let known = rb
        .column(2)
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .ok_or_else(decode)?;
    let rt_end = rb
        .column(3)
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .ok_or_else(decode)?;
    let vintages = rb
        .column(4)
        .as_any()
        .downcast_ref::<StringArray>()
        .ok_or_else(decode)?;
    let values = rb
        .column(5)
        .as_any()
        .downcast_ref::<Float64Array>()
        .ok_or_else(decode)?;
    let prelim = rb
        .column(6)
        .as_any()
        .downcast_ref::<BooleanArray>()
        .ok_or_else(decode)?;
    let providers = rb
        .column(7)
        .as_any()
        .downcast_ref::<StringArray>()
        .ok_or_else(decode)?;
    let epoch = jiff::civil::date(1970, 1, 1);
    (0..rb.num_rows())
        .map(|i| {
            let date = epoch
                .checked_add(jiff::Span::new().days(i64::from(dates.value(i))))
                .map_err(|_| decode())?;
            Ok(Obs {
                date: date.to_string(),
                value: values.value(i),
                known_at: ns_text(known.value(i)).as_str().unwrap_or("").to_owned(),
                realtime_end: (!rt_end.is_null(i))
                    .then(|| ns_text(rt_end.value(i)).as_str().map(str::to_owned))
                    .flatten(),
                vintage_id: vintages.value(i).to_owned(),
                is_preliminary: prelim.value(i),
                source_provider: providers.value(i).to_owned(),
            })
        })
        .collect()
}

async fn macro_pit(
    bridge: &McpBridge,
    tool: &str,
    args: &Map<String, Value>,
    page: &Page,
) -> Result<Value, ToolError> {
    check_keys(
        args,
        &[
            "as_of",
            "series_id",
            "start",
            "end",
            "include_preliminary",
            "mode",
            "page_size",
            "cursor",
        ],
    )?;
    let series_id =
        SeriesId::new(req_str(args, "series_id")?).map_err(|_| bad("series_id is not valid"))?;
    let start = opt_date(args, "start")?;
    let end = opt_date(args, "end")?;
    if let (Some(s), Some(e)) = (start, end) {
        if s > e {
            return Err(bad("start is after end"));
        }
    }
    let include_preliminary = match args.get("include_preliminary") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("include_preliminary must be true or false")),
    };
    let summary = summary_mode(args)?;
    let size = page_size(args, MCP_MAX_JSON_ROWS, MCP_DEFAULT_PAGE_SIZE)?;
    let query = PointInTimeQuery {
        series_id: series_id.clone(),
        as_of_date: page.as_of,
        start_observation: start,
        end_observation: end,
        include_preliminary,
    };
    let reader = bridge.reader().await.map_err(storage_error)?;
    let (batch, prov) = reader
        .query_macro_pit_arrow(&query)
        .await
        .map_err(storage_error)?;
    let obs = observations(&batch)?;
    if summary {
        let values: Vec<f64> = obs.iter().map(|o| o.value).collect();
        #[allow(clippy::cast_precision_loss)]
        let mean = (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64);
        let sample: Vec<Value> = obs
            .iter()
            .rev()
            .take(MCP_SUMMARY_SAMPLE)
            .rev()
            .map(Obs::json)
            .collect();
        return Ok(json!({
            "kind": "macro_summary",
            "series_id": series_id.as_str(),
            "count": obs.len(),
            "first_observation": obs.first().map(|o| o.date.clone()),
            "last_observation": obs.last().map(|o| o.date.clone()),
            "last_value": obs.last().map(|o| o.value),
            "last_known_at": obs.last().map(|o| o.known_at.clone()),
            "min": values.iter().copied().reduce(f64::min),
            "max": values.iter().copied().reduce(f64::max),
            "mean": mean,
            "preliminary_count": obs.iter().filter(|o| o.is_preliminary).count(),
            "sample": sample,
            "page": page_json("summary", sample.len(), obs.len(), MCP_SUMMARY_SAMPLE, None),
            "provenance": provenance(&prov, None),
        }));
    }
    let fp = short(&prov.dataset_fingerprint);
    let paged = paginate(bridge, tool, args, page, &fp, &obs, size)?;
    Ok(json!({
        "kind": "macro_rows",
        "series_id": series_id.as_str(),
        "observations": paged.rows.iter().map(Obs::json).collect::<Vec<_>>(),
        "page": page_json("rows", paged.rows.len(), paged.total, size, paged.next_cursor),
        "provenance": provenance(&prov, None),
    }))
}

fn action_kind(kind: CorporateActionKind) -> &'static str {
    match kind {
        CorporateActionKind::Split => "split",
        CorporateActionKind::ReverseSplit => "reverse_split",
        CorporateActionKind::Dividend => "dividend",
        CorporateActionKind::Jcp => "jcp",
        CorporateActionKind::Bonus => "bonus",
        CorporateActionKind::Subscription => "subscription",
        CorporateActionKind::Spinoff => "spinoff",
    }
}

fn action_json(e: &CorporateActionEvent) -> Value {
    json!({
        "kind": action_kind(e.kind),
        "ex_date": e.ex_date.to_string(),
        "record_date": e.record_date.map(|d| d.to_string()),
        "pay_date": e.pay_date.map(|d| d.to_string()),
        "known_at": e.known_at.to_string(),
        "ratio_numerator": e.ratio_numerator,
        "ratio_denominator": e.ratio_denominator,
        "cash_amount": e.cash_amount,
        "currency": e.currency.as_str(),
        "source_provider": e.source_provider.as_str(),
        "personal_use": is_personal_use_provider_id(e.source_provider.as_str()),
    })
}

async fn actions(
    bridge: &McpBridge,
    tool: &str,
    args: &Map<String, Value>,
    page: &Page,
) -> Result<Value, ToolError> {
    check_keys(
        args,
        &[
            "as_of",
            "figi",
            "ex_date_start",
            "ex_date_end",
            "kinds",
            "page_size",
            "cursor",
        ],
    )?;
    let figi = Figi::parse(req_str(args, "figi")?).map_err(|_| bad("figi is not a valid FIGI"))?;
    let start = opt_date(args, "ex_date_start")?;
    let end = opt_date(args, "ex_date_end")?;
    if let (Some(s), Some(e)) = (start, end) {
        if s > e {
            return Err(bad("ex_date_start is after ex_date_end"));
        }
    }
    let kinds: Option<Vec<String>> = match args.get("kinds") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) if items.len() <= MCP_ACTION_KINDS.len() => Some(
            items
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|k| MCP_ACTION_KINDS.contains(k))
                        .map(str::to_owned)
                        .ok_or_else(|| bad("kinds holds an unknown corporate-action kind"))
                })
                .collect::<Result<_, _>>()?,
        ),
        Some(_) => return Err(bad("kinds must be an array of corporate-action kinds")),
    };
    let size = page_size(args, MCP_MAX_JSON_ROWS, MCP_DEFAULT_PAGE_SIZE)?;
    let reader = bridge.reader().await.map_err(storage_error)?;
    let (events, prov) = reader
        .query_corporate_actions(&figi, page.as_of, start, end)
        .await
        .map_err(storage_error)?;
    let events: Vec<CorporateActionEvent> = events
        .into_iter()
        .filter(|e| {
            kinds
                .as_ref()
                .is_none_or(|k| k.iter().any(|k| k == action_kind(e.kind)))
        })
        .collect();
    let fp = short(&prov.dataset_fingerprint);
    let paged = paginate(bridge, tool, args, page, &fp, &events, size)?;
    Ok(json!({
        "kind": "corporate_actions",
        "figi": figi.as_str(),
        "events": paged.rows.iter().map(action_json).collect::<Vec<_>>(),
        "page": page_json("rows", paged.rows.len(), paged.total, size, paged.next_cursor),
        "provenance": provenance(&prov, None),
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn args_hash_ignores_key_order_and_cursor_digest_ignores_cursor() {
        let a: Map<String, Value> =
            serde_json::from_str(r#"{"figi":"X","as_of":"now"}"#).unwrap();
        let b: Map<String, Value> =
            serde_json::from_str(r#"{"as_of":"now","figi":"X"}"#).unwrap();
        assert_eq!(args_sha256(&a), args_sha256(&b));
        let mut c = b.clone();
        c.insert("cursor".into(), Value::String("abc".into()));
        assert_eq!(args_digest(&a), args_digest(&c));
        assert_ne!(args_sha256(&a), args_sha256(&c));
    }

    #[test]
    fn cursors_round_trip_and_refuse_tampering() {
        let key = [7_u8; 32];
        let args: Map<String, Value> =
            serde_json::from_str(r#"{"series_id":"US:CPI","as_of":"now"}"#).unwrap();
        let at: Timestamp = "2026-12-10T15:00:00Z".parse().unwrap();
        let c = mint_cursor(&key, "t", &args, at, "ff", 250);
        assert!(c.len() <= MCP_MAX_CURSOR_LEN);
        let p = open_cursor(&key, "t", &args, &c).unwrap();
        assert_eq!((p.as_of, p.offset), (at, 250));
        assert_eq!(p.fingerprint.as_deref(), Some("ff"));
        // Other tool, other arguments, other key, a flipped byte: all invalid.
        assert!(open_cursor(&key, "u", &args, &c).is_err());
        let mut other = args.clone();
        other.insert("start".into(), Value::String("2020-01-01".into()));
        assert!(open_cursor(&key, "t", &other, &c).is_err());
        assert!(open_cursor(&[8_u8; 32], "t", &args, &c).is_err());
        let mut flipped = c.clone().into_bytes();
        flipped[10] = if flipped[10] == b'0' { b'1' } else { b'0' };
        let flipped = String::from_utf8(flipped).unwrap();
        assert_eq!(
            open_cursor(&key, "t", &args, &flipped).err().map(|e| e.code),
            Some(CURSOR_INVALID)
        );
    }

    #[test]
    fn as_of_is_required_and_capped_at_now() {
        let now: Timestamp = "2026-12-10T15:00:00Z".parse().unwrap();
        let m = |s: &str| serde_json::from_str::<Map<String, Value>>(s).unwrap();
        assert!(resolve_as_of(&m("{}"), now).is_err());
        assert!(resolve_as_of(&m(r#"{"as_of":"yesterday"}"#), now).is_err());
        assert_eq!(resolve_as_of(&m(r#"{"as_of":"now"}"#), now).unwrap(), now);
        assert_eq!(
            resolve_as_of(&m(r#"{"as_of":"2030-01-01T00:00:00Z"}"#), now).unwrap(),
            now
        );
        assert_eq!(
            resolve_as_of(&m(r#"{"as_of":"2026-01-01T00:00:00-03:00"}"#), now).unwrap(),
            "2026-01-01T03:00:00Z".parse::<Timestamp>().unwrap()
        );
    }
}
