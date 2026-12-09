//! Zero-copy shared-memory Apache Arrow IPC bridge (Rules S3, D4).
//!
//! A region is one Arrow IPC *stream* written into a memory-mapped file inside the host's
//! private shared-memory directory ([`shm_dir`]: `/dev/shm/sentinel-squant-<pid>` on Linux when
//! available, otherwise `<temp>/sentinel-squant/shm-<pid>`). Only the compact
//! [`ShmBatchDescriptor`] travels over the control channel; the Python worker maps the same
//! file with `pyarrow.memory_map` and Rust decodes it in place with [`read_batch`].
//!
//! Ownership: Rust-created regions ([`write_batch`]) are deleted when their [`ShmBatch`] guard
//! drops; worker-created regions (job outputs, host-call inputs) are owned by Rust once their
//! descriptor arrives and are deleted when the buffers returned by [`read_batch`] drop.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use arrow_array::RecordBatch;
use arrow_buffer::Buffer;
use arrow_ipc::reader::StreamDecoder;
use arrow_ipc::writer::StreamEncoder;
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::shm::{MappedRegion, WritableRegion};
use crate::SQuantError;

/// File extension of region files.
const REGION_EXT: &str = "arrow";

/// Compact descriptor of one Arrow IPC stream region (control-plane only, never rows).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ShmBatchDescriptor {
    /// 32 lowercase hex characters naming the region inside [`shm_dir`].
    pub region_id: String,
    /// Exact length of the region in bytes.
    pub byte_len: u64,
    /// [`schema_fingerprint`] of the stream's schema (64 lowercase hex characters).
    pub schema_fingerprint: String,
}

/// Rust-owned region holding one batch; the file is deleted when the guard drops.
///
/// Keep the guard alive until every job or host-call reply that names its descriptor has
/// finished.
#[derive(Debug)]
pub struct ShmBatch {
    descriptor: ShmBatchDescriptor,
    path: PathBuf,
    rows: usize,
}

impl ShmBatch {
    /// The descriptor to put in `JobSpec::inputs` or a host-call reply.
    #[must_use]
    pub fn descriptor(&self) -> &ShmBatchDescriptor {
        &self.descriptor
    }

    /// Number of rows written.
    #[must_use]
    pub const fn num_rows(&self) -> usize {
        self.rows
    }
}

impl Drop for ShmBatch {
    fn drop(&mut self) {
        delete_or_defer(&self.path);
    }
}

fn pending_deletes() -> &'static Mutex<HashSet<PathBuf>> {
    static PENDING: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Queues a region file for deletion on the background deleter thread (file I/O never runs
/// on the caller, which may be an async task dropping a batch). Files that cannot be deleted
/// yet (e.g. still mapped by a worker on Windows) are retried by [`sweep`].
pub(crate) fn delete_or_defer(path: &Path) {
    static DELETER: OnceLock<Option<Mutex<std::sync::mpsc::Sender<PathBuf>>>> = OnceLock::new();
    let sender = DELETER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<PathBuf>();
        std::thread::Builder::new()
            .name("squant-shm-deleter".into())
            .spawn(move || {
                while let Ok(path) = rx.recv() {
                    delete_now(&path);
                }
            })
            .ok()
            .map(|_| Mutex::new(tx))
    });
    let queued = sender
        .as_ref()
        .and_then(|tx| tx.lock().ok())
        .is_some_and(|tx| tx.send(path.to_path_buf()).is_ok());
    if !queued {
        delete_now(path);
    }
}

fn delete_now(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            if let Ok(mut pending) = pending_deletes().lock() {
                pending.insert(path.to_path_buf());
            }
        }
    }
}

