//! Shell and tools ops (batch I): `fields.catalog` (`FLDS`), `market.clock` (`CLOCK`),
//! `snapshot.manage` (`SNAP`), `table.export` (`XL`) and `prices.import` (`IMPORT`).
//!
//! Rule S4: the host owns every durable value. Snapshots live in the SQLite `user_state`
//! table (namespace `snapshots`, reserved to this op); exports are files the host writes
//! under `<data_root>/exports`; COTAHIST files are read only from `<data_root>/import`
//! (B3 forbids automated collection: the user downloads the file and drops it there), and
//! their bars reach storage through the ingest service's single writer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::calendar::{self, CalendarId, MarketPhase};
use sentinel_core::shp1::{INVALID_ARGUMENT, STORAGE};

/// A snapshot or file that does not exist (`INVALID_ARGUMENT`: the id or name is wrong).
const NOT_FOUND: &str = INVALID_ARGUMENT;
use sentinel_core::tools::{
    ExportFileDto, ExportFormat, FieldsReq, FieldsResp, ImportFileDto, MarketClockDto,
    MarketClockReq, MarketClockResp, PricesImportReq, PricesImportResp, SnapshotMetaDto,
    SnapshotReq, SnapshotResp, TableDto, TableExportReq, TableExportResp, MAX_SNAPSHOTS,
    SNAPSHOTS_NS, SNAPSHOT_SCHEMA,
};
use sentinel_core::{ExchangeMic, Figi};
use sentinel_providers::official::b3_cotahist::B3Cotahist;
use sentinel_storage::StateStore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::clock::{rfc3339, HostClock};
use crate::ingest::jobs::Ingest;

type OpResult<T> = Result<T, (&'static str, &'static str)>;

/// Largest COTAHIST file the host reads (an annual archive is about 100 MB).
const MAX_IMPORT_BYTES: u64 = 512 * 1024 * 1024;

fn storage_err<E>(_: E) -> (&'static str, &'static str) {
    (STORAGE, "tools storage failed")
}

/// The stored value of one snapshot (`user_state` row of namespace `snapshots`).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSnapshot {
    meta: SnapshotMetaDto,
    /// The canonical document: exactly the bytes hashed.
    document: String,
}

/// The canonical snapshot document. Field order is fixed by the struct, so the bytes of
/// a given content are always the same.
#[derive(Debug, Serialize)]
struct SnapshotDoc<'a> {
    schema: &'static str,
    id: u64,
    created_at: &'a str,
    app_version: &'static str,
    command: &'a str,
    title: &'a str,
    source: &'a str,
    columns: &'a [String],
    rows: &'a [Vec<Option<String>>],
}

/// Lower-case hex SHA-256.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The tools service.
pub struct ToolsService {
    clock: Arc<dyn HostClock>,
    state: StateStore,
    ingest: Arc<Ingest>,
    exports_dir: PathBuf,
    import_dir: PathBuf,
    snapshot_lock: tokio::sync::Mutex<()>,
}

impl ToolsService {
    /// A service writing under `data_root`.
    #[must_use]
    pub fn new(
        clock: Arc<dyn HostClock>,
        state: StateStore,
        ingest: Arc<Ingest>,
        data_root: &Path,
    ) -> Self {
        Self {
            clock,
            state,
            ingest,
            exports_dir: data_root.join("exports"),
            import_dir: data_root.join("import"),
            snapshot_lock: tokio::sync::Mutex::new(()),
        }
    }

    // ------------------------------------------------------------------ fields.catalog

    /// The field dictionary.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT`.
    pub fn fields(&self, req: &FieldsReq) -> OpResult<FieldsResp> {
        req.validate()
            .map_err(|_| (INVALID_ARGUMENT, "invalid fields.catalog request"))?;
        Ok(sentinel_core::tools::search_fields(req))
    }

    // ------------------------------------------------------------------ market.clock

