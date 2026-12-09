//! Control files, interval arithmetic and the gap ledger (SPEC-0007 §4.6.3–§4.6.6).
//!
//! Every control file is a `serde` struct with `deny_unknown_fields`, written as
//! `sonic_rs::to_vec` bytes with fields in declaration order, sorted vectors and no
//! floats, so equal inputs and clock give byte-identical files.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use jiff::civil::{Date, Time};
use jiff::tz::Offset;
use jiff::Timestamp;
use sentinel_core::{AssetClass, FreshnessBadge, ProviderId, StreamDataset};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::stream::error::StreamError;

/// Gaps shorter than this are not recorded.
pub const GAP_TOLERANCE_NS: i64 = 1_000_000_000;
/// `FreshnessBadge::STREAM_SILENCE_STALE_AFTER` in nanoseconds: the span one `Live`
/// envelope vouches for.
pub const EVIDENCE_NS: i64 = {
    let d = FreshnessBadge::STREAM_SILENCE_STALE_AFTER;
    d.as_secs() as i64 * 1_000_000_000 + d.subsec_nanos() as i64
};
const NS_PER_DAY: i64 = 86_400 * 1_000_000_000;

/// Manifest format tag.
pub const MANIFEST_FORMAT: &str = "sentinel.stream_partition";
/// Open-ledger format tag.
pub const OPEN_FORMAT: &str = "sentinel.stream_partition_open";
/// Tombstone format tag.
pub const DROPPED_FORMAT: &str = "sentinel.stream_partition_dropped";
/// Recorder state format tag.
pub const STATE_FORMAT: &str = "sentinel.stream_recorder_state";
/// Journal format tag.
pub const JOURNAL_FORMAT: &str = "sentinel.stream_recorder_journal";

/// Closed gap reasons, in priority order (highest first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapReason {
    /// The recorder was not running.
    CollectorOff,
    /// Recording paused by the disk budget.
    OverBudget,
    /// Events dropped on a full channel.
    RecorderDropped,
    /// The venue stream was stale or resyncing.
    SourceError,
    /// Deltas before the first recorded snapshot.
    NoBaseSnapshot,
    /// Watched, recorder up, no `Live` evidence.
    NotServed,
}

impl GapReason {
    /// Every reason, highest priority first.
    pub const ALL: [Self; 6] = [
        Self::CollectorOff,
        Self::OverBudget,
        Self::RecorderDropped,
        Self::SourceError,
        Self::NoBaseSnapshot,
        Self::NotServed,
    ];

    /// Whether the span is lost data (subtracted from every coverage).
    #[must_use]
    pub const fn is_loss(self) -> bool {
        matches!(self, Self::OverBudget | Self::RecorderDropped)
    }
}

/// `detail` of a [`GapReason::NotServed`] gap.
pub const NOT_SERVED_DETAIL: &str = "watched but not served";

/// One committed segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentEntry {
    /// File name (`seg-….parquet`).
    pub name: String,
    /// Lower-case hex SHA-256 of the file bytes.
    pub sha256: String,
    /// File size.
    pub bytes: u64,
    /// Rows.
    pub rows: u64,
    /// Smallest `received_at_ns`.
    pub min_received_ns: i64,
    /// Largest `received_at_ns`.
    pub max_received_ns: i64,
}

/// Covered half-open span of one instrument.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageEntry {
    /// `<venue>:<symbol>`.
    pub instrument_key: String,
    /// Inclusive start.
    pub start_ns: i64,
    /// Exclusive end.
    pub end_ns: i64,
}

/// Uncovered span of one instrument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GapEntry {
    /// `<venue>:<symbol>`.
    pub instrument_key: String,
    /// Inclusive start.
    pub start_ns: i64,
    /// Exclusive end.
    pub end_ns: i64,
    /// Reason.
    pub reason: GapReason,
    /// English detail (≤ 200 bytes, no URL, token or key).
    pub detail: String,
    /// Seal instant.
    pub recorded_at_ns: i64,
    /// Set when later coverage fills the gap completely.
    pub filled_at_ns: Option<i64>,
}