/// Retries deferred deletions and removes region files older than `max_age`.
///
/// Returns the number of files removed.
pub fn sweep(max_age: Duration) -> usize {
    let mut removed = 0;
    let retry: Vec<PathBuf> = match pending_deletes().lock() {
        Ok(mut pending) => pending.drain().collect(),
        Err(_) => Vec::new(),
    };
    for path in retry {
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
        } else if path.exists() {
            if let Ok(mut pending) = pending_deletes().lock() {
                pending.insert(path);
            }
        }
    }
    let Ok(dir) = shm_dir() else {
        return removed;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return removed;
    };
    let now = SystemTime::now();
    let own_spare = spare_pool()
        .and_then(|pool| pool.slot.lock().ok())
        .and_then(|slot| slot.as_ref().map(|s| s.path.clone()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some(REGION_EXT)
            || own_spare.as_ref() == Some(&path)
        {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age >= max_age);
        if old && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// The host's private shared-memory directory (created on first use).
pub fn shm_dir() -> Result<&'static Path, SQuantError> {
    static DIR: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let pid = std::process::id();
        let dev_shm = Path::new("/dev/shm");
        let dir = if cfg!(target_os = "linux") && dev_shm.is_dir() {
            dev_shm.join(format!("sentinel-squant-{pid}"))
        } else {
            std::env::temp_dir()
                .join("sentinel-squant")
                .join(format!("shm-{pid}"))
        };
        std::fs::create_dir_all(&dir)
            .map(|()| dir)
            .map_err(|e| e.to_string())
    });
    match dir {
        Ok(path) => Ok(path.as_path()),
        Err(e) => Err(SQuantError::Shm(format!(
            "cannot create shm directory: {e}"
        ))),
    }
}

/// Validates a region id and returns its file path.
pub(crate) fn region_path(region_id: &str) -> Result<PathBuf, SQuantError> {
    let valid = region_id.len() == 32
        && region_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !valid {
        return Err(SQuantError::Shm("malformed region id".into()));
    }
    Ok(shm_dir()?.join(format!("{region_id}.{REGION_EXT}")))
}

pub(crate) fn random_hex<const N: usize>() -> Result<String, SQuantError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|e| SQuantError::Shm(format!("OS random source failed: {e}")))?;
    Ok(hex(&bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// A pre-faulted, never-published region ready for the next [`write_batch`].
struct Spare {
    region_id: String,
    path: PathBuf,
    region: WritableRegion,
}

/// Single spare slot plus the background thread that refills it.
struct SparePool {
    slot: Mutex<Option<Spare>>,
    refill: Mutex<std::sync::mpsc::Sender<usize>>,
}

/// Spare regions are rounded up to this granularity (and sized 25% above the last write).
const SPARE_GRANULE: usize = 1 << 20;
/// Writes larger than this never get a spare (avoid pinning large page-cache regions).
const SPARE_MAX: usize = 256 << 20;

fn spare_pool() -> Option<&'static SparePool> {
    static POOL: OnceLock<Option<SparePool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<usize>();
        std::thread::Builder::new()
            .name("squant-shm-prefault".into())
            .spawn(move || {
                while let Ok(mut wanted) = rx.recv() {
                    // Coalesce bursts: build one spare for the largest pending request.
                    while let Ok(more) = rx.try_recv() {
                        wanted = wanted.max(more);
                    }
                    let Some(pool) = spare_pool() else { break };
                    let have = pool
                        .slot
                        .lock()
                        .ok()
                        .and_then(|slot| slot.as_ref().map(|s| s.region.len()));
                    if have.is_some_and(|cap| cap >= wanted) {
                        continue;
                    }
                    if let Ok(spare) = make_spare(wanted) {
                        let old = pool
                            .slot
                            .lock()
                            .ok()
                            .and_then(|mut slot| slot.replace(spare));
                        if let Some(old) = old {
                            drop(old.region);
                            delete_or_defer(&old.path);
                        }
                    }
                }
            })
            .ok()
            .map(|_| SparePool {
                slot: Mutex::new(None),
                refill: Mutex::new(tx),
            })
    })
    .as_ref()
}

