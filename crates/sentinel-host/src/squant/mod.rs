//! `SQQ` host execution (SQuant batch SQ-2, SPEC-0015 M2/M3 lean).
//!
//! `squant.query.validate` compiles; `squant.query.run` compiles, refreshes the stored data
//! the query names through the host's own provider paths (rate limits, budgets and
//! single-flight unchanged), runs the plan in a fresh in-memory DuckDB over read-only views
//! of the store ([`sources`]) and answers an Arrow IPC stream. Every scan carries the
//! compiler's knowledge cut-off and the job's `as_of` ceiling is the host clock (Rule D3).

mod sources;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arrow_array::{
    ArrayRef, BooleanArray, Date32Array, Int32Array, Int64Array, RecordBatch,
};
use arrow_schema::{Field, Schema};
use jiff::Timestamp;
use sentinel_core::macro_catalog::catalog_entry;
use sentinel_core::shp1::{
    HostEvent, MacroSyncReq, SyncState, TriggerSyncReq, DATASET_FUNDAMENTALS,
    DATASET_MACRO_SERIES, DATASET_OHLCV_DAILY,
};
use sentinel_core::squant_wire::{
    SqqCatalogResp, SqqColumnDto, SqqDatasetDto, SqqErrorDto, SqqIngestNoteDto, SqqQueryReq,
    SqqRunResp, SqqValidateResp, MAX_SQQ_ARROW_BYTES,
};
use sentinel_core::Figi;
use sentinel_squant::catalog::{
    fields_catalog_json, functions_registry_json, DatasetId, DatasetProbe, CATALOG_VERSION,
    FUNCTIONS_VERSION,
};
use sentinel_squant::exec::{line_col, literal_figis, macro_series, named_sources, SOURCE_ROOT};
use sentinel_squant::query::{
    self, CompileInput, CompiledQuery, ErrorCode, InputColumn, InputSource, QueryError,
    QueryKwargs, Span, SqlValue,
};
use sentinel_storage::analytical::sqq::{SqqArg, SqqJob, SqqReader};

use crate::runtime::HostInner;

/// Error code for a field or dataset Sentinel has no source for.
pub const NO_DATA_SOURCE: &str = "NO_DATA_SOURCE";
/// Error code for a run that failed after compiling (no user text in the message).
pub const EXEC_FAILED: &str = "EXEC_FAILED";
/// Error code for a result larger than [`MAX_SQQ_ARROW_BYTES`].
pub const RESULT_TOO_LARGE: &str = "RESULT_TOO_LARGE";

/// Wall-clock budget for on-demand ingest before the query runs on what is stored.
const INGEST_WAIT: Duration = Duration::from_secs(25);
/// At most this many refresh jobs per query.
const MAX_INGEST_JOBS: usize = 16;
/// At most this many FIGIs get `fundamentals_pit` rows built per query.
const MAX_FUNDAMENTAL_FIGIS: usize = 2_000;
const MEMORY_LIMIT_MB: u32 = 1_024;
const THREADS: u32 = 2;

/// Catalog field ids that exist in SQQ but have no source in Sentinel's store.
pub const FIELDS_WITHOUT_SOURCE: [&str; 5] = [
    "fa.ebitda",
    "val.ev_ebitda",
    "qual.net_debt_ebitda",
    "ref.lei",
    "ref.open_data_id",
];

/// Universe constructors that need members known only at run time.
const DYNAMIC_UNIVERSES: [&str; 5] = ["members(", "holdings(", "peers(", "saved(", "screen("];

/// The SQQ service: a read-only executor over the host's Parquet root.
pub(crate) struct SqqService {
    reader: SqqReader,
}

fn err_dto(text: &str, code: &str, name: &str, message: String, hint: Option<String>, span: Span) -> SqqErrorDto {
    let (line, col) = line_col(text, span);
    SqqErrorDto {
        code: code.to_owned(),
        name: name.to_owned(),
        message,
        hint,
        start: span.start,
        end: span.end,
        line,
        col,
    }
}