    /// Clocks and session phases of the calendar's markets at the host's now.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT`.
    pub fn clock(&self, req: &MarketClockReq) -> OpResult<MarketClockResp> {
        req.validate()
            .map_err(|_| (INVALID_ARGUMENT, "invalid market.clock request"))?;
        let now = self.clock.now();
        let ids: Vec<String> = if req.markets.is_empty() {
            calendar::MARKETS.iter().map(|m| m.id.to_owned()).collect()
        } else {
            req.markets.iter().map(|m| m.to_ascii_uppercase()).collect()
        };
        let mut markets = Vec::new();
        let mut unknown = Vec::new();
        for id in ids {
            match market_clock(&id, now) {
                Some(dto) => markets.push(dto),
                None => unknown.push(id),
            }
        }
        Ok(MarketClockResp {
            now: rfc3339(now),
            markets,
            unknown,
        })
    }

    // ------------------------------------------------------------------ snapshot.manage

    async fn stored(&self) -> OpResult<Vec<StoredSnapshot>> {
        let rows = self
            .state
            .list_user_state(SNAPSHOTS_NS)
            .await
            .map_err(storage_err)?;
        let mut out: Vec<StoredSnapshot> = rows
            .into_iter()
            .filter_map(|(_, json, _)| serde_json::from_str(&json).ok())
            .collect();
        out.sort_by_key(|s| std::cmp::Reverse(s.meta.id));
        Ok(out)
    }

    async fn one(&self, id: u64) -> OpResult<StoredSnapshot> {
        let json = self
            .state
            .user_state(SNAPSHOTS_NS, &snapshot_key(id))
            .await
            .map_err(storage_err)?
            .ok_or((NOT_FOUND, "no such snapshot"))?;
        serde_json::from_str(&json).map_err(|_| (STORAGE, "unreadable snapshot"))
    }

