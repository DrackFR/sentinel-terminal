//! Segment rows, Parquet writing with inline SHA-256 and the read helpers
//! (SPEC-0007 §4.6.2, §4.6.5, §4.6.9).

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, BooleanArray, Float64Array, Int64Array, RecordBatch, StringArray, UInt16Array,
    UInt32Array, UInt64Array, UInt8Array,
};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::metadata::KeyValue;
use parquet::file::properties::WriterProperties;
use parquet::schema::types::ColumnPath;
use sentinel_core::{
    BookLevel, InstrumentKey, OrderBookSnapshot, StreamDataset, TradeSide, TradeTick,
};
use sha2::{Digest, Sha256};

use super::ledger::{file_sha256, from_bytes, hex, OpenLedger, PartitionManifest, SegmentEntry};
use super::rollup::{bars_from_trades, TradeBar};
use crate::stream::error::StreamError;

/// `level` of the empty-book marker row (A7.3): an empty snapshot is one
/// `stream_book_snapshots` row with `side = 0`, this level, `price = 0.0` and
/// `size = 0.0`.
pub const EMPTY_BOOK_LEVEL: u16 = u16::MAX;

/// Whether a `stream_book_snapshots` row is the empty-book marker (A7.3). Core
/// validation rejects a level with `size <= 0.0`, so no real level matches.
#[must_use]
pub fn is_empty_book_marker(level: u16, size: f64) -> bool {
    level == EMPTY_BOOK_LEVEL && size == 0.0
}

/// One buffered row (instrument keys are shared per instrument).
#[derive(Debug, Clone)]
pub enum Row {
    /// `stream_book_snapshots`.
    Snap {
        /// Instrument.
        key: Arc<str>,
        /// Venue event time.
        ts: i64,
        /// Capture time.
        recv: i64,
        /// Snapshot id (= its `received_at_ns`).
        snapshot_id: u64,
        /// Venue sequence.
        seq: u64,
        /// 0 bid, 1 ask.
        side: u8,
        /// 0 = best; [`EMPTY_BOOK_LEVEL`] on the empty-book marker.
        level: u16,
        /// Price.
        price: f64,
        /// Size.
        size: f64,
    },
    /// `stream_book_deltas`.
    Delta {
        /// Instrument.
        key: Arc<str>,
        /// Venue event time.
        ts: i64,
        /// Capture time.
        recv: i64,
        /// Base snapshot id.
        snapshot_id: u64,
        /// Venue sequence.
        seq: u64,
        /// 0 bid, 1 ask.
        side: u8,
        /// Price.
        price: f64,
        /// Size (0 removes).
        size: f64,
    },
    /// `stream_trades`.
    Trade {
        /// Instrument.
        key: Arc<str>,
        /// Venue event time.
        ts: i64,
        /// Capture time.
        recv: i64,
        /// Price.
        price: f64,
        /// Size.
        size: f64,
        /// 0 buy, 1 sell, 2 unknown.
        aggressor: u8,
        /// Liquidation print.
        liq: bool,
        /// Venue trade id.
        trade_id: Option<String>,
    },
    /// `stream_perp_stats`.
    Stats {
        /// Instrument.
        key: Arc<str>,
        /// Venue event time.
        ts: i64,
        /// Capture time.
        recv: i64,
        /// Mark price.
        mark: Option<f64>,
        /// Index price.
        index: Option<f64>,
        /// Open interest (base units).
        oi: Option<f64>,
        /// Raw funding rate.
        f_raw: Option<f64>,
        /// Funding interval.
        f_int: Option<u32>,
        /// Funding per 8 h.
        f_8h: Option<f64>,
        /// Funding APR.
        f_apr: Option<f64>,
        /// Next funding.
        next: Option<i64>,
    },
}

impl Row {
    /// Capture time.
    #[must_use]
    pub fn recv(&self) -> i64 {
        match self {
            Self::Snap { recv, .. }
            | Self::Delta { recv, .. }
            | Self::Trade { recv, .. }
            | Self::Stats { recv, .. } => *recv,
        }
    }

    /// Instrument key.
    #[must_use]
    pub fn key(&self) -> &str {
        match self {
            Self::Snap { key, .. }
            | Self::Delta { key, .. }
            | Self::Trade { key, .. }
            | Self::Stats { key, .. } => key,
        }
    }