fn query_err(text: &str, e: &QueryError) -> SqqErrorDto {
    let code = if e.code == ErrorCode::DatasetUnavailable {
        NO_DATA_SOURCE
    } else {
        e.code.code()
    };
    err_dto(text, code, e.code.name(), e.message.clone(), e.hint.clone(), e.span)
}

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'.'
}

/// Byte spans of `needle` in `text` as a whole identifier, outside string literals.
fn ident_spans(text: &str, needle: &str) -> Vec<Span> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut in_str = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            in_str = !in_str;
        } else if b == b'\\' && in_str {
            i += 1;
        } else if !in_str
            && bytes[i..].starts_with(needle.as_bytes())
            && (i == 0 || !ident_byte(bytes[i - 1]))
            && bytes
                .get(i + needle.len())
                .is_none_or(|&n| !ident_byte(n))
        {
            out.push(Span::new(i, i + needle.len()));
            i += needle.len();
            continue;
        }
        i += 1;
    }
    out
}

/// `NO_DATA_SOURCE` for every field Sentinel cannot serve.
fn unsupported_fields(text: &str) -> Vec<SqqErrorDto> {
    let mut out = Vec::new();
    for field in FIELDS_WITHOUT_SOURCE {
        for span in ident_spans(text, field) {
            out.push(err_dto(
                text,
                NO_DATA_SOURCE,
                "FieldWithoutSource",
                format!("field `{field}` has no data source in Sentinel"),
                Some("remove the field; Sentinel stores no data for it".to_owned()),
                span,
            ));
        }
    }
    out.sort_by_key(|e| e.start);
    out
}

fn first_span(text: &str, needle: &str) -> Span {
    text.find(needle)
        .map_or_else(Span::default, |i| Span::new(i, i + needle.len()))
}

fn ns(t: Timestamp) -> i64 {
    i64::try_from(t.as_nanosecond()).unwrap_or(i64::MAX)
}

fn column_dtos(schema: &Schema) -> Vec<SqqColumnDto> {
    schema
        .fields()
        .iter()
        .map(|f| SqqColumnDto {
            name: f.name().clone(),
            data_type: format!("{:?}", f.data_type()),
        })
        .collect()
}

fn dataset_names(q: &CompiledQuery) -> Vec<String> {
    q.datasets.iter().map(|d| d.name().to_owned()).collect()
}