    /// `snapshot.manage`.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT`, `NOT_FOUND`, `STORAGE`.
    pub async fn snapshot(&self, req: SnapshotReq) -> OpResult<SnapshotResp> {
        req.validate()
            .map_err(|_| (INVALID_ARGUMENT, "invalid snapshot.manage request"))?;
        let resp = |items: Vec<SnapshotMetaDto>| SnapshotResp {
            items,
            schema: SNAPSHOT_SCHEMA.to_owned(),
            ..SnapshotResp::default()
        };
        match req {
            SnapshotReq::List => {
                let all = self.stored().await?;
                let total_bytes = all.iter().map(|s| s.meta.bytes).sum();
                Ok(SnapshotResp {
                    total_bytes,
                    ..resp(all.into_iter().map(|s| s.meta).collect())
                })
            }
            SnapshotReq::Put {
                command,
                title,
                source,
                table,
            } => {
                let _guard = self.snapshot_lock.lock().await;
                let all = self.stored().await?;
                if all.len() >= MAX_SNAPSHOTS {
                    return Err((INVALID_ARGUMENT, "too many snapshots; delete some first"));
                }
                let id = all.iter().map(|s| s.meta.id).max().unwrap_or(0) + 1;
                let created_at = rfc3339(self.clock.now());
                let document = serde_json::to_string(&SnapshotDoc {
                    schema: SNAPSHOT_SCHEMA,
                    id,
                    created_at: &created_at,
                    app_version: env!("CARGO_PKG_VERSION"),
                    command: &command,
                    title: &title,
                    source: &source,
                    columns: &table.columns,
                    rows: &table.rows,
                })
                .map_err(storage_err)?;
                let meta = SnapshotMetaDto {
                    id,
                    created_at,
                    command,
                    title,
                    source,
                    rows: u32::try_from(table.rows.len()).unwrap_or(u32::MAX),
                    cols: u32::try_from(table.columns.len()).unwrap_or(u32::MAX),
                    sha256: sha256_hex(document.as_bytes()),
                    bytes: document.len() as u64,
                };
                let stored = StoredSnapshot { meta, document };
                let json = serde_json::to_string(&stored).map_err(storage_err)?;
                if json.len() > sentinel_core::utility::MAX_USER_STATE_VALUE {
                    return Err((INVALID_ARGUMENT, "the table is too large for a snapshot"));
                }
                self.state
                    .put_user_state(SNAPSHOTS_NS, &snapshot_key(id), &json, self.clock.now())
                    .await
                    .map_err(storage_err)?;
                Ok(resp(vec![stored.meta]))
            }
            SnapshotReq::Get { id } => {
                let s = self.one(id).await?;
                Ok(SnapshotResp {
                    document: Some(s.document),
                    ..resp(vec![s.meta])
                })
            }
            SnapshotReq::Verify { id } => {
                let s = self.one(id).await?;
                let ok = sha256_hex(s.document.as_bytes()) == s.meta.sha256;
                Ok(SnapshotResp {
                    verified: Some(ok),
                    ..resp(vec![s.meta])
                })
            }
            SnapshotReq::Delete { id } => {
                self.state
                    .delete_user_state(SNAPSHOTS_NS, &snapshot_key(id))
                    .await
                    .map_err(storage_err)?;
                Ok(resp(Vec::new()))
            }
            SnapshotReq::Export { id, format } => {
                let s = self.one(id).await?;
                let (ext, body) = if format == ExportFormat::Json {
                    ("json", s.document.clone().into_bytes())
                } else {
                    let doc: SnapshotDocOwned =
                        serde_json::from_str(&s.document).map_err(storage_err)?;
                    let mut text = String::new();
                    for (k, v) in [
                        ("schema", SNAPSHOT_SCHEMA),
                        ("command", s.meta.command.as_str()),
                        ("title", s.meta.title.as_str()),
                        ("source", s.meta.source.as_str()),
                        ("created_at", s.meta.created_at.as_str()),
                        ("sha256", s.meta.sha256.as_str()),
                    ] {
                        text.push_str(&format!("# {k}: {}\r\n", one_line(v)));
                    }
                    text.push_str(&delimited(
                        &TableDto {
                            columns: doc.columns,
                            rows: doc.rows,
                        },
                        ',',
                    ));
                    ("csv", with_bom(&text))
                };
                let path = self.write_export(&format!("snap-{id}"), ext, body).await?;
                Ok(SnapshotResp {
                    path: Some(path),
                    ..resp(vec![s.meta])
                })
            }
        }
    }

    // ------------------------------------------------------------------ table.export