    /// RAM accounted for this row.
    #[must_use]
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + match self {
                Self::Trade { trade_id, .. } => trade_id.as_ref().map_or(0, String::capacity),
                _ => 0,
            }
    }
}

/// Row buffer of one partition.
#[derive(Debug, Default)]
pub struct SegBuffer {
    /// Rows in received order.
    pub rows: Vec<Row>,
    /// Accounted bytes.
    pub bytes: usize,
}

impl SegBuffer {
    /// Appends a row.
    pub fn push(&mut self, row: Row) -> usize {
        let b = row.bytes();
        self.bytes += b;
        self.rows.push(row);
        b
    }
}

/// `TradeSide` column code.
#[must_use]
pub fn aggressor_code(side: TradeSide) -> u8 {
    match side {
        TradeSide::Buy => 0,
        TradeSide::Sell => 1,
        TradeSide::Unknown => 2,
    }
}

fn batch(dataset: StreamDataset, rows: &[Row]) -> Result<RecordBatch, StreamError> {
    let schema = Arc::new(dataset.arrow_schema());
    let mut keys: Vec<&str> = Vec::with_capacity(rows.len());
    let mut ts = Vec::with_capacity(rows.len());
    let mut recv = Vec::with_capacity(rows.len());
    let cols: Vec<ArrayRef> = match dataset {
        StreamDataset::BookSnapshots => {
            let (mut sid, mut seq, mut side, mut level, mut price, mut size) =
                (vec![], vec![], vec![], vec![], vec![], vec![]);
            for r in rows {
                if let Row::Snap {
                    key,
                    ts: t,
                    recv: rc,
                    snapshot_id,
                    seq: s,
                    side: sd,
                    level: l,
                    price: p,
                    size: z,
                } = r
                {
                    keys.push(key);
                    ts.push(*t);
                    recv.push(*rc);
                    sid.push(*snapshot_id);
                    seq.push(*s);
                    side.push(*sd);
                    level.push(*l);
                    price.push(*p);
                    size.push(*z);
                }
            }
            vec![
                Arc::new(StringArray::from(keys)),
                Arc::new(Int64Array::from(ts)),
                Arc::new(Int64Array::from(recv)),
                Arc::new(UInt64Array::from(sid)),
                Arc::new(UInt64Array::from(seq)),
                Arc::new(UInt8Array::from(side)),
                Arc::new(UInt16Array::from(level)),
                Arc::new(Float64Array::from(price)),
                Arc::new(Float64Array::from(size)),
            ]
        }
        StreamDataset::BookDeltas => {
            let (mut sid, mut seq, mut side, mut price, mut size) =
                (vec![], vec![], vec![], vec![], vec![]);
            for r in rows {
                if let Row::Delta {
                    key,
                    ts: t,
                    recv: rc,
                    snapshot_id,
                    seq: s,
                    side: sd,
                    price: p,
                    size: z,
                } = r
                {
                    keys.push(key);
                    ts.push(*t);
                    recv.push(*rc);
                    sid.push(*snapshot_id);
                    seq.push(*s);
                    side.push(*sd);
                    price.push(*p);
                    size.push(*z);
                }
            }
            vec![
                Arc::new(StringArray::from(keys)),
                Arc::new(Int64Array::from(ts)),
                Arc::new(Int64Array::from(recv)),
                Arc::new(UInt64Array::from(sid)),
                Arc::new(UInt64Array::from(seq)),
                Arc::new(UInt8Array::from(side)),
                Arc::new(Float64Array::from(price)),
                Arc::new(Float64Array::from(size)),
            ]
        }
        StreamDataset::Trades => {
            let (mut price, mut size, mut agg, mut liq, mut tid) =
                (vec![], vec![], vec![], vec![], vec![]);
            for r in rows {
                if let Row::Trade {
                    key,
                    ts: t,
                    recv: rc,
                    price: p,
                    size: z,
                    aggressor,
                    liq: l,
                    trade_id,
                } = r
                {
                    keys.push(key);
                    ts.push(*t);
                    recv.push(*rc);
                    price.push(*p);
                    size.push(*z);
                    agg.push(*aggressor);
                    liq.push(*l);
                    tid.push(trade_id.as_deref());
                }
            }
            vec![
                Arc::new(StringArray::from(keys)),
                Arc::new(Int64Array::from(ts)),
                Arc::new(Int64Array::from(recv)),
                Arc::new(Float64Array::from(price)),
                Arc::new(Float64Array::from(size)),
                Arc::new(UInt8Array::from(agg)),
                Arc::new(BooleanArray::from(liq)),
                Arc::new(StringArray::from(tid)),
            ]
        }
        StreamDataset::PerpStats => {
            let (mut mark, mut index, mut oi, mut raw, mut int, mut r8, mut apr, mut next) = (
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
            );
            for r in rows {
                if let Row::Stats {
                    key,
                    ts: t,
                    recv: rc,
                    mark: m,
                    index: i,
                    oi: o,
                    f_raw,
                    f_int,
                    f_8h,
                    f_apr,
                    next: n,
                } = r
                {
                    keys.push(key);
                    ts.push(*t);
                    recv.push(*rc);
                    mark.push(*m);
                    index.push(*i);
                    oi.push(*o);
                    raw.push(*f_raw);
                    int.push(*f_int);
                    r8.push(*f_8h);
                    apr.push(*f_apr);
                    next.push(*n);
                }
            }
            vec![
                Arc::new(StringArray::from(keys)),
                Arc::new(Int64Array::from(ts)),
                Arc::new(Int64Array::from(recv)),
                Arc::new(Float64Array::from(mark)),
                Arc::new(Float64Array::from(index)),
                Arc::new(Float64Array::from(oi)),
                Arc::new(Float64Array::from(raw)),
                Arc::new(UInt32Array::from(int)),
                Arc::new(Float64Array::from(r8)),
                Arc::new(Float64Array::from(apr)),
                Arc::new(Int64Array::from(next)),
            ]
        }
    };
    RecordBatch::try_new(schema, cols)
        .map_err(|_| StreamError::recorder("cannot build a segment batch"))
}