fn make_spare(wanted: usize) -> Result<Spare, SQuantError> {
    let capacity = wanted.div_ceil(SPARE_GRANULE).max(1) * SPARE_GRANULE;
    let region_id = random_hex::<16>()?;
    let path = region_path(&region_id)?;
    let mut region = WritableRegion::create(&path, capacity as u64)?;
    region.prefault();
    Ok(Spare {
        region_id,
        path,
        region,
    })
}

/// Takes the spare when it can hold `len` bytes, and asks for a replacement sized for `len`.
fn take_spare(len: usize) -> Option<Spare> {
    if len > SPARE_MAX {
        return None;
    }
    let pool = spare_pool()?;
    let spare = pool.slot.lock().ok().and_then(|mut slot| {
        if slot.as_ref().is_some_and(|s| s.region.len() >= len) {
            slot.take()
        } else {
            None
        }
    });
    let wanted = len + len / 4;
    if let Ok(tx) = pool.refill.lock() {
        let _ = tx.send(wanted);
    }
    spare
}

/// Writes `batch` as an Arrow IPC stream into a shared-memory region (one copy).
///
/// The hot path writes into a pre-faulted spare region prepared off-thread (single use: a
/// published region is never rewritten); the region file may be longer than `byte_len`.
pub fn write_batch(batch: &RecordBatch) -> Result<ShmBatch, SQuantError> {
    let schema = batch.schema();
    let mut encoder = StreamEncoder::try_new(schema.as_ref())?;
    let mut buffers = encoder.encode(batch)?;
    buffers.extend(encoder.finish()?);
    let len: usize = buffers.iter().map(Buffer::len).sum();
    let (region_id, path, mut region) = match take_spare(len) {
        Some(spare) => (spare.region_id, spare.path, spare.region),
        None => {
            let region_id = random_hex::<16>()?;
            let path = region_path(&region_id)?;
            let region = WritableRegion::create(&path, len as u64)?;
            (region_id, path, region)
        }
    };
    {
        let dst = region.bytes_mut();
        let mut offset = 0;
        for buffer in &buffers {
            let end = offset + buffer.len();
            let Some(slot) = dst.get_mut(offset..end) else {
                return Err(SQuantError::Shm(
                    "encoded stream overflowed its region".into(),
                ));
            };
            slot.copy_from_slice(buffer.as_slice());
            offset = end;
        }
    }
    drop(region);
    Ok(ShmBatch {
        descriptor: ShmBatchDescriptor {
            region_id,
            byte_len: len as u64,
            schema_fingerprint: schema_fingerprint(schema.as_ref()),
        },
        path,
        rows: batch.num_rows(),
    })
}

/// Decodes a region zero-copy (SPEC-0013 R3).
///
/// The region file is owned by the returned batch: it is unmapped and deleted when the last
/// buffer of the batch drops. Multi-batch streams are concatenated (one copy).
pub fn read_batch(desc: &ShmBatchDescriptor) -> Result<RecordBatch, SQuantError> {
    let path = region_path(&desc.region_id)?;
    let region = MappedRegion::open(&path, desc.byte_len, true)?;
    let mut buffer = Buffer::from(bytes::Bytes::from_owner(region));
    let mut decoder = StreamDecoder::new();
    let mut batches = Vec::new();
    while !buffer.is_empty() {
        let before = buffer.len();
        match decoder.decode(&mut buffer)? {
            Some(batch) => batches.push(batch),
            None if buffer.len() == before => {
                return Err(SQuantError::Shm("trailing bytes after IPC stream".into()));
            }
            None => {}
        }
    }
    decoder.finish()?;
    let schema = decoder
        .schema()
        .ok_or_else(|| SQuantError::Shm("region holds no Arrow schema".into()))?;
    if schema_fingerprint(schema.as_ref()) != desc.schema_fingerprint {
        return Err(SQuantError::SchemaFingerprintMismatch);
    }
    match batches.len() {
        0 => Ok(RecordBatch::new_empty(schema)),
        1 => batches
            .pop()
            .ok_or_else(|| SQuantError::Shm("batch vanished".into())),
        _ => Ok(arrow_select::concat::concat_batches(&schema, &batches)?),
    }
}