    async fn write_export(&self, stem: &str, ext: &str, body: Vec<u8>) -> OpResult<String> {
        let dir = self.exports_dir.clone();
        let stamp = self
            .clock
            .now()
            .to_zoned_datetime(TimeZone::UTC)
            .strftime("%Y%m%d-%H%M%S")
            .to_string();
        let name = format!("{}-{stamp}.{ext}", safe_stem(stem));
        let path = dir.join(&name);
        let target = path.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(&target, body)
        })
        .await
        .map_err(storage_err)?
        .map_err(|_| (STORAGE, "cannot write the export file"))?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// `table.export`.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT`, `STORAGE`.
    pub async fn export(&self, req: TableExportReq) -> OpResult<TableExportResp> {
        req.validate()
            .map_err(|_| (INVALID_ARGUMENT, "invalid table.export request"))?;
        let folder = self.exports_dir.to_string_lossy().into_owned();
        match req {
            TableExportReq::Write {
                name,
                format,
                table,
            } => {
                let (ext, body) = match format {
                    ExportFormat::Tsv => ("tsv", with_bom(&delimited(&table, '\t'))),
                    _ => ("csv", with_bom(&delimited(&table, ','))),
                };
                let path = self.write_export(&name, ext, body).await?;
                Ok(TableExportResp {
                    folder,
                    path: Some(path),
                    rows: u32::try_from(table.rows.len()).unwrap_or(u32::MAX),
                    files: Vec::new(),
                })
            }
            TableExportReq::List => {
                let dir = self.exports_dir.clone();
                let files = tokio::task::spawn_blocking(move || list_files(&dir, |_| true))
                    .await
                    .map_err(storage_err)?;
                Ok(TableExportResp {
                    folder,
                    files: files
                        .into_iter()
                        .map(|(name, bytes, modified)| ExportFileDto {
                            name,
                            bytes,
                            modified: modified.map(rfc3339),
                        })
                        .collect(),
                    ..TableExportResp::default()
                })
            }
        }
    }

    // ------------------------------------------------------------------ prices.import

    /// `prices.import`.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT`, `NOT_FOUND`, `STORAGE`.
    pub async fn import(&self, req: PricesImportReq) -> OpResult<PricesImportResp> {
        req.validate()
            .map_err(|_| (INVALID_ARGUMENT, "invalid prices.import request"))?;
        let folder = self.import_dir.to_string_lossy().into_owned();
        match req {
            PricesImportReq::List => {
                let dir = self.import_dir.clone();
                let files = tokio::task::spawn_blocking(move || {
                    let _ = std::fs::create_dir_all(&dir);
                    list_files(&dir, sentinel_core::tools::is_cotahist_name)
                })
                .await
                .map_err(storage_err)?;
                Ok(PricesImportResp {
                    folder,
                    files: files
                        .into_iter()
                        .map(|(name, bytes, _)| ImportFileDto { name, bytes })
                        .collect(),
                    ..PricesImportResp::default()
                })
            }
            PricesImportReq::Run { file, items } => {
                // `file` is a validated bare name: it cannot leave the import folder.
                let path = self.import_dir.join(&file);
                let tickers: HashSet<String> = items
                    .iter()
                    .map(|i| i.ticker.to_ascii_uppercase())
                    .collect();
                let parsed = tokio::task::spawn_blocking(move || {
                    let meta = std::fs::metadata(&path).map_err(|_| (NOT_FOUND, "no such file"))?;
                    if meta.len() > MAX_IMPORT_BYTES {
                        return Err((INVALID_ARGUMENT, "the file is too large"));
                    }
                    let bytes =
                        std::fs::read(&path).map_err(|_| (STORAGE, "cannot read the file"))?;
                    B3Cotahist::cash_bars_for_tickers(&bytes, &tickers)
                        .map_err(|_| (INVALID_ARGUMENT, "not a readable COTAHIST file"))
                })
                .await
                .map_err(storage_err)??;
                let (by_ticker, records) = parsed;
                let mut results = Vec::with_capacity(items.len());
                for item in items {
                    let ticker = item.ticker.to_ascii_uppercase();
                    let Ok(figi) = Figi::parse(&item.figi) else {
                        continue;
                    };
                    let bars = by_ticker.get(&ticker).map_or(&[][..], Vec::as_slice);
                    results.push(self.ingest.import_cotahist(&figi, &ticker, bars).await);
                }
                Ok(PricesImportResp {
                    folder,
                    files: Vec::new(),
                    results,
                    records,
                })
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct SnapshotDocOwned {
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
}

fn snapshot_key(id: u64) -> String {
    format!("{id:010}")
}

fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

/// `[A-Za-z0-9._-]`, other characters as `_`, at most 64 characters.
fn safe_stem(s: &str) -> String {
    let out: String = s
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let out = out.trim_matches('.').to_owned();
    if out.is_empty() {
        "export".to_owned()
    } else {
        out
    }
}

fn with_bom(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 3);
    out.extend_from_slice(b"\xEF\xBB\xBF");
    out.extend_from_slice(text.as_bytes());
    out
}

/// RFC 4180 text (CRLF lines); a cell starting with `= + - @` is prefixed with `'` so a
/// spreadsheet never evaluates it as a formula.
fn delimited(table: &TableDto, sep: char) -> String {
    let cell = |s: &str| -> String {
        let s = if s.starts_with(['=', '+', '@'])
            || (s.starts_with('-') && s.parse::<f64>().is_err())
        {
            format!("'{s}")
        } else {
            s.to_owned()
        };
        if s.contains(sep) || s.contains('"') || s.contains('\n') || s.contains('\r') {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s
        }
    };
    let mut out = String::new();
    let line = |cells: Vec<String>| cells.join(&sep.to_string());
    out.push_str(&line(table.columns.iter().map(|c| cell(c)).collect()));
    out.push_str("\r\n");
    for row in &table.rows {
        let cells: Vec<String> = (0..table.columns.len())
            .map(|i| cell(row.get(i).and_then(|c| c.as_deref()).unwrap_or("")))
            .collect();
        out.push_str(&line(cells));
        out.push_str("\r\n");
    }
    out
}

/// Files of `dir` (not directories) whose name passes `keep`, newest first.
fn list_files(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<(String, u64, Option<Timestamp>)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, u64, Option<Timestamp>)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if !keep(&name) {
                return None;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| Timestamp::try_from(t).ok());
            Some((name, meta.len(), modified))
        })
        .collect();
    out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    out
}