/// `Write` wrapper that hashes and counts every byte.
struct HashingWriter {
    file: fs::File,
    hasher: Sha256,
    bytes: u64,
}

impl Write for HashingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Writer properties: zstd plus the `sentinel.*` key-value metadata.
pub fn writer_properties(
    zstd_level: i32,
    metadata: Vec<(String, String)>,
) -> Result<WriterProperties, StreamError> {
    let level =
        ZstdLevel::try_new(zstd_level).map_err(|_| StreamError::recorder("invalid zstd level"))?;
    Ok(WriterProperties::builder()
        .set_compression(Compression::ZSTD(level))
        .set_dictionary_enabled(false)
        .set_column_dictionary_enabled(ColumnPath::from("instrument_key"), true)
        .set_key_value_metadata(Some(
            metadata
                .into_iter()
                .map(|(k, v)| KeyValue::new(k, v))
                .collect(),
        ))
        .build())
}

/// Writes rows to `tmp` (hashing inline), `sync_all`s it and describes the segment.
pub fn write_segment(
    tmp: &Path,
    name: &str,
    dataset: StreamDataset,
    rows: &[Row],
    props: WriterProperties,
) -> Result<SegmentEntry, StreamError> {
    let batch = batch(dataset, rows)?;
    let file = fs::File::create(tmp)?;
    let sink = HashingWriter {
        file,
        hasher: Sha256::new(),
        bytes: 0,
    };
    let parquet_err = |_| StreamError::recorder("parquet write failed");
    let mut writer =
        ArrowWriter::try_new(sink, batch.schema(), Some(props)).map_err(parquet_err)?;
    writer.write(&batch).map_err(parquet_err)?;
    let mut sink = writer.into_inner().map_err(parquet_err)?;
    sink.file.flush()?;
    sink.file.sync_all()?;
    let (min, max) = rows.iter().fold((i64::MAX, i64::MIN), |(lo, hi), r| {
        (lo.min(r.recv()), hi.max(r.recv()))
    });
    Ok(SegmentEntry {
        name: name.to_owned(),
        sha256: hex(&sink.hasher.finalize()),
        bytes: sink.bytes,
        rows: rows.len() as u64,
        min_received_ns: min,
        max_received_ns: max,
    })
}