/// Reason mark recorded when a condition happens.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReasonMark {
    /// `None` = every instrument.
    pub instrument_key: Option<String>,
    /// Inclusive start.
    pub start_ns: i64,
    /// Exclusive end.
    pub end_ns: i64,
    /// Reason.
    pub reason: GapReason,
    /// Detail.
    pub detail: String,
}

/// `supersedes` of a manifest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Supersedes {
    /// Previous version.
    pub version: u32,
    /// SHA-256 of the previous manifest file bytes.
    pub sha256: String,
}

/// Sealed partition version (format 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartitionManifest {
    /// [`MANIFEST_FORMAT`].
    pub format: String,
    /// `1`.
    pub format_version: u32,
    /// Dataset directory name.
    pub dataset: String,
    /// Asset-class code.
    pub asset_class: String,
    /// Provider id.
    pub venue: String,
    /// `YYYY-MM-DD` (UTC).
    pub date: String,
    /// Version (`_v{version:04}.manifest.json`).
    pub version: u32,
    /// Seal (or correction) instant.
    pub sealed_at_ns: i64,
    /// Previous version, if any.
    pub supersedes: Option<Supersedes>,
    /// Σ rows.
    pub rows: u64,
    /// Σ bytes.
    pub bytes: u64,
    /// Sorted by name.
    pub segments: Vec<SegmentEntry>,
    /// Sorted by `(instrument_key, start_ns)`.
    pub coverage: Vec<CoverageEntry>,
    /// Sorted by `(instrument_key, start_ns)`.
    pub gaps: Vec<GapEntry>,
}

/// Ledger of an open partition (`_open.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenLedger {
    /// [`OPEN_FORMAT`].
    pub format: String,
    /// `1`.
    pub format_version: u32,
    /// Dataset directory name.
    pub dataset: String,
    /// Asset-class code.
    pub asset_class: String,
    /// Provider id.
    pub venue: String,
    /// `YYYY-MM-DD` (UTC).
    pub date: String,
    /// Sorted by name.
    pub segments: Vec<SegmentEntry>,
    /// Sorted, merged.
    pub coverage: Vec<CoverageEntry>,
    /// Sorted.
    pub marks: Vec<ReasonMark>,
}

/// Tombstone of a dropped partition (`_dropped.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DroppedTombstone {
    /// [`DROPPED_FORMAT`].
    pub format: String,
    /// `1`.
    pub format_version: u32,
    /// Dataset directory name.
    pub dataset: String,
    /// Asset-class code.
    pub asset_class: String,
    /// Provider id.
    pub venue: String,
    /// `YYYY-MM-DD` (UTC).
    pub date: String,
    /// Drop instant.
    pub dropped_at_ns: i64,
    /// `"age"` or `"budget"`.
    pub reason: String,
    /// Manifest version dropped.
    pub version: u32,
    /// Rows deleted.
    pub rows: u64,
    /// Bytes deleted.
    pub bytes: u64,
}

/// Watch span of one instrument.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchSpan {
    /// `<venue>:<symbol>`.
    pub instrument_key: String,
    /// Asset-class code.
    pub asset_class: String,
    /// Provider id.
    pub venue: String,
    /// Inclusive start.
    pub start_ns: i64,
    /// Exclusive end (`None` = still watched).
    pub end_ns: Option<i64>,
}

/// `_stream_recorder/state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecorderState {
    /// [`STATE_FORMAT`].
    pub format: String,
    /// The recorder vouched for its liveness up to here.
    pub alive_until_ns: i64,
    /// Next segment writer sequence.
    pub next_writer_seq: u64,
    /// Next journal sequence.
    pub next_flush_seq: u64,
    /// Sorted watch spans.
    pub spans: Vec<WatchSpan>,
}

/// One journaled segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalSegment {
    /// Partition path relative to the root (forward slashes).
    pub partition: String,
    /// Segment.
    pub segment: SegmentEntry,
}

/// Ledger delta of one partition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerDelta {
    /// Partition path relative to the root (forward slashes).
    pub partition: String,
    /// Coverage claimed by this flush.
    pub coverage: Vec<CoverageEntry>,
    /// Marks recorded since the previous flush.
    pub marks: Vec<ReasonMark>,
}