/// Stable, implementation-independent SHA-256 fingerprint of an Arrow schema.
///
/// The canonical text is mirrored by `squant._runtime.ipc.schema_fingerprint`.
#[must_use]
pub fn schema_fingerprint(schema: &Schema) -> String {
    let mut text = String::from("squant-schema-v1\n");
    for field in schema.fields() {
        canonical_field(&mut text, field);
        text.push(';');
    }
    hex(&Sha256::digest(text.as_bytes()))
}

fn canonical_field(out: &mut String, field: &Field) {
    let name = field.name();
    let _ = write!(out, "{}:{}:", name.len(), name);
    canonical_type(out, field.data_type());
    out.push_str(if field.is_nullable() { ":n" } else { ":r" });
}

fn unit(u: TimeUnit) -> &'static str {
    match u {
        TimeUnit::Second => "s",
        TimeUnit::Millisecond => "ms",
        TimeUnit::Microsecond => "us",
        TimeUnit::Nanosecond => "ns",
    }
}

fn canonical_type(out: &mut String, dt: &DataType) {
    let simple = match dt {
        DataType::Null => "null",
        DataType::Boolean => "bool",
        DataType::Int8 => "i8",
        DataType::Int16 => "i16",
        DataType::Int32 => "i32",
        DataType::Int64 => "i64",
        DataType::UInt8 => "u8",
        DataType::UInt16 => "u16",
        DataType::UInt32 => "u32",
        DataType::UInt64 => "u64",
        DataType::Float16 => "f16",
        DataType::Float32 => "f32",
        DataType::Float64 => "f64",
        DataType::Utf8 => "utf8",
        DataType::LargeUtf8 => "large_utf8",
        DataType::Utf8View => "utf8_view",
        DataType::Binary => "binary",
        DataType::LargeBinary => "large_binary",
        DataType::BinaryView => "binary_view",
        DataType::Date32 => "date32",
        DataType::Date64 => "date64",
        _ => "",
    };
    if !simple.is_empty() {
        out.push_str(simple);
        return;
    }
    let _ = match dt {
        DataType::FixedSizeBinary(n) => write!(out, "fsb[{n}]"),
        DataType::Timestamp(u, tz) => {
            write!(out, "ts[{},{}]", unit(*u), tz.as_deref().unwrap_or(""))
        }
        DataType::Time32(u) => write!(out, "time32[{}]", unit(*u)),
        DataType::Time64(u) => write!(out, "time64[{}]", unit(*u)),
        DataType::Duration(u) => write!(out, "dur[{}]", unit(*u)),
        DataType::Decimal128(p, s) => write!(out, "dec128[{p},{s}]"),
        DataType::Decimal256(p, s) => write!(out, "dec256[{p},{s}]"),
        DataType::List(f) => nested(out, "list<", f),
        DataType::LargeList(f) => nested(out, "large_list<", f),
        DataType::FixedSizeList(f, n) => {
            let _ = write!(out, "fsl[{n}]");
            nested(out, "<", f)
        }
        DataType::Struct(fields) => {
            out.push_str("struct<");
            for f in fields {
                canonical_field(out, f);
                out.push(',');
            }
            out.push('>');
            Ok(())
        }
        DataType::Dictionary(k, v) => {
            out.push_str("dict<");
            canonical_type(out, k);
            out.push(',');
            canonical_type(out, v);
            out.push('>');
            Ok(())
        }
        DataType::Map(f, sorted) => {
            let _ = write!(out, "map[{}]", if *sorted { "s" } else { "u" });
            nested(out, "<", f)
        }
        other => write!(out, "other:{other}"),
    };
}