fn market_clock(id: &str, now: Timestamp) -> Option<MarketClockDto> {
    let cal_id = match id {
        "FX" => CalendarId::Fx,
        "GLBX" => CalendarId::CmeGlobex,
        mic => CalendarId::Mic(ExchangeMic::parse(mic).ok()?),
    };
    let m = calendar::market(&cal_id).ok()?;
    let status = calendar::status(&cal_id, now).ok()?;
    let tz = TimeZone::get(m.zone).ok()?;
    let zoned = now.to_zoned_datetime(tz);
    let phase = match status.phase {
        MarketPhase::Open => "open",
        MarketPhase::BeforeOpen => "before_open",
        MarketPhase::Break => "break",
        MarketPhase::AfterClose => "after_close",
        MarketPhase::Weekend => "weekend",
        MarketPhase::Holiday => "holiday",
    };
    let coverage = match status.coverage {
        calendar::Coverage::Full => "full",
        calendar::Coverage::Approximate => "approximate",
        calendar::Coverage::NotModelled => "not_modelled",
    };
    let sessions = match m.hours {
        calendar::HoursRule::FxWeek => vec!["Sun 17:00-Fri 17:00 (New York)".to_owned()],
        calendar::HoursRule::CmeGlobex => vec!["Sun 18:00-Fri 17:00, break 17:00-18:00".to_owned()],
        _ => m
            .sessions
            .iter()
            .map(|s| {
                format!(
                    "{:02}:{:02}-{:02}:{:02}",
                    s.open.0, s.open.1, s.close.0, s.close.1
                )
            })
            .collect(),
    };
    Some(MarketClockDto {
        id: m.id.to_owned(),
        name: m.name.to_owned(),
        zone: m.zone.to_owned(),
        local: zoned.strftime("%Y-%m-%dT%H:%M:%S").to_string(),
        utc_offset: zoned.strftime("%:z").to_string(),
        phase: phase.to_owned(),
        next_open: rfc3339(status.next_open),
        next_close: status.next_close.map(rfc3339),
        sessions,
        coverage: coverage.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn delimited_quotes_and_defuses_formulas() {
        let t = TableDto {
            columns: vec!["a".into(), "b".into()],
            rows: vec![
                vec![Some("=SUM(A1)".into()), Some("x,y".into())],
                vec![Some("-1.5".into()), None],
            ],
        };
        assert_eq!(delimited(&t, ','), "a,b\r\n'=SUM(A1),\"x,y\"\r\n-1.5,\r\n");
        assert_eq!(safe_stem("PETR4 B3/FA"), "PETR4_B3_FA");
        assert_eq!(safe_stem(".."), "export");
    }

    #[test]
    fn clock_answers_known_markets() {
        let now: Timestamp = "2026-12-09T15:00:00Z".parse().unwrap();
        let nyse = market_clock("XNYS", now).unwrap();
        assert_eq!(nyse.phase, "open");
        assert_eq!(nyse.utc_offset, "-05:00");
        assert!(market_clock("ZZZZ", now).is_none());
        assert_eq!(market_clock("FX", now).unwrap().phase, "open");
    }
}