/// `_stream_recorder/journal/<flush_seq:020>.json`: a pending flush intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    /// [`JOURNAL_FORMAT`].
    pub format: String,
    /// Sequence of this journal.
    pub flush_seq: u64,
    /// Segments to rename and list.
    pub segments: Vec<JournalSegment>,
    /// Per-partition ledger deltas.
    pub deltas: Vec<LedgerDelta>,
    /// Recorder state after the flush (watch changes, sequences, liveness).
    pub state: RecorderState,
}

/// Serializes a control file.
pub fn to_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, StreamError> {
    sonic_rs::to_vec(value).map_err(|_| StreamError::recorder("cannot encode control file"))
}

/// Parses a control file.
pub fn from_bytes<T: for<'de> Deserialize<'de>>(bytes: &[u8], rel: &str) -> Result<T, StreamError> {
    sonic_rs::from_slice(bytes).map_err(|_| StreamError::Integrity {
        path: rel.to_owned(),
        reason: "malformed control file",
    })
}

/// Lower-case hex SHA-256.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Lower-case hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0xf)]));
    }
    out
}

/// SHA-256 and size of a file.
pub fn file_sha256(path: &Path) -> Result<(String, u64), StreamError> {
    let bytes = fs::read(path)?;
    Ok((sha256_hex(&bytes), bytes.len() as u64))
}