/// Standard base64 (RFC 4648, padded).
fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (k, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            if k <= chunk.len() {
                out.push(char::from(T[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn input_batch(schema: &Schema, cols: &[InputColumn]) -> Result<RecordBatch, String> {
    let arrays: Vec<ArrayRef> = cols
        .iter()
        .map(|c| -> ArrayRef {
            match c {
                InputColumn::Int32(v) => Arc::new(Int32Array::from(v.clone())),
                InputColumn::Int64(v) => Arc::new(Int64Array::from(v.clone())),
                InputColumn::Date32(v) => Arc::new(Date32Array::from(v.clone())),
                InputColumn::Bool(v) => Arc::new(BooleanArray::from(v.clone())),
            }
        })
        .collect();
    RecordBatch::try_new(Arc::new(schema.clone()), arrays).map_err(|_| "input table".to_owned())
}

fn arg(v: &SqlValue) -> SqqArg {
    match v {
        SqlValue::Int64(i) => SqqArg::Int64(*i),
        SqlValue::Float64(f) => SqqArg::Float64(*f),
        SqlValue::Utf8(s) | SqlValue::Date(s) => SqqArg::Text(s.clone()),
        SqlValue::Bool(b) => SqqArg::Bool(*b),
    }
}

fn ipc_bytes(batch: &RecordBatch) -> Result<Vec<u8>, String> {
    let mut w = arrow_ipc::writer::StreamWriter::try_new(Vec::new(), &batch.schema())
        .map_err(|_| "ipc".to_owned())?;
    w.write(batch).map_err(|_| "ipc".to_owned())?;
    w.finish().map_err(|_| "ipc".to_owned())?;
    w.into_inner().map_err(|_| "ipc".to_owned())
}

impl SqqService {
    pub(crate) fn new(parquet_root: &Path) -> Self {
        Self {
            reader: SqqReader::new(parquet_root),
        }
    }

    /// The datasets the compiler may plan against: the always-served relations plus the
    /// native optional datasets that have files.
    async fn probe(&self) -> (DatasetProbe, Vec<&'static str>) {
        let mut probe = DatasetProbe::default()
            .with(DatasetId::RawOhlcv)
            .with(DatasetId::CorporateActions)
            .with(DatasetId::MacroPitVintages)
            .with(DatasetId::FundamentalsPit)
            .with_column(DatasetId::FundamentalsPit, "figi")
            .with(DatasetId::EntityMap);
        let mut present = Vec::new();
        for name in sources::NATIVE_OPTIONAL {
            if self.reader.has_files(name).await.unwrap_or(false) {
                if let Some(d) = DatasetId::parse(name) {
                    probe = probe.with(d);
                    if d == DatasetId::EstimatesPit || d == DatasetId::HoldingsPit {
                        probe = probe.with_column(d, "figi");
                    }
                }
                present.push(name);
            }
        }
        (probe, present)
    }

    /// Compiles `req` (pre-checks, kwargs, run-time-only sources). `Err` carries the
    /// errors to show.
    async fn compile(
        &self,
        req: &SqqQueryReq,
        now: Timestamp,
    ) -> Result<CompiledQuery, Vec<SqqErrorDto>> {
        let text = req.text.clone();
        let pre = unsupported_fields(&text);
        if !pre.is_empty() {
            return Err(pre);
        }
        let (probe, _) = self.probe().await;
        let ceiling = Timestamp::from_second(now.as_second()).unwrap_or(now);
        let as_of = req.as_of.clone();
        let t = text.clone();
        let compiled = tokio::task::spawn_blocking(move || {
            let ast = query::parse(&t)?;
            let root = Path::new(SOURCE_ROOT);
            let input = CompileInput {
                ast: &ast,
                datasets: &probe,
                parquet_root: root,
            };
            let kw = QueryKwargs {
                as_of: as_of.clone(),
                as_of_ceiling_ns: Some(ns(ceiling)),
                ..QueryKwargs::default()
            };
            match query::compile_with(input, &kw) {
                Err(e) if e.code == ErrorCode::MissingAsOf && as_of.is_none() => {
                    let kw = QueryKwargs {
                        as_of: Some(ceiling.to_string()),
                        ..kw
                    };
                    query::compile_with(input, &kw)
                }
                other => other,
            }
        })
        .await
        .map_err(|_| {
            vec![err_dto(
                &text,
                EXEC_FAILED,
                "Internal",
                "the compiler task failed".to_owned(),
                None,
                Span::default(),
            )]
        })?
        .map_err(|e| vec![query_err(&text, &e)])?;
        for input in &compiled.inputs {
            let (what, needle) = match &input.source {
                InputSource::Inline(_) => continue,
                InputSource::Watchlists(_) => ("watchlist universes", "watchlist("),
                InputSource::Portfolios(_) => ("project portfolios", "portfolio"),
            };
            return Err(vec![err_dto(
                &text,
                NO_DATA_SOURCE,
                "InputUnavailable",
                format!("{what} are not served to SQQ yet"),
                Some("use ids(...) or members(...)".to_owned()),
                first_span(&text, needle),
            )]);
        }
        Ok(compiled)
    }

    pub(crate) async fn validate(&self, req: &SqqQueryReq, now: Timestamp) -> SqqValidateResp {
        match self.compile(req, now).await {
            Ok(q) => SqqValidateResp {
                ok: true,
                errors: Vec::new(),
                canonical: Some(q.canonical_sqq.clone()),
                explain: Some(query::explain(&q)),
                columns: column_dtos(&q.output_schema),
                datasets: dataset_names(&q),
            },
            Err(errors) => SqqValidateResp {
                ok: false,
                errors,
                canonical: None,
                explain: None,
                columns: Vec::new(),
                datasets: Vec::new(),
            },
        }
    }

    pub(crate) async fn catalog(&self, functions: bool) -> SqqCatalogResp {
        let (_, present) = self.probe().await;
        let mut datasets = Vec::new();
        for d in DatasetId::ALL {
            let state = match d {
                DatasetId::RawOhlcv | DatasetId::CorporateActions | DatasetId::MacroPitVintages => {
                    "stored"
                }
                DatasetId::FundamentalsPit => "derived",
                DatasetId::EntityMap => "derived",
                DatasetId::ExtractedKpis | DatasetId::Portfolios => "no_source",
                other if present.contains(&other.name()) => "stored",
                _ => "no_source",
            };
            datasets.push(SqqDatasetDto {
                name: d.name().to_owned(),
                state: state.to_owned(),
            });
        }
        let (version, json) = if functions {
            (FUNCTIONS_VERSION, functions_registry_json())
        } else {
            (CATALOG_VERSION, fields_catalog_json())
        };
        SqqCatalogResp {
            version: version.to_owned(),
            catalog_json: json.to_owned(),
            datasets,
        }
    }

    pub(crate) async fn run(&self, host: &HostInner, req: &SqqQueryReq) -> SqqRunResp {
        let started = Instant::now();
        let now = host.clock.now();
        let mut resp = SqqRunResp {
            ok: false,
            errors: Vec::new(),
            query_hash: None,
            as_of: None,
            columns: Vec::new(),
            rows: 0,
            arrow_ipc_b64: String::new(),
            datasets: Vec::new(),
            max_known_at: None,
            ingest: Vec::new(),
            explain: None,
            elapsed_ms: 0,
        };
        let q = match self.compile(req, now).await {
            Ok(q) => q,
            Err(errors) => {
                resp.errors = errors;
                resp.elapsed_ms = elapsed(started);
                return resp;
            }
        };
        resp.query_hash = Some(q.query_hash_hex());
        resp.as_of = Some(q.anchor_summary.clone());
        resp.datasets = dataset_names(&q);
        resp.explain = Some(query::explain(&q));
        if req.ingest {
            resp.ingest = refresh(host, &self.reader, req, &q).await;
        }
        match self.execute(req, &q, now).await {
            Ok(batch) => match ipc_bytes(&batch) {
                Ok(bytes) if bytes.len() <= MAX_SQQ_ARROW_BYTES => {
                    resp.ok = true;
                    resp.columns = column_dtos(&batch.schema());
                    resp.rows = batch.num_rows() as u64;
                    resp.arrow_ipc_b64 = base64(&bytes);
                }
                Ok(_) => resp.errors.push(err_dto(
                    &req.text,
                    RESULT_TOO_LARGE,
                    "ResultTooLarge",
                    format!(
                        "the result has {} rows and exceeds the {} byte reply limit",
                        batch.num_rows(),
                        MAX_SQQ_ARROW_BYTES
                    ),
                    Some("narrow the universe, the dates or add `limit`".to_owned()),
                    Span::default(),
                )),
                Err(_) => resp.errors.push(exec_error(&req.text, "the result could not be encoded")),
            },
            Err(message) => resp.errors.push(exec_error(&req.text, &message)),
        }
        resp.elapsed_ms = elapsed(started);
        resp
    }

    async fn execute(
        &self,
        req: &SqqQueryReq,
        q: &CompiledQuery,
        now: Timestamp,
    ) -> Result<RecordBatch, String> {
        let sql = named_sources(&q.sql).map_err(str::to_owned)?;
        let src = sources::sources(&self.reader)
            .await
            .map_err(|_| "the store could not be read".to_owned())?;
        let mut inputs = Vec::new();
        for t in &q.inputs {
            if let InputSource::Inline(cols) = &t.source {
                inputs.push((t.name.to_owned(), input_batch(&t.schema, cols)?));
            }
        }
        if q.datasets.contains(&DatasetId::FundamentalsPit) {
            let figis = fundamental_figis(&self.reader, req, q).await?;
            let batch = sources::fundamentals_input(&self.reader, &figis, now)
                .await
                .map_err(|_| "stored fundamentals could not be read".to_owned())?;
            inputs.push(("sq_src_fundamentals_pit".to_owned(), batch));
        } else {
            inputs.push((
                "sq_src_fundamentals_pit".to_owned(),
                RecordBatch::new_empty(Arc::new(sources::fundamentals_schema())),
            ));
        }
        let mut params = q.params.clone();
        params.sort_by_key(|p| p.index);
        let job = SqqJob {
            raw: src.raw,
            inputs,
            views: src.views,
            sql,
            args: params.iter().map(|p| arg(&p.value)).collect(),
            memory_limit_mb: MEMORY_LIMIT_MB,
            threads: THREADS,
        };
        let batch = self
            .reader
            .run(job)
            .await
            .map_err(|e| format!("query execution failed: {e}"))?;
        rename(batch, &q.output_schema)
    }
}

fn elapsed(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn exec_error(text: &str, message: &str) -> SqqErrorDto {
    err_dto(
        text,
        EXEC_FAILED,
        "ExecutionFailed",
        message.to_owned(),
        None,
        Span::default(),
    )
}

/// Applies the compiler's output names to the positional `c0..cN` columns.
fn rename(batch: RecordBatch, out: &Schema) -> Result<RecordBatch, String> {
    if batch.num_columns() != out.fields().len() {
        return Err("the result shape differs from the compiled schema".to_owned());
    }
    let fields: Vec<Field> = batch
        .schema()
        .fields()
        .iter()
        .zip(out.fields())
        .map(|(got, want)| Field::new(want.name(), got.data_type().clone(), true))
        .collect();
    RecordBatch::try_new(Arc::new(Schema::new(fields)), batch.columns().to_vec())
        .map_err(|_| "the result could not be renamed".to_owned())
}

fn strip_figi(s: &str) -> String {
    s.strip_prefix("FIGI:").unwrap_or(s).to_owned()
}

/// FIGIs that get `fundamentals_pit` rows: those named literally or hinted, or every
/// linked FIGI when the universe is only known at run time.
async fn fundamental_figis(
    reader: &SqqReader,
    req: &SqqQueryReq,
    q: &CompiledQuery,
) -> Result<Vec<String>, String> {
    let mut set: BTreeSet<String> = literal_figis(q).iter().map(|f| strip_figi(f)).collect();
    set.extend(req.listings.iter().map(|l| l.figi.clone()));
    if DYNAMIC_UNIVERSES.iter().any(|u| req.text.contains(u)) {
        let all = reader
            .linked_figis()
            .await
            .map_err(|_| "stored issuer links could not be read".to_owned())?;
        set.extend(all);
    }
    Ok(set.into_iter().take(MAX_FUNDAMENTAL_FIGIS).collect())
}

/// Triggers the refresh jobs the query needs and waits (bounded) for them to finish.
async fn refresh(
    host: &HostInner,
    reader: &SqqReader,
    req: &SqqQueryReq,
    q: &CompiledQuery,
) -> Vec<SqqIngestNoteDto> {
    let mut notes = Vec::new();
    let mut events = host.events.subscribe();
    let mut pending: BTreeMap<String, usize> = BTreeMap::new();
    let mut note = |key: String, dataset: &str, state: String| {
        notes.push(SqqIngestNoteDto {
            key,
            dataset: dataset.to_owned(),
            state,
        });
        notes.len() - 1
    };

    let mut want: Vec<&str> = Vec::new();
    if q.datasets.contains(&DatasetId::RawOhlcv) {
        want.push(DATASET_OHLCV_DAILY);
    }
    if q.datasets.contains(&DatasetId::FundamentalsPit) {
        want.push(DATASET_FUNDAMENTALS);
    }
    let mut figis: BTreeSet<String> = literal_figis(q).iter().map(|f| strip_figi(f)).collect();
    figis.extend(req.listings.iter().map(|l| l.figi.clone()));
    let mut jobs = 0usize;
    if !want.is_empty() {
        for figi in &figis {
            let listing = match req.listings.iter().find(|l| &l.figi == figi) {
                Some(l) => Some((l.ticker.clone(), l.exchange.clone())),
                None => match Figi::parse(figi) {
                    Ok(f) => reader
                        .issuer_links(&f)
                        .await
                        .ok()
                        .and_then(|v| v.last().map(|l| (l.ticker.clone(), l.exchange_token.clone()))),
                    Err(_) => None,
                },
            };
            for dataset in &want {
                let Some((ticker, exchange)) = listing.clone() else {
                    note(figi.clone(), dataset, "no_listing".to_owned());
                    continue;
                };
                if jobs >= MAX_INGEST_JOBS {
                    note(figi.clone(), dataset, "skipped_limit".to_owned());
                    continue;
                }
                jobs += 1;
                let r = host
                    .ingest
                    .trigger_sync(TriggerSyncReq {
                        dataset: (*dataset).to_owned(),
                        figi: figi.clone(),
                        ticker,
                        exchange,
                        start: None,
                        end: None,
                        force: false,
                    })
                    .await;
                match r {
                    Ok(resp) if resp.state == SyncState::Fresh => {
                        note(figi.clone(), dataset, "fresh".to_owned());
                    }
                    Ok(resp) => {
                        let i = note(figi.clone(), dataset, "running".to_owned());
                        pending.insert(resp.job_id, i);
                    }
                    Err((code, _)) => {
                        note(figi.clone(), dataset, format!("refused:{code}"));
                    }
                }
            }
        }
    }
    if q.datasets.contains(&DatasetId::MacroPitVintages) {
        let regions: BTreeSet<&str> = macro_series(q)
            .iter()
            .filter_map(|s| catalog_entry(s).map(|e| e.region.as_str()))
            .collect();
        for region in regions {
            let r = host
                .ingest
                .trigger_macro_sync(MacroSyncReq {
                    dataset: DATASET_MACRO_SERIES.to_owned(),
                    region: region.to_owned(),
                    force: false,
                })
                .await;
            let key = format!("macro:{region}");
            match r {
                Ok(resp) if resp.state == SyncState::Fresh => {
                    note(key, DATASET_MACRO_SERIES, "fresh".to_owned());
                }
                Ok(resp) => {
                    let i = note(key, DATASET_MACRO_SERIES, "running".to_owned());
                    pending.insert(resp.job_id, i);
                }
                Err((code, _)) => {
                    note(key, DATASET_MACRO_SERIES, format!("refused:{code}"));
                }
            }
        }
    }
    let deadline = tokio::time::Instant::now() + INGEST_WAIT;
    while !pending.is_empty() {
        let ev = match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Ok(ev)) => ev,
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
            Ok(Err(_)) | Err(_) => break,
        };
        let (job_id, state) = match ev {
            HostEvent::DataReady { job_id, .. } => (job_id, "ready".to_owned()),
            HostEvent::JobFailed { job_id, code, .. } => (job_id, format!("failed:{code}")),
            _ => continue,
        };
        if let Some(i) = pending.remove(&job_id) {
            notes[i].state = state;
        }
    }
    for (_, i) in pending {
        notes[i].state = "timeout".to_owned();
    }
    notes
}