// ---------------------------------------------------------------------------------
// Read rule (§4.6.3) and helpers (§4.6.9).

/// `(version, path)` of every `_v{n}.manifest.json`, ascending.
pub fn manifest_versions(dir: &Path) -> Result<Vec<(u32, PathBuf)>, StreamError> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if let Some(v) = name
            .strip_prefix("_v")
            .and_then(|r| r.strip_suffix(".manifest.json"))
            .and_then(|n| n.parse::<u32>().ok())
        {
            out.push((v, entry.path()));
        }
    }
    out.sort();
    Ok(out)
}

/// `stream_x/asset_class=/venue=/date=/<file>` of a file in a partition directory.
fn partition_rel(dir: &Path, file: &str) -> String {
    let comps: Vec<String> = dir
        .components()
        .rev()
        .take(4)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let mut parts: Vec<String> = comps.into_iter().rev().collect();
    parts.push(file.to_owned());
    parts.join("/")
}

/// Highest manifest of a partition, with its file bytes.
pub fn read_highest_manifest(
    dir: &Path,
) -> Result<Option<(PartitionManifest, Vec<u8>)>, StreamError> {
    let Some((_, path)) = manifest_versions(dir)?.pop() else {
        return Ok(None);
    };
    let bytes = fs::read(&path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let m: PartitionManifest = from_bytes(&bytes, &partition_rel(dir, &name))?;
    Ok(Some((m, bytes)))
}

/// Segment names a partition's ledger lists under the read rule.
pub fn listed_segments(dir: &Path) -> Result<Vec<String>, StreamError> {
    if dir.join("_dropped.json").exists() {
        return Ok(Vec::new());
    }
    if let Some((m, _)) = read_highest_manifest(dir)? {
        return Ok(m.segments.into_iter().map(|s| s.name).collect());
    }
    let open = dir.join("_open.json");
    match fs::read(&open) {
        Ok(bytes) => {
            let l: OpenLedger = from_bytes(&bytes, &partition_rel(dir, "_open.json"))?;
            Ok(l.segments.into_iter().map(|s| s.name).collect())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

/// Segment paths of a partition in name order (§4.6.3 read rule; empty when dropped).
pub fn partition_segments(partition_dir: &Path) -> Result<Vec<PathBuf>, StreamError> {
    let mut names = listed_segments(partition_dir)?;
    names.sort();
    Ok(names.into_iter().map(|n| partition_dir.join(n)).collect())
}

/// Verifies the highest manifest: segment sizes and SHA-256, sums and `supersedes`.
pub fn verify_partition(partition_dir: &Path) -> Result<PartitionManifest, StreamError> {
    let versions = manifest_versions(partition_dir)?;
    let integrity = |file: &str, reason: &'static str| StreamError::Integrity {
        path: partition_rel(partition_dir, file),
        reason,
    };
    let Some((version, path)) = versions.last().cloned() else {
        return Err(integrity("_v0001.manifest.json", "no manifest"));
    };
    let name = format!("_v{version:04}.manifest.json");
    let bytes = fs::read(&path)?;
    let m: PartitionManifest = from_bytes(&bytes, &partition_rel(partition_dir, &name))?;
    let mut rows = 0_u64;
    let mut total = 0_u64;
    for s in &m.segments {
        let p = partition_dir.join(&s.name);
        if !p.is_file() {
            return Err(integrity(&s.name, "listed segment is missing"));
        }
        let (sha, len) = file_sha256(&p)?;
        if len != s.bytes {
            return Err(integrity(&s.name, "segment size mismatch"));
        }
        if sha != s.sha256 {
            return Err(integrity(&s.name, "segment sha256 mismatch"));
        }
        rows += s.rows;
        total += s.bytes;
    }
    if rows != m.rows || total != m.bytes {
        return Err(integrity(
            &name,
            "rows or bytes differ from the segment sums",
        ));
    }
    if let Some(sup) = &m.supersedes {
        let prev = versions
            .iter()
            .find(|(v, _)| *v == sup.version)
            .ok_or_else(|| integrity(&name, "superseded manifest is missing"))?;
        let (sha, _) = file_sha256(&prev.1)?;
        if sha != sup.sha256 {
            return Err(integrity(&name, "supersedes sha256 mismatch"));
        }
    }
    Ok(m)
}

fn read_batches(path: &Path) -> Result<Vec<RecordBatch>, StreamError> {
    let read_err = |_| StreamError::recorder("cannot read segment");
    let reader = ParquetRecordBatchReaderBuilder::try_new(fs::File::open(path)?)
        .map_err(read_err)?
        .build()
        .map_err(read_err)?;
    reader
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| StreamError::recorder("cannot decode segment"))
}

fn col<'a, T: 'static>(b: &'a RecordBatch, name: &str) -> Result<&'a T, StreamError> {
    b.column_by_name(name)
        .and_then(|c| c.as_any().downcast_ref::<T>())
        .ok_or_else(|| StreamError::recorder("segment column missing or mistyped"))
}

fn sorted_by_name(segments: &[PathBuf]) -> Vec<&PathBuf> {
    let mut v: Vec<&PathBuf> = segments.iter().collect();
    v.sort_by_key(|p| p.file_name().map(std::ffi::OsStr::to_os_string));
    v
}

/// Rebuilds the L2 book of `instrument` at `at_ns` from snapshot and delta segments:
/// the latest snapshot with `received_at_ns <= at_ns`, plus its deltas up to `at_ns`.
///
/// An empty snapshot (no bids and no asks, e.g. a resync to an empty book or a
/// Polymarket book near resolution) is one empty-book marker row (A7.3: `level ==
/// u16::MAX && size == 0.0`). The marker makes its `snapshot_id` a snapshot with zero
/// levels: a replay base like any other, even when no later delta references it, and
/// never a level itself. This rule binds SA-5 readers too. The base is the newest
/// `snapshot_id` seen in either the snapshot rows or the delta rows at or before
/// `at_ns`; when that id has no snapshot rows (segments written before A7) the replay
/// starts from an empty book. Callers must pass every snapshot and delta segment of the
/// window.
///
/// A recorder loss breaks the book chain (A7.1): the writer skips the instrument's
/// later deltas until its next recorded snapshot, so post-loss deltas never chain to
/// the pre-loss `snapshot_id`. Inside a `recorder_dropped`, `over_budget` or
/// `no_base_snapshot` gap of `stream_book_deltas` this therefore returns the last book
/// recorded before the gap: stale, never mis-chained. Readers decide from the ledger
/// whether to trust it (A7.2).
pub fn reconstruct_book_from_segments(
    segments: &[PathBuf],
    instrument: &InstrumentKey,
    at_ns: i64,
) -> Result<OrderBookSnapshot, StreamError> {
    let key = instrument.to_string();
    // snapshot_id → (ts, seq, [(side, level, price, size)])
    type Snap = (i64, u64, Vec<(u8, u16, f64, f64)>);
    let mut snaps: BTreeMap<u64, Snap> = BTreeMap::new();
    // (snapshot_id, ts, seq, side, price, size) in name/row order
    let mut deltas: Vec<(u64, i64, u64, u8, f64, f64)> = Vec::new();
    for path in sorted_by_name(segments) {
        for b in read_batches(path)? {
            let keys: &StringArray = col(&b, "instrument_key")?;
            let ts: &Int64Array = col(&b, "timestamp_ns")?;
            let recv: &Int64Array = col(&b, "received_at_ns")?;
            let sid: &UInt64Array = col(&b, "snapshot_id")?;
            let seq: &UInt64Array = col(&b, "sequence")?;
            let side: &UInt8Array = col(&b, "side")?;
            let price: &Float64Array = col(&b, "price")?;
            let size: &Float64Array = col(&b, "size")?;
            let level = b
                .column_by_name("level")
                .and_then(|c| c.as_any().downcast_ref::<UInt16Array>());
            for i in 0..b.num_rows() {
                if keys.value(i) != key || recv.value(i) > at_ns {
                    continue;
                }
                match level {
                    Some(level) => {
                        let snap = snaps
                            .entry(sid.value(i))
                            .or_insert_with(|| (ts.value(i), seq.value(i), Vec::new()));
                        // A7.3: the marker registers the snapshot, never a level.
                        if !is_empty_book_marker(level.value(i), size.value(i)) {
                            snap.2.push((
                                side.value(i),
                                level.value(i),
                                price.value(i),
                                size.value(i),
                            ));
                        }
                    }
                    None => deltas.push((
                        sid.value(i),
                        ts.value(i),
                        seq.value(i),
                        side.value(i),
                        price.value(i),
                        size.value(i),
                    )),
                }
            }
        }
    }
    // A delta's `snapshot_id` newer than every snapshot row names an empty snapshot.
    let newest_rows = snaps.keys().next_back().copied();
    let newest_delta_base = deltas.iter().map(|d| d.0).max();
    let Some(base) = newest_rows.max(newest_delta_base) else {
        return Err(StreamError::recorder(
            "no snapshot at or before the instant",
        ));
    };
    // price bits → size (prices are positive, so bit order is numeric order).
    let mut bids: BTreeMap<u64, f64> = BTreeMap::new();
    let mut asks: BTreeMap<u64, f64> = BTreeMap::new();
    let (mut ts, mut seq) = (0, 0);
    if let Some((snap_ts, snap_seq, levels)) = snaps.get(&base) {
        let mut ordered = levels.clone();
        ordered.sort_by_key(|l| (l.0, l.1));
        for (side, _, price, size) in ordered {
            let book = if side == 0 { &mut bids } else { &mut asks };
            book.insert(price.to_bits(), size);
        }
        (ts, seq) = (*snap_ts, *snap_seq);
    }
    for (sid, dts, dseq, side, price, size) in deltas {
        if sid != base {
            continue;
        }
        let book = if side == 0 { &mut bids } else { &mut asks };
        if size == 0.0 {
            book.remove(&price.to_bits());
        } else {
            book.insert(price.to_bits(), size);
        }
        ts = dts;
        seq = dseq;
    }
    let level = |(bits, size): (&u64, &f64)| BookLevel {
        price: f64::from_bits(*bits),
        size: *size,
    };
    Ok(OrderBookSnapshot {
        instrument: instrument.clone(),
        timestamp_ns: ts,
        sequence: seq,
        bids: bids.iter().rev().map(level).collect(),
        asks: asks.iter().map(level).collect(),
    })
}

/// Bars of `instrument` from `stream_trades` segments: rows with
/// `received_at_ns <= as_of_received_ns` (Rule D3) and `from_ns <= timestamp_ns < to_ns`,
/// in segment then row order.
pub fn trade_bars_from_segments(
    segments: &[PathBuf],
    instrument: &InstrumentKey,
    from_ns: i64,
    to_ns: i64,
    as_of_received_ns: i64,
    interval_secs: u32,
) -> Result<Vec<TradeBar>, StreamError> {
    let key = instrument.to_string();
    let mut trades = Vec::new();
    for path in segments {
        for b in read_batches(path)? {
            let keys: &StringArray = col(&b, "instrument_key")?;
            let ts: &Int64Array = col(&b, "timestamp_ns")?;
            let recv: &Int64Array = col(&b, "received_at_ns")?;
            let price: &Float64Array = col(&b, "price")?;
            let size: &Float64Array = col(&b, "size")?;
            let agg: &UInt8Array = col(&b, "aggressor")?;
            let liq: &BooleanArray = col(&b, "is_liquidation")?;
            let tid: &StringArray = col(&b, "trade_id")?;
            for i in 0..b.num_rows() {
                let t = ts.value(i);
                if keys.value(i) != key
                    || recv.value(i) > as_of_received_ns
                    || t < from_ns
                    || t >= to_ns
                {
                    continue;
                }
                trades.push(TradeTick {
                    instrument: instrument.clone(),
                    timestamp_ns: t,
                    price: price.value(i),
                    size: size.value(i),
                    aggressor: match agg.value(i) {
                        0 => TradeSide::Buy,
                        1 => TradeSide::Sell,
                        _ => TradeSide::Unknown,
                    },
                    is_liquidation: liq.value(i),
                    trade_id: (!tid.is_null(i)).then(|| tid.value(i).to_owned()),
                });
            }
        }
    }
    bars_from_trades(&trades, interval_secs)
}