/// `std::fs::rename`, retried on Windows while a reader briefly holds the file.
pub fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Err(e)
                if cfg!(windows)
                    && e.kind() == std::io::ErrorKind::PermissionDenied
                    && attempt < 20 =>
            {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

/// Best-effort parent directory fsync (Unix only).
pub fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Atomic write: `<name>.tmp` → `sync_all` → rename → parent fsync. With `create_new`,
/// an existing target is an integrity error (never overwritten).
pub fn write_atomic(
    root: &Path,
    path: &Path,
    bytes: &[u8],
    create_new: bool,
) -> Result<(), StreamError> {
    if create_new && path.exists() {
        return Err(StreamError::Integrity {
            path: rel_path(root, path),
            reason: "rename target already exists",
        });
    }
    let dir = path
        .parent()
        .ok_or_else(|| StreamError::recorder("control file without a parent"))?;
    fs::create_dir_all(dir)?;
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    rename_retry(&tmp, path)?;
    sync_dir(dir);
    Ok(())
}

/// Path relative to `root` with forward slashes.
#[must_use]
pub fn rel_path(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// UTC date of an instant.
pub fn utc_date(ns: i64) -> Result<Date, StreamError> {
    let ts = Timestamp::from_nanosecond(i128::from(ns))
        .map_err(|_| StreamError::recorder("timestamp out of range"))?;
    Ok(Offset::UTC.to_datetime(ts).date())
}

/// `start(D)` in UTC nanoseconds.
pub fn day_start(date: Date) -> Result<i64, StreamError> {
    let ts = Offset::UTC
        .to_timestamp(date.to_datetime(Time::midnight()))
        .map_err(|_| StreamError::recorder("date out of range"))?;
    i64::try_from(ts.as_nanosecond()).map_err(|_| StreamError::recorder("date out of range"))
}

/// `[start(D), start(D+1))`.
pub fn day_range(date: Date) -> Result<(i64, i64), StreamError> {
    let s = day_start(date)?;
    Ok((s, s.saturating_add(NS_PER_DAY)))
}

/// Every UTC date touched by `[start, end)`.
pub fn dates_in(start: i64, end: i64) -> Result<Vec<Date>, StreamError> {
    if end <= start {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut d = utc_date(start)?;
    loop {
        out.push(d);
        let (_, next) = day_range(d)?;
        if next >= end {
            return Ok(out);
        }
        d = d
            .tomorrow()
            .map_err(|_| StreamError::recorder("date out of range"))?;
    }
}

/// Partition identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PartKey {
    /// UTC date.
    pub date: Date,
    /// Index in [`StreamDataset::ALL`].
    pub ds: u8,
    /// Asset class.
    pub asset_class: AssetClass,
    /// Provider id.
    pub venue: String,
}

impl PartKey {
    /// Dataset.
    #[must_use]
    pub fn dataset(&self) -> StreamDataset {
        StreamDataset::ALL[usize::from(self.ds)]
    }

    /// Index of a dataset.
    #[must_use]
    pub fn ds_index(dataset: StreamDataset) -> u8 {
        match dataset {
            StreamDataset::BookSnapshots => 0,
            StreamDataset::BookDeltas => 1,
            StreamDataset::Trades => 2,
            StreamDataset::PerpStats => 3,
        }
    }

    /// Directory under `root` (via `stream_partition_path`).
    ///
    /// Every partition file the writer creates is placed through here, so a venue that is
    /// never recorded fails closed with `StreamError::Recorder(KALSHI_NEVER_RECORDED)`
    /// before any directory or file exists (SPEC-0007 A6).
    pub fn dir(&self, root: &Path) -> Result<PathBuf, StreamError> {
        super::writer::refuse_venue(&self.venue)?;
        let venue = ProviderId::new(self.venue.as_str())?;
        Ok(sentinel_core::stream_partition_path(
            root,
            self.dataset(),
            self.asset_class,
            &venue,
            self.date,
        ))
    }

    /// Path relative to the root (forward slashes).
    #[must_use]
    pub fn rel(&self) -> String {
        format!(
            "{}/asset_class={}/venue={}/date={}",
            self.dataset().dir_name(),
            self.asset_class.code(),
            self.venue,
            self.date
        )
    }

    /// Parses [`PartKey::rel`].
    pub fn parse_rel(rel: &str) -> Option<Self> {
        let mut parts = rel.split('/');
        let ds_name = parts.next()?;
        let ac = parts.next()?.strip_prefix("asset_class=")?;
        let venue = parts.next()?.strip_prefix("venue=")?;
        let date = parts.next()?.strip_prefix("date=")?;
        if parts.next().is_some() {
            return None;
        }
        let dataset = StreamDataset::ALL
            .into_iter()
            .find(|d| d.dir_name() == ds_name)?;
        let asset_class = AssetClass::ALL.into_iter().find(|a| a.code() == ac)?;
        Some(Self {
            date: date.parse().ok()?,
            ds: Self::ds_index(dataset),
            asset_class,
            venue: venue.to_owned(),
        })
    }

    /// Whether instruments of `asset_class` expect this dataset (`stream_perp_stats`
    /// only for `PERP`).
    #[must_use]
    pub fn expects(dataset: StreamDataset, asset_class: AssetClass) -> bool {
        match dataset {
            StreamDataset::PerpStats => asset_class == AssetClass::Perp,
            _ => matches!(asset_class, AssetClass::Perp | AssetClass::Pm),
        }
    }

    /// Fresh open ledger.
    #[must_use]
    pub fn open_ledger(&self) -> OpenLedger {
        OpenLedger {
            format: OPEN_FORMAT.into(),
            format_version: 1,
            dataset: self.dataset().dir_name().into(),
            asset_class: self.asset_class.code().into(),
            venue: self.venue.clone(),
            date: self.date.to_string(),
            segments: Vec::new(),
            coverage: Vec::new(),
            marks: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------------
// Interval arithmetic over sorted, merged half-open spans.

/// Sorts and merges overlapping or touching spans; drops empty ones.
#[must_use]
pub fn merge(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.retain(|(s, e)| e > s);
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
    for (s, e) in spans {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

/// `a ∩ [lo, hi)`.
#[must_use]
pub fn clip(a: &[(i64, i64)], lo: i64, hi: i64) -> Vec<(i64, i64)> {
    a.iter()
        .filter_map(|&(s, e)| {
            let (s, e) = (s.max(lo), e.min(hi));
            (e > s).then_some((s, e))
        })
        .collect()
}

/// `a − b` (both merged).
#[must_use]
pub fn subtract(a: &[(i64, i64)], b: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for &(s, e) in a {
        let mut cur = s;
        for &(bs, be) in b {
            if be <= cur || bs >= e {
                continue;
            }
            if bs > cur {
                out.push((cur, bs));
            }
            cur = cur.max(be);
            if cur >= e {
                break;
            }
        }
        if cur < e {
            out.push((cur, e));
        }
    }
    out
}

/// Whether merged `set` covers `[s, e)` completely.
#[must_use]
pub fn covers(set: &[(i64, i64)], s: i64, e: i64) -> bool {
    subtract(&[(s, e)], set).is_empty()
}

/// Coverage entries of one instrument → spans.
#[must_use]
pub fn spans_of(coverage: &[CoverageEntry], key: &str) -> Vec<(i64, i64)> {
    coverage
        .iter()
        .filter(|c| c.instrument_key == key)
        .map(|c| (c.start_ns, c.end_ns))
        .collect()
}

/// Merges coverage entries per instrument, sorted by `(instrument_key, start_ns)`.
#[must_use]
pub fn merge_coverage(entries: Vec<CoverageEntry>) -> Vec<CoverageEntry> {
    let mut by_key: std::collections::BTreeMap<String, Vec<(i64, i64)>> =
        std::collections::BTreeMap::new();
    for c in entries {
        by_key
            .entry(c.instrument_key)
            .or_default()
            .push((c.start_ns, c.end_ns));
    }
    let mut out = Vec::new();
    for (key, spans) in by_key {
        for (s, e) in merge(spans) {
            out.push(CoverageEntry {
                instrument_key: key.clone(),
                start_ns: s,
                end_ns: e,
            });
        }
    }
    out
}

/// Adds marks: identical or contained marks are no-ops, touching marks with the same
/// key, reason and detail are merged; the result stays sorted.
pub fn add_marks(marks: &mut Vec<ReasonMark>, new: impl IntoIterator<Item = ReasonMark>) {
    for m in new {
        if m.end_ns <= m.start_ns {
            continue;
        }
        let same = |x: &ReasonMark| {
            x.instrument_key == m.instrument_key && x.reason == m.reason && x.detail == m.detail
        };
        if marks
            .iter()
            .any(|x| same(x) && x.start_ns <= m.start_ns && x.end_ns >= m.end_ns)
        {
            continue;
        }
        if let Some(x) = marks
            .iter_mut()
            .find(|x| same(x) && x.start_ns <= m.end_ns && m.start_ns <= x.end_ns)
        {
            x.start_ns = x.start_ns.min(m.start_ns);
            x.end_ns = x.end_ns.max(m.end_ns);
        } else {
            marks.push(m);
        }
    }
    marks.sort();
}

/// Merged spans of one instrument.
pub type InstrumentSpans = (String, Vec<(i64, i64)>);

/// Expected spans per instrument of a partition: watch spans ∩ the day.
pub fn expected_spans(
    key: &PartKey,
    spans: &[WatchSpan],
) -> Result<Vec<InstrumentSpans>, StreamError> {
    let (lo, hi) = day_range(key.date)?;
    let mut by_key: std::collections::BTreeMap<String, Vec<(i64, i64)>> =
        std::collections::BTreeMap::new();
    if !PartKey::expects(key.dataset(), key.asset_class) {
        return Ok(Vec::new());
    }
    for s in spans {
        if s.venue != key.venue || s.asset_class != key.asset_class.code() {
            continue;
        }
        let end = s.end_ns.unwrap_or(i64::MAX);
        let (a, b) = (s.start_ns.max(lo), end.min(hi));
        if b > a {
            by_key
                .entry(s.instrument_key.clone())
                .or_default()
                .push((a, b));
        }
    }
    Ok(by_key.into_iter().map(|(k, v)| (k, merge(v))).collect())
}

/// Gaps of a partition at seal: expected − coverage (loss spans subtracted), pieces
/// under [`GAP_TOLERANCE_NS`] dropped, the rest split at mark boundaries and labelled
/// with the highest-priority overlapping mark.
#[must_use]
pub fn compute_gaps(
    expected: &[(String, Vec<(i64, i64)>)],
    coverage: &[CoverageEntry],
    marks: &[ReasonMark],
    recorded_at_ns: i64,
) -> Vec<GapEntry> {
    let mut out = Vec::new();
    let loss: Vec<(i64, i64)> = merge(
        marks
            .iter()
            .filter(|m| m.reason.is_loss())
            .map(|m| (m.start_ns, m.end_ns))
            .collect(),
    );
    for (key, exp) in expected {
        let cov = subtract(&merge(spans_of(coverage, key)), &loss);
        let relevant: Vec<&ReasonMark> = marks
            .iter()
            .filter(|m| m.instrument_key.as_deref().is_none_or(|k| k == key))
            .collect();
        for (s, e) in subtract(exp, &cov) {
            if e - s < GAP_TOLERANCE_NS {
                continue;
            }
            let mut cuts = vec![s, e];
            for m in &relevant {
                for t in [m.start_ns, m.end_ns] {
                    if t > s && t < e {
                        cuts.push(t);
                    }
                }
            }
            cuts.sort_unstable();
            cuts.dedup();
            let mut pieces: Vec<GapEntry> = Vec::new();
            for w in cuts.windows(2) {
                let (ps, pe) = (w[0], w[1]);
                let label = relevant
                    .iter()
                    .filter(|m| m.start_ns < pe && m.end_ns > ps)
                    .min_by_key(|m| (m.reason, m.start_ns));
                let (reason, detail) = label
                    .map_or((GapReason::NotServed, NOT_SERVED_DETAIL.to_owned()), |m| {
                        (m.reason, m.detail.clone())
                    });
                match pieces.last_mut() {
                    Some(last) if last.reason == reason && last.detail == detail => {
                        last.end_ns = pe;
                    }
                    _ => pieces.push(GapEntry {
                        instrument_key: key.clone(),
                        start_ns: ps,
                        end_ns: pe,
                        reason,
                        detail,
                        recorded_at_ns,
                        filled_at_ns: None,
                    }),
                }
            }
            out.extend(pieces);
        }
    }
    out.sort_by(|a, b| (&a.instrument_key, a.start_ns).cmp(&(&b.instrument_key, b.start_ns)));
    out
}

/// Truncates a detail to 200 bytes on a char boundary.
#[must_use]
pub fn bounded_detail(mut detail: String) -> String {
    if detail.len() > 200 {
        let mut cut = 200;
        while !detail.is_char_boundary(cut) {
            cut -= 1;
        }
        detail.truncate(cut);
    }
    detail
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn interval_arithmetic() {
        assert_eq!(
            merge(vec![(5, 7), (0, 2), (2, 3), (6, 9)]),
            [(0, 3), (5, 9)]
        );
        assert_eq!(subtract(&[(0, 10)], &[(2, 3), (5, 12)]), [(0, 2), (3, 5)]);
        assert_eq!(clip(&[(0, 10), (20, 30)], 5, 25), [(5, 10), (20, 25)]);
        assert!(covers(&[(0, 5), (5, 10)], 1, 10));
        assert!(!covers(&[(0, 5), (6, 10)], 1, 10));
    }

    #[test]
    fn dates_and_partition_paths() {
        let d: Date = "2026-12-07".parse().unwrap();
        assert_eq!(day_start(d).unwrap(), 1_796_601_600_000_000_000);
        assert_eq!(
            utc_date(1_796_601_600_000_000_000 - 1).unwrap().to_string(),
            "2026-12-06"
        );
        assert_eq!(
            dates_in(1_796_601_600_000_000_000 - 1, 1_796_601_600_000_000_000 + 1)
                .unwrap()
                .len(),
            2
        );
        let k = PartKey {
            date: d,
            ds: 1,
            asset_class: AssetClass::Perp,
            venue: "binance".into(),
        };
        assert_eq!(
            k.rel(),
            "stream_book_deltas/asset_class=PERP/venue=binance/date=2026-12-07"
        );
        assert_eq!(PartKey::parse_rel(&k.rel()), Some(k.clone()));
        let root = Path::new("root");
        assert_eq!(rel_path(root, &k.dir(root).unwrap()), k.rel());
    }

    #[test]
    fn marks_merge_and_stay_idempotent() {
        let m = |s, e| ReasonMark {
            instrument_key: None,
            start_ns: s,
            end_ns: e,
            reason: GapReason::OverBudget,
            detail: "disk budget exceeded".into(),
        };
        let mut v = Vec::new();
        add_marks(&mut v, [m(0, 5), m(5, 9)]);
        add_marks(&mut v, [m(1, 4), m(0, 9)]);
        assert_eq!(v, [m(0, 9)]);
    }
}