fn nested(out: &mut String, open: &str, field: &Field) -> std::fmt::Result {
    out.push_str(open);
    canonical_field(out, field);
    out.push('>');
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use arrow_array::{Float64Array, Int64Array};
    use sentinel_core::{AnalyticalBatch, RawOhlcvBar};
    use std::sync::Arc;

    fn bars(n: usize) -> Vec<RawOhlcvBar> {
        (0..n)
            .map(|i| {
                let x = i as f64;
                RawOhlcvBar {
                    timestamp_ns: i as i64 * 60_000_000_000,
                    open: x,
                    high: x + 1.5,
                    low: x - 0.25,
                    close: x + 0.5,
                    volume: x * 10.0,
                }
            })
            .collect()
    }

    fn eventually_gone(path: &Path) -> bool {
        for _ in 0..200 {
            if !path.exists() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn round_trip_is_bit_exact_and_deletes_region() {
        let batch = AnalyticalBatch::from_ohlcv(&bars(100_000))
            .unwrap()
            .into_record_batch();
        let guard = write_batch(&batch).unwrap();
        let desc = guard.descriptor().clone();
        // Hand the region over (as a worker-created region would be).
        std::mem::forget(guard);
        let back = read_batch(&desc).unwrap();
        assert_eq!(back, batch);
        let path = region_path(&desc.region_id).unwrap();
        assert!(path.exists());
        drop(back);
        assert!(
            eventually_gone(&path),
            "region must be deleted when buffers drop"
        );
    }

    #[test]
    fn guard_deletes_region() {
        let batch = AnalyticalBatch::from_ohlcv(&bars(10))
            .unwrap()
            .into_record_batch();
        let guard = write_batch(&batch).unwrap();
        let path = region_path(&guard.descriptor().region_id).unwrap();
        assert!(path.exists());
        drop(guard);
        assert!(eventually_gone(&path));
    }

    #[test]
    fn rejects_malformed_ids_and_fingerprints() {
        let desc = ShmBatchDescriptor {
            region_id: "../../etc/passwd".into(),
            byte_len: 10,
            schema_fingerprint: String::new(),
        };
        assert!(matches!(read_batch(&desc), Err(SQuantError::Shm(_))));
        let batch = AnalyticalBatch::from_ohlcv(&bars(3))
            .unwrap()
            .into_record_batch();
        let guard = write_batch(&batch).unwrap();
        let mut desc = guard.descriptor().clone();
        desc.byte_len = 1 << 40;
        assert!(matches!(read_batch(&desc), Err(SQuantError::Shm(_))));
        let mut desc = guard.descriptor().clone();
        desc.schema_fingerprint = "0".repeat(64);
        assert!(matches!(
            read_batch(&desc),
            Err(SQuantError::SchemaFingerprintMismatch)
        ));
    }

    #[test]
    fn empty_batch_round_trips() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("a", DataType::Int64, false),
            Field::new("b", DataType::Float64, true),
        ]));
        let batch = RecordBatch::try_new(
            schema,
            vec![
                Arc::new(Int64Array::from(Vec::<i64>::new())),
                Arc::new(Float64Array::from(Vec::<f64>::new())),
            ],
        )
        .unwrap();
        let guard = write_batch(&batch).unwrap();
        let desc = guard.descriptor().clone();
        std::mem::forget(guard);
        assert_eq!(read_batch(&desc).unwrap(), batch);
    }

    #[test]
    fn fingerprint_matches_python_pin() {
        // Same literals as python/squant/tests/test_ipc.py: both implementations of the
        // canonical schema text must agree byte for byte.
        assert_eq!(
            schema_fingerprint(&sentinel_core::ohlcv_arrow_schema()),
            "f7357f5b36208b7767df306bdbeb99fc80e2ff3bc87eda228564cb6d29a22569"
        );
        assert_eq!(
            schema_fingerprint(&sentinel_core::macro_pit_arrow_schema()),
            "7a84128f20e7c21dae84cfce73b097a6ff75a99b1d78e6e1ff1961f9c56e10b7"
        );
    }
}
