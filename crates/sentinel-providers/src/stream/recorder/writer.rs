//! The recorder's single writer: buffering, the journaled flush tick, crash recovery,
//! sealing and versions, the coverage and gap ledger, retention and the disk budget
//! (SPEC-0007 §4.6.2–§4.6.7).
//!
//! Every method here does synchronous `std::fs` I/O and runs inside
//! `tokio::task::spawn_blocking`, driven by the writer task in [`super`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sentinel_core::{
    AssetClass, DataHubTopic, FreshnessBadge, MarketTickEnvelope, MarketTickPayload, StreamDataset,
    StreamState, VenueInstrumentKey,
};

use super::ledger::{
    add_marks, bounded_detail, clip, covers, dates_in, day_range, day_start, expected_spans,
    from_bytes, merge, merge_coverage, rel_path, rename_retry, sha256_hex, spans_of, subtract,
    sync_dir, to_bytes, utc_date, write_atomic, CoverageEntry, DroppedTombstone, GapReason,
    Journal, JournalSegment, LedgerDelta, OpenLedger, PartKey, PartitionManifest, ReasonMark,
    RecorderState, SegmentEntry, Supersedes, WatchSpan, DROPPED_FORMAT, EVIDENCE_NS,
    JOURNAL_FORMAT, MANIFEST_FORMAT, STATE_FORMAT,
};
use super::segment::{
    aggressor_code, listed_segments, read_highest_manifest, write_segment, writer_properties, Row,
    SegBuffer, EMPTY_BOOK_LEVEL,
};
use super::{RecorderConfig, RecoveryReport, RetentionPolicy, KALSHI_NEVER_RECORDED};
use crate::official::clock::Clock;
use crate::stream::error::StreamError;
use crate::stream::kalshi::VENUE as KALSHI;
use crate::stream::perps::normalize::LotMultiplier;

/// Control directory below `parquet_root`.
pub(crate) const CONTROL_DIR: &str = "_stream_recorder";
/// Minimum spacing of retention passes.
const RETENTION_EVERY_NS: i64 = 300 * 1_000_000_000;

const DETAIL_COLLECTOR_OFF: &str = "recorder not running";
const DETAIL_OVER_BUDGET: &str = "disk budget exceeded";
const DETAIL_NO_BASE: &str = "no base snapshot";
const DETAIL_RESYNCING: &str = "resyncing";

/// Lock-free counters shared with [`super::RecorderHandle`].
#[derive(Debug, Default)]
pub(crate) struct Shared {
    pub rows_written: AtomicU64,
    pub segments_committed: AtomicU64,
    pub dropped_events: AtomicU64,
    pub partitions_sealed: AtomicU64,
    pub versions_created: AtomicU64,
    pub late_rows: AtomicU64,
    pub late_discarded: AtomicU64,
    pub gaps_recorded: AtomicU64,
    pub budget_discarded: AtomicU64,
    pub bytes_on_disk: AtomicU64,
    pub over_budget: AtomicBool,
    /// Peak of the row-buffer byte accounting (test evidence for the RAM ceiling).
    pub peak_buffered: AtomicU64,
    /// Book chains broken by a recorder loss (A7.1).
    pub chain_breaks: AtomicU64,
}

fn add(counter: &AtomicU64, n: u64) {
    counter.fetch_add(n, Ordering::Relaxed);
}

/// Counts `n` chain breaks (A7.1) with one `debug` line that carries no envelope field.
fn note_breaks(shared: &Shared, n: u64) {
    if n > 0 {
        add(&shared.chain_breaks, n);
        tracing::debug!(chains = n, "recorder loss broke the book chain");
    }
}

/// Test-only crash points (SPEC-0007 §7 A3 crash safety). Outside tests the checks are
/// no-ops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub(crate) enum CrashPoint {
    /// After the segment `.tmp` files are synced, before the journal.
    AfterTmpSync,
    /// After the journal write.
    AfterJournal,
    /// After the segment renames.
    AfterRename,
    /// After the ledger apply, before the journal delete.
    AfterApply,
    /// After a seal's manifest write, before the `_open.json` delete.
    AfterManifest,
    /// After a drop's tombstone, before the segment deletes.
    AfterTombstone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PState {
    Open,
    Sealed,
    Dropped,
}

/// Scope of a pending mark: `None` = every instrument, else the instrument's class and
/// venue.
type Scope = Option<(AssetClass, String)>;

/// Per-instrument session state (bounded by the instruments seen).
#[derive(Debug)]
struct Inst {
    key: Arc<str>,
    ac: AssetClass,
    venue: String,
    span_open: bool,
    /// Current evidence run `[start, end)`.
    run: Option<(i64, i64)>,
    /// Closed runs not yet claimed.
    runs: Vec<(i64, i64)>,
    first_snapshot: Option<i64>,
    /// `snapshot_id` stamped on later delta rows (§4.6.2): the newest **recorded**
    /// snapshot while the chain runs. A recorder loss of one of the instrument's book rows
    /// (a channel drop, or its snapshot or delta discarded over budget or for a dropped
    /// partition) clears it (A7.1), so later deltas are skipped until the next recorded
    /// snapshot and never chain to the pre-loss base. A book rebuilt inside a
    /// `recorder_dropped`, `over_budget` or `no_base_snapshot` gap of
    /// `stream_book_deltas` is therefore the pre-gap book: stale, never mis-chained.
    /// Readers decide from the ledger whether to trust it (A7.2).
    snapshot_id: Option<u64>,
    /// Newest recorded snapshot id of the session. A chain break does not clear it, so
    /// the stamp rule in `Writer::ingest` still orders every snapshot after it.
    last_snapshot_id: Option<u64>,
    /// Start of the current no-base span (deltas skipped, `no_base_snapshot` mark).
    no_base_from: Option<i64>,
    /// Ended no-base spans, excluded from delta coverage (A7.1); pruned like the watch
    /// spans.
    no_base: Vec<(i64, i64)>,
    source_err: Option<(i64, String)>,
}

impl Inst {
    fn new(key: &VenueInstrumentKey, ac: AssetClass) -> Self {
        Self {
            key: Arc::from(key.to_string()),
            ac,
            venue: key.venue.as_str().to_owned(),
            span_open: false,
            run: None,
            runs: Vec::new(),
            first_snapshot: None,
            snapshot_id: None,
            last_snapshot_id: None,
            no_base_from: None,
            no_base: Vec::new(),
            source_err: None,
        }
    }

    fn scope(&self) -> Scope {
        Some((self.ac, self.venue.clone()))
    }

    fn mark(&self, start: i64, end: i64, reason: GapReason, detail: &str) -> ReasonMark {
        ReasonMark {
            instrument_key: Some(self.key.to_string()),
            start_ns: start,
            end_ns: end,
            reason,
            detail: detail.to_owned(),
        }
    }

    fn ensure_span(&mut self, t: i64, spans: &mut Vec<WatchSpan>) {
        if self.span_open {
            return;
        }
        self.span_open = true;
        spans.push(WatchSpan {
            instrument_key: self.key.to_string(),
            asset_class: self.ac.code().to_owned(),
            venue: self.venue.clone(),
            start_ns: t,
            end_ns: None,
        });
        spans.sort();
        // No running chain (none yet, or broken by a loss, A7.1): deltas lack a base.
        if self.snapshot_id.is_none() && self.no_base_from.is_none() {
            self.no_base_from = Some(t);
        }
    }

    /// Ends the current no-base span at `t` and queues its `no_base_snapshot` mark.
    ///
    /// A span touching or overlapping the previous one extends it in place: under a
    /// sustained channel overflow every snapshot restarts the chain and the next drop
    /// breaks it again at that snapshot, so the list stays bounded by the separate
    /// spans rather than growing by one entry per cycle. An empty span is not kept.
    fn end_no_base(&mut self, t: i64, pending: &mut Vec<(ReasonMark, Scope)>) {
        if let Some(s) = self.no_base_from.take() {
            match self.no_base.last_mut() {
                Some(last) if s <= last.1 && t >= last.0 => {
                    *last = (last.0.min(s), last.1.max(t));
                }
                _ if t > s => self.no_base.push((s, t)),
                _ => {}
            }
            pending.push((
                self.mark(s, t, GapReason::NoBaseSnapshot, DETAIL_NO_BASE),
                self.scope(),
            ));
        }
    }

    /// A recorder loss at `t` (A7.1): a running chain is broken, so later deltas are
    /// skipped until the next recorded snapshot, and a no-base span starts at `t` while
    /// the watch span is open (a closed span starts one when it reopens). Returns whether
    /// a chain was running.
    fn break_chain(&mut self, t: i64) -> bool {
        if self.snapshot_id.take().is_none() {
            return false;
        }
        if self.span_open && self.no_base_from.is_none() {
            self.no_base_from = Some(t);
        }
        true
    }

    /// No-base spans of the instrument (ended and current), merged.
    fn no_base_spans(&self) -> Vec<(i64, i64)> {
        let mut spans = self.no_base.clone();
        spans.extend(self.no_base_from.map(|s| (s, i64::MAX)));
        merge(spans)
    }

    fn close(&mut self, t: i64, spans: &mut [WatchSpan], pending: &mut Vec<(ReasonMark, Scope)>) {
        if self.span_open {
            for s in spans.iter_mut() {
                if *s.instrument_key == *self.key && s.end_ns.is_none() {
                    s.end_ns = Some(t.max(s.start_ns));
                }
            }
            spans.sort();
            self.span_open = false;
        }
        self.cut(t);
        self.end_source_err(t, pending);
        self.end_no_base(t, pending);
    }

    fn end_source_err(&mut self, t: i64, pending: &mut Vec<(ReasonMark, Scope)>) {
        if let Some((s, detail)) = self.source_err.take() {
            pending.push((
                self.mark(s, t, GapReason::SourceError, &detail),
                self.scope(),
            ));
        }
    }

    /// `Live` evidence at `t`: covers `[t, t + 30 s)` until cut.
    fn evidence(&mut self, t: i64, pending: &mut Vec<(ReasonMark, Scope)>) {
        self.end_source_err(t, pending);
        let end = t.saturating_add(EVIDENCE_NS);
        self.run = match self.run.take() {
            // Overlapping or touching (also out of order, e.g. after a clock step).
            Some((s, e)) if t <= e && end >= s => Some((s.min(t), e.max(end))),
            // Entirely before the current run: a closed run of its own.
            Some(r) if end < r.0 => {
                self.runs.push((t, end));
                Some(r)
            }
            Some(r) => {
                self.runs.push(r);
                Some((t, end))
            }
            None => Some((t, end)),
        };
    }

    /// A non-`Live` status at `r` ends the current evidence run.
    fn cut(&mut self, r: i64) {
        if let Some((s, e)) = self.run.take() {
            let e = e.min(r);
            if e > s {
                self.runs.push((s, e));
            }
        }
    }

    /// Evidence claimable up to `claim`; claimed closed runs are forgotten and the live
    /// run starts again at `claim`, so a flush costs O(window), not O(run length). The
    /// ledger already holds the claimed part (coverage is a union), and an out-of-order
    /// `evidence` before `claim` still widens the run backwards.
    fn claim(&mut self, claim: i64) -> Vec<(i64, i64)> {
        let mut spans = std::mem::take(&mut self.runs);
        spans.extend(self.run);
        if let Some((s, e)) = self.run {
            self.run = Some((s.max(claim).min(e), e));
        }
        merge(clip(&merge(spans), i64::MIN, claim))
    }
}

fn venue_key(topic: &DataHubTopic) -> Option<&VenueInstrumentKey> {
    match topic {
        DataHubTopic::PerpBook(k)
        | DataHubTopic::PerpTrade(k)
        | DataHubTopic::PerpStats(k)
        | DataHubTopic::PredictionBook(k)
        | DataHubTopic::PredictionTrade(k) => Some(k),
        _ => None,
    }
}

/// Whether `venue` is never recorded (SPEC-0007 A6; owner decision #45): Kalshi data is
/// loaded on demand only and never stored (SPEC-0036 A1). ASCII case is ignored, because
/// venues parsed from disk (partition paths, `state.json`, journals) are not validated.
pub(crate) fn never_recorded(venue: &str) -> bool {
    venue.eq_ignore_ascii_case(KALSHI)
}

/// Whether a watch span belongs to a never-recorded venue (A6), by its `venue` field or
/// by the venue of its `instrument_key` (`<venue>:<symbol>`).
fn span_never_recorded(span: &WatchSpan) -> bool {
    never_recorded(&span.venue)
        || span
            .instrument_key
            .split_once(':')
            .is_some_and(|(venue, _)| never_recorded(venue))
}

/// Whether a partition path relative to the root names a never-recorded venue (A6).
fn partition_never_recorded(rel: &str) -> bool {
    PartKey::parse_rel(rel).is_some_and(|pk| never_recorded(&pk.venue))
}

/// `Err(StreamError::Recorder(KALSHI_NEVER_RECORDED))` for a venue that is never
/// recorded (A6). The error carries no Kalshi value.
pub(crate) fn refuse_venue(venue: &str) -> Result<(), StreamError> {
    if never_recorded(venue) {
        return Err(StreamError::recorder(KALSHI_NEVER_RECORDED));
    }
    Ok(())
}

/// Whether an envelope is refused (A6): its topic venue **or** its `source_provider` is
/// never recorded. Both count, because the partition path uses `source_provider`.
pub(crate) fn refused_envelope(env: &MarketTickEnvelope) -> bool {
    never_recorded(env.source_provider.as_str())
        || venue_key(&env.topic).is_some_and(|k| never_recorded(k.venue.as_str()))
}

/// Venue key and asset class of a recordable topic.
pub(crate) fn recordable(topic: &DataHubTopic) -> Option<(&VenueInstrumentKey, AssetClass)> {
    Some((venue_key(topic)?, topic.asset_class()?))
}

fn expected_datasets(ac: AssetClass) -> impl Iterator<Item = StreamDataset> {
    StreamDataset::ALL
        .into_iter()
        .filter(move |d| PartKey::expects(*d, ac))
}

fn ac_of(code: &str) -> Option<AssetClass> {
    AssetClass::ALL.into_iter().find(|a| a.code() == code)
}

/// `budget * 9 / 10` (integer division, without overflow).
fn ninety_percent(budget: u64) -> u64 {
    u64::try_from(u128::from(budget) * 9 / 10).unwrap_or(u64::MAX)
}

fn duration_ns(d: Duration) -> i64 {
    i64::try_from(d.as_nanos()).unwrap_or(i64::MAX)
}

/// `sentinel.tick_rule` of a venue: the recorder sees normalized envelopes only, so it
/// records which venue-native grid the connector enforced (`book.rs` rejects off-tick
/// prices; nothing is rounded).
///
/// This is a **per-venue rule descriptor**, not an instrument's actual tick size or
/// `szDecimals`: the recorder has no per-instrument tick input, replay works on `f64`
/// prices, and a Polymarket tick can change inside one segment (spec erratum, #29).
/// Kalshi has no arm: it is never recorded (A6).
fn tick_rule_of(venue: &str) -> &'static str {
    match venue {
        "binance" => "fixed:exchangeInfo.PRICE_FILTER.tickSize",
        "hyperliquid" => "hyperliquid_sig_figs:5:sz_decimals=meta",
        "polymarket" => "fixed:tick_size_change",
        _ => "venue_native",
    }
}

fn remove_if_exists(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn subdirs(dir: &Path) -> Result<Vec<PathBuf>, StreamError> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            out.push(entry.path());
        }
    }
    out.sort();
    Ok(out)
}

fn files(dir: &Path) -> Result<Vec<(String, PathBuf)>, StreamError> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            if let Some(name) = entry.file_name().to_str() {
                out.push((name.to_owned(), entry.path()));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Deletes every `*.tmp` below `dir`, recursively.
fn remove_tmp(dir: &Path, removed: &mut u64) -> Result<(), StreamError> {
    for (name, path) in files(dir)? {
        if name.ends_with(".tmp") && remove_if_exists(&path)? {
            *removed += 1;
        }
    }
    for sub in subdirs(dir)? {
        remove_tmp(&sub, removed)?;
    }
    Ok(())
}

/// Every partition directory below `root`, plus the number of partitions of a venue that
/// is never recorded (A6). Those are skipped: they are never sealed, versioned, counted
/// in `bytes_on_disk`, written or purged.
fn partition_dirs(root: &Path) -> Result<(Vec<(PartKey, PathBuf)>, u64), StreamError> {
    let mut out = Vec::new();
    let mut refused = 0_u64;
    for ds in StreamDataset::ALL {
        for ac in subdirs(&root.join(ds.dir_name()))? {
            for venue in subdirs(&ac)? {
                for date in subdirs(&venue)? {
                    if let Some(pk) = PartKey::parse_rel(&rel_path(root, &date)) {
                        if never_recorded(&pk.venue) {
                            refused += 1;
                            continue;
                        }
                        out.push((pk, date));
                    }
                }
            }
        }
    }
    Ok((out, refused))
}

fn manifest_name(version: u32) -> String {
    format!("_v{version:04}.manifest.json")
}

/// The single writer.
pub(crate) struct Writer {
    root: PathBuf,
    clock: Arc<dyn Clock>,
    max_buffered_bytes: usize,
    max_rows_per_segment: usize,
    zstd_level: i32,
    seal_grace_ns: i64,
    disk_budget_bytes: u64,
    retention: RetentionPolicy,
    shared: Arc<Shared>,
    /// Held for the writer's lifetime; the OS releases it on a crash.
    _lock: fs::File,
    state: RecorderState,
    parts: BTreeMap<PartKey, PState>,
    buffers: BTreeMap<PartKey, SegBuffer>,
    buffered_bytes: usize,
    newest_date: Option<jiff::civil::Date>,
    insts: HashMap<VenueInstrumentKey, Inst>,
    pending: Vec<(ReasonMark, Scope)>,
    over_budget_since: Option<i64>,
    last_recv: Option<i64>,
    /// Highest `received_at_ns` processed: a chain break never starts before it, so
    /// deltas already recorded on the running chain keep their coverage (A7.1).
    max_recv: Option<i64>,
    seen_dropped: u64,
    /// Drop count up to which every running chain has been broken (A7.1 (i)).
    broken_dropped: u64,
    skipped_deltas: u64,
    window_lo: i64,
    last_retention_ns: i64,
    #[cfg(test)]
    pub(crate) crash: Option<CrashPoint>,
}

impl std::fmt::Debug for Writer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Writer")
            .field("root", &self.root)
            .field("buffered_bytes", &self.buffered_bytes)
            .finish_non_exhaustive()
    }
}

impl Writer {
    fn now(&self) -> i64 {
        i64::try_from(self.clock.now().as_nanosecond()).unwrap_or(i64::MAX)
    }

    #[cfg(test)]
    fn crash_check(&self, point: CrashPoint) -> Result<(), StreamError> {
        if self.crash == Some(point) {
            return Err(StreamError::recorder("injected crash"));
        }
        Ok(())
    }

    #[cfg(not(test))]
    #[allow(clippy::unused_self, clippy::unnecessary_wraps)]
    fn crash_check(&self, _point: CrashPoint) -> Result<(), StreamError> {
        Ok(())
    }

    fn control(&self) -> PathBuf {
        self.root.join(CONTROL_DIR)
    }

    // -----------------------------------------------------------------------------
    // Spawn: lock and recovery (§4.6.4).

    /// Takes the root lock and runs recovery before any event is accepted.
    pub(crate) fn open(
        cfg: &RecorderConfig,
        shared: Arc<Shared>,
    ) -> Result<(Self, RecoveryReport), StreamError> {
        let root = cfg.parquet_root.clone();
        let control = root.join(CONTROL_DIR);
        fs::create_dir_all(control.join("journal"))?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(control.join(".lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return Err(StreamError::recorder(
                    "the recorder root is locked by another recorder",
                ));
            }
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        let now = i64::try_from(cfg.clock.now().as_nanosecond()).unwrap_or(i64::MAX);
        let state_path = control.join("state.json");
        let prior: Option<RecorderState> = match fs::read(&state_path) {
            Ok(b) => Some(from_bytes(&b, &rel_path(&root, &state_path))?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let mut w = Self {
            root,
            clock: Arc::clone(&cfg.clock),
            max_buffered_bytes: cfg.max_buffered_bytes,
            max_rows_per_segment: cfg.max_rows_per_segment,
            zstd_level: cfg.zstd_level,
            seal_grace_ns: duration_ns(cfg.seal_grace),
            disk_budget_bytes: cfg.disk_budget_bytes,
            retention: cfg.retention,
            shared,
            _lock: lock,
            state: prior.clone().unwrap_or(RecorderState {
                format: STATE_FORMAT.into(),
                alive_until_ns: now,
                next_writer_seq: 1,
                next_flush_seq: 1,
                spans: Vec::new(),
            }),
            parts: BTreeMap::new(),
            buffers: BTreeMap::new(),
            buffered_bytes: 0,
            newest_date: None,
            insts: HashMap::new(),
            pending: Vec::new(),
            over_budget_since: None,
            last_recv: None,
            max_recv: None,
            seen_dropped: 0,
            broken_dropped: 0,
            skipped_deltas: 0,
            window_lo: now,
            last_retention_ns: now,
            #[cfg(test)]
            crash: None,
        };
        let mut report = RecoveryReport::default();
        // A6: a watch span of a never-recorded venue restored from `state.json` is
        // dropped before anything else, and `state.json` is rewritten at once so it no
        // longer holds the span. Journal states are filtered in `replay_journals`, so no
        // such span reaches a ledger or a later `state.json`.
        let restored = w.state.spans.len();
        w.state.spans.retain(|s| !span_never_recorded(s));
        if w.state.spans.len() != restored {
            write_atomic(&w.root, &state_path, &to_bytes(&w.state)?, false)?;
        }
        let replayed = w.replay_journals(&mut report)?;
        let had_state = prior.is_some() || replayed;
        remove_tmp(&w.control(), &mut report.tmp_removed)?;
        for ds in StreamDataset::ALL {
            remove_tmp(&w.root.join(ds.dir_name()), &mut report.tmp_removed)?;
        }
        w.scan(&mut report)?;
        if had_state {
            w.mark_downtime(now)?;
        }
        // Spans still open belong to this session from its start.
        for span in w.state.spans.clone() {
            if span.end_ns.is_some() {
                continue;
            }
            let (Ok(key), Some(ac)) = (
                span.instrument_key.parse::<VenueInstrumentKey>(),
                ac_of(&span.asset_class),
            ) else {
                continue;
            };
            let mut inst = Inst::new(&key, ac);
            inst.span_open = true;
            inst.no_base_from = Some(now.max(span.start_ns));
            w.insts.insert(key, inst);
        }
        w.seal_due(now)?;
        w.retention_pass(now)?;
        Ok((w, report))
    }

    /// Replays pending journals in `flush_seq` order. Returns whether any was replayed.
    fn replay_journals(&mut self, report: &mut RecoveryReport) -> Result<bool, StreamError> {
        let dir = self.control().join("journal");
        let mut replayed = false;
        for (name, path) in files(&dir)? {
            if !name.ends_with(".json") {
                continue;
            }
            let bytes = fs::read(&path)?;
            let journal_rel = rel_path(&self.root, &path);
            let mut j: Journal = from_bytes(&bytes, &journal_rel)?;
            // A6: a journal naming a never-recorded partition fails recovery before any
            // file is touched. The error names the journal, which carries no Kalshi value.
            if j.segments
                .iter()
                .map(|s| s.partition.as_str())
                .chain(j.deltas.iter().map(|d| d.partition.as_str()))
                .any(partition_never_recorded)
            {
                return Err(StreamError::recorder(format!(
                    "{KALSHI_NEVER_RECORDED}: pending journal {journal_rel}"
                )));
            }
            // A6: a never-recorded watch span in the journal state never reaches the
            // `state.json` that `apply` writes.
            j.state.spans.retain(|s| !span_never_recorded(s));
            let mut abandoned: BTreeSet<String> = BTreeSet::new();
            let mut kept = Vec::new();
            for s in j.segments.drain(..) {
                let pk =
                    PartKey::parse_rel(&s.partition).ok_or_else(|| StreamError::Integrity {
                        path: s.partition.clone(),
                        reason: "malformed partition path",
                    })?;
                let pdir = pk.dir(&self.root)?;
                let fin = pdir.join(&s.segment.name);
                let tmp = pdir.join(format!("{}.tmp", s.segment.name));
                let matches = |p: &Path| -> Result<bool, StreamError> {
                    if !p.is_file() {
                        return Ok(false);
                    }
                    let (sha, len) = super::ledger::file_sha256(p)?;
                    Ok(sha == s.segment.sha256 && len == s.segment.bytes)
                };
                if matches(&fin)? {
                    kept.push(s);
                } else if matches(&tmp)? {
                    // §4.6.3: no rename ever overwrites an existing `.parquet`, here
                    // one whose hash does not match the journal either.
                    if fin.exists() {
                        return Err(StreamError::Integrity {
                            path: rel_path(&self.root, &fin),
                            reason: "rename target already exists",
                        });
                    }
                    rename_retry(&tmp, &fin)?;
                    sync_dir(&pdir);
                    report.segments_completed += 1;
                    kept.push(s);
                } else {
                    report.segments_abandoned += 1;
                    abandoned.insert(s.partition.clone());
                }
            }
            j.segments = kept;
            j.deltas.retain(|d| !abandoned.contains(&d.partition));
            self.state = j.state.clone();
            self.apply(&j)?;
            fs::remove_file(&path)?;
            report.journals_replayed += 1;
            replayed = true;
        }
        Ok(replayed)
    }

    /// Recovery steps 3, 4 and 6: partition states and the byte count.
    fn scan(&mut self, report: &mut RecoveryReport) -> Result<(), StreamError> {
        let mut bytes = 0_u64;
        let (dirs, refused) = partition_dirs(&self.root)?;
        if refused > 0 {
            // A6: once per spawn, with the count only (no venue, key or path).
            tracing::warn!(
                partitions = refused,
                "{refused} partitions of a never-recorded venue under parquet_root; delete them (#45)"
            );
        }
        for (pk, dir) in dirs {
            let names = files(&dir)?;
            let segs = names
                .iter()
                .filter(|(n, _)| n.starts_with("seg-") && n.ends_with(".parquet"));
            if dir.join("_dropped.json").exists() {
                for (_, path) in segs {
                    if remove_if_exists(path)? {
                        report.dropped_files_removed += 1;
                    }
                }
                self.parts.insert(pk, PState::Dropped);
                continue;
            }
            let has_manifest = names
                .iter()
                .any(|(n, _)| n.starts_with("_v") && n.ends_with(".manifest.json"));
            if has_manifest {
                if remove_if_exists(&dir.join("_open.json"))? {
                    report.open_ledgers_removed += 1;
                }
                self.parts.insert(pk.clone(), PState::Sealed);
            } else if dir.join("_open.json").exists() {
                self.parts.insert(pk.clone(), PState::Open);
            }
            let listed: BTreeSet<String> = listed_segments(&dir)?.into_iter().collect();
            for (name, path) in segs {
                bytes += fs::metadata(path)?.len();
                if !listed.contains(name) {
                    report.unreferenced_ignored += 1;
                    tracing::warn!(
                        segment = %rel_path(&self.root, path),
                        "segment listed in no ledger is ignored"
                    );
                }
            }
        }
        self.shared.bytes_on_disk.store(bytes, Ordering::Relaxed);
        Ok(())
    }

    /// Recovery step 5: `collector_off` over `[alive_until_ns, now)` for every partition
    /// a watch span open at `alive_until_ns` expects.
    fn mark_downtime(&mut self, now: i64) -> Result<(), StreamError> {
        let from = self.state.alive_until_ns;
        if now <= from {
            return Ok(());
        }
        let mut targets: BTreeMap<PartKey, Vec<ReasonMark>> = BTreeMap::new();
        for span in &self.state.spans {
            let open_at = span.start_ns <= from && span.end_ns.is_none_or(|e| e > from);
            let Some(ac) = ac_of(&span.asset_class) else {
                continue;
            };
            if !open_at {
                continue;
            }
            for date in dates_in(from, now)? {
                let (d0, d1) = day_range(date)?;
                for ds in expected_datasets(ac) {
                    targets
                        .entry(PartKey {
                            date,
                            ds: PartKey::ds_index(ds),
                            asset_class: ac,
                            venue: span.venue.clone(),
                        })
                        .or_default()
                        .push(ReasonMark {
                            instrument_key: None,
                            start_ns: from.max(d0),
                            end_ns: now.min(d1),
                            reason: GapReason::CollectorOff,
                            detail: DETAIL_COLLECTOR_OFF.into(),
                        });
                }
            }
        }
        for (pk, marks) in targets {
            match self.parts.get(&pk) {
                Some(PState::Sealed | PState::Dropped) => continue,
                Some(PState::Open) | None => {}
            }
            let dir = pk.dir(&self.root)?;
            let path = dir.join("_open.json");
            let mut ledger = self.read_open(&pk, &path)?;
            add_marks(&mut ledger.marks, marks);
            write_atomic(&self.root, &path, &to_bytes(&ledger)?, false)?;
            self.parts.insert(pk, PState::Open);
        }
        Ok(())
    }

    fn read_open(&self, pk: &PartKey, path: &Path) -> Result<OpenLedger, StreamError> {
        match fs::read(path) {
            Ok(b) => from_bytes(&b, &rel_path(&self.root, path)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(pk.open_ledger()),
            Err(e) => Err(e.into()),
        }
    }

    // -----------------------------------------------------------------------------
    // Events (§4.6.2, §4.6.6).

    /// Opens a watch span (A3). A never-recorded venue changes nothing (A6 defensive
    /// guard; `RecorderHandle::watch` already refused it).
    pub(crate) fn watch(&mut self, key: &VenueInstrumentKey, ac: AssetClass) {
        if never_recorded(key.venue.as_str()) {
            return;
        }
        let now = self.now();
        let inst = self
            .insts
            .entry(key.clone())
            .or_insert_with(|| Inst::new(key, ac));
        inst.ensure_span(now, &mut self.state.spans);
    }

    /// Number of ended no-base spans kept for `key` (test evidence that they stay merged).
    #[cfg(test)]
    pub(crate) fn no_base_len(&self, key: &VenueInstrumentKey) -> usize {
        self.insts.get(key).map_or(0, |inst| inst.no_base.len())
    }

    /// Closes a watch span (A3).
    pub(crate) fn unwatch(&mut self, key: &VenueInstrumentKey) {
        let now = self.now();
        if let Some(inst) = self.insts.get_mut(key) {
            inst.close(now, &mut self.state.spans, &mut self.pending);
        }
    }

    /// Where a loss noticed at `t` breaks a chain (A7.1): never before the highest
    /// `received_at_ns` processed, so a stale envelope cannot open a no-base span over
    /// deltas already recorded on the running chain.
    fn loss_at(&self, t: i64) -> i64 {
        self.max_recv.map_or(t, |m| m.max(t))
    }

    /// Marks the drops counted up to `dropped` (§4.6.6): `dropped_events` read before
    /// the envelope was queued (`ingest`), or at a flush claim.
    fn note_drops(&mut self, until: i64, dropped: u64) {
        if dropped > self.seen_dropped {
            let k = dropped - self.seen_dropped;
            self.seen_dropped = dropped;
            let from = self.last_recv.unwrap_or(self.window_lo);
            if until > from {
                self.pending.push((
                    ReasonMark {
                        instrument_key: None,
                        start_ns: from,
                        end_ns: until,
                        reason: GapReason::RecorderDropped,
                        detail: format!("{k} events dropped"),
                    },
                    None,
                ));
            }
        }
    }

    /// A7.1 (i): the first envelope queued after a drop breaks every running chain, at
    /// the start of the `recorder_dropped` mark (the last processed `received_at_ns`;
    /// after an out-of-order envelope, the highest one processed).
    /// The envelopes queued before the drop were processed first, so a snapshot among
    /// them cannot restart a chain on a pre-loss base.
    fn break_on_drops(&mut self, dropped: u64) {
        if dropped > self.broken_dropped {
            self.broken_dropped = dropped;
            let at = self.loss_at(self.last_recv.unwrap_or(self.window_lo));
            let broken = self
                .insts
                .values_mut()
                .map(|inst| u64::from(inst.break_chain(at)))
                .sum();
            note_breaks(&self.shared, broken);
        }
    }

    /// Records one envelope of a `PERP`/`PM` topic. `dropped` is `dropped_events` read
    /// just before the envelope was queued: a value above the last one seen means the
    /// envelope was queued after a drop (A7.1 (i)).
    ///
    /// A Kalshi envelope returns before any state change (A6 defensive guard): no
    /// instrument, span, evidence, mark or row. It returns `Ok`, because an error here
    /// stops the writer for every other venue.
    pub(crate) fn ingest(
        &mut self,
        env: MarketTickEnvelope,
        dropped: u64,
    ) -> Result<(), StreamError> {
        if refused_envelope(&env) {
            tracing::debug!("recorder refused an envelope of a never-recorded venue");
            return Ok(());
        }
        let Some((key, ac)) = recordable(&env.topic) else {
            return Ok(());
        };
        let mut recv = env.received_at_ns;
        self.note_drops(recv, dropped);
        self.break_on_drops(dropped);
        self.last_recv = Some(recv);
        self.max_recv = Some(self.loss_at(recv));
        if !self.insts.contains_key(key) {
            self.insts.insert(key.clone(), Inst::new(key, ac));
        }
        let Some(inst) = self.insts.get_mut(key) else {
            return Ok(());
        };
        // `snapshot_id` is the snapshot's `received_at_ns`, and replay groups snapshot
        // rows by it: a snapshot stamped at or before the previous one of the instrument
        // would merge into it. It is recorded one nanosecond after its predecessor, so it
        // replaces that book on replay instead of merging with it.
        if matches!(env.payload, MarketTickPayload::BookSnapshot(_)) {
            if let Some(prev) = inst.last_snapshot_id.and_then(|id| i64::try_from(id).ok()) {
                if recv <= prev {
                    tracing::debug!(
                        received_at_ns = recv,
                        previous_snapshot_id = prev,
                        "snapshot stamp not after the previous one; recorded 1 ns later"
                    );
                    recv = prev.saturating_add(1);
                }
            }
        }
        let live = env.freshness == FreshnessBadge::Live;
        let dataset = match &env.payload {
            MarketTickPayload::Status(s) => {
                match s.state {
                    StreamState::Closed => {
                        inst.close(recv, &mut self.state.spans, &mut self.pending);
                    }
                    StreamState::Live => {
                        inst.ensure_span(recv, &mut self.state.spans);
                        if live {
                            inst.evidence(recv, &mut self.pending);
                        }
                    }
                    StreamState::Stale | StreamState::Resyncing => {
                        inst.ensure_span(recv, &mut self.state.spans);
                        inst.cut(recv);
                        if inst.source_err.is_none() {
                            let detail = if s.state == StreamState::Stale {
                                format!("stale silent_for_ms={}", s.silent_for_ms)
                            } else {
                                DETAIL_RESYNCING.to_owned()
                            };
                            inst.source_err = Some((recv, detail));
                        }
                    }
                }
                return Ok(());
            }
            MarketTickPayload::BookSnapshot(_) => StreamDataset::BookSnapshots,
            MarketTickPayload::BookDelta(_) => StreamDataset::BookDeltas,
            MarketTickPayload::Trade(_) => StreamDataset::Trades,
            MarketTickPayload::PerpStats(_) => StreamDataset::PerpStats,
            _ => return Ok(()),
        };
        inst.ensure_span(recv, &mut self.state.spans);
        if live {
            inst.evidence(recv, &mut self.pending);
        }
        if dataset == StreamDataset::BookDeltas && inst.snapshot_id.is_none() {
            self.skipped_deltas += 1;
            tracing::debug!(
                skipped_deltas = self.skipped_deltas,
                "delta without a recorded base snapshot skipped"
            );
            return Ok(());
        }
        // An empty snapshot is one marker row (A7.3).
        let n_rows = match &env.payload {
            MarketTickPayload::BookSnapshot(s) => (s.bids.len() + s.asks.len()).max(1) as u64,
            _ => 1,
        };
        // A7.1 (ii) and (iii): a discarded book row breaks its own instrument's chain.
        let book = matches!(
            dataset,
            StreamDataset::BookSnapshots | StreamDataset::BookDeltas
        );
        // A7.1: a stale discarded row breaks the chain where it is processed, not at its
        // own `received_at_ns`.
        let lost_at = self.max_recv.unwrap_or(recv);
        if self.shared.over_budget.load(Ordering::Relaxed) {
            add(&self.shared.budget_discarded, n_rows);
            if book && inst.break_chain(lost_at) {
                note_breaks(&self.shared, 1);
            }
            return Ok(());
        }
        let date = utc_date(recv)?;
        let pk = PartKey {
            date,
            ds: PartKey::ds_index(dataset),
            asset_class: ac,
            venue: env.source_provider.as_str().to_owned(),
        };
        match self.parts.get(&pk) {
            Some(PState::Dropped) => {
                add(&self.shared.late_discarded, n_rows);
                if book && inst.break_chain(lost_at) {
                    note_breaks(&self.shared, 1);
                }
                return Ok(());
            }
            Some(PState::Sealed) => add(&self.shared.late_rows, n_rows),
            Some(PState::Open) | None => {}
        }
        let k = Arc::clone(&inst.key);
        let rows: Vec<Row> = match env.payload {
            MarketTickPayload::BookSnapshot(s) => {
                let id = u64::try_from(recv).unwrap_or(0);
                inst.snapshot_id = Some(id);
                inst.last_snapshot_id = Some(id);
                if inst.first_snapshot.is_none() {
                    inst.first_snapshot = Some(recv);
                }
                // Starts the chain, or restarts it after a break: the no-base span ends.
                inst.end_no_base(recv, &mut self.pending);
                let side = |side: u8, levels: &[sentinel_core::BookLevel]| {
                    levels
                        .iter()
                        .enumerate()
                        .map(|(i, l)| Row::Snap {
                            key: Arc::clone(&k),
                            ts: s.timestamp_ns,
                            recv,
                            snapshot_id: id,
                            seq: s.sequence,
                            side,
                            level: u16::try_from(i).unwrap_or(u16::MAX),
                            price: l.price,
                            size: l.size,
                        })
                        .collect::<Vec<_>>()
                };
                let mut rows = side(0, &s.bids);
                rows.extend(side(1, &s.asks));
                if rows.is_empty() {
                    // A7.3: an empty book is one marker row, so replay sees this snapshot
                    // even when no later delta references it.
                    rows.push(Row::Snap {
                        key: Arc::clone(&k),
                        ts: s.timestamp_ns,
                        recv,
                        snapshot_id: id,
                        seq: s.sequence,
                        side: 0,
                        level: EMPTY_BOOK_LEVEL,
                        price: 0.0,
                        size: 0.0,
                    });
                }
                rows
            }
            MarketTickPayload::BookDelta(d) => vec![Row::Delta {
                key: k,
                ts: d.timestamp_ns,
                recv,
                snapshot_id: inst.snapshot_id.unwrap_or(0),
                seq: d.sequence,
                side: d.side.code(),
                price: d.price,
                size: d.size,
            }],
            MarketTickPayload::Trade(t) => vec![Row::Trade {
                key: k,
                ts: t.timestamp_ns,
                recv,
                price: t.price,
                size: t.size,
                aggressor: aggressor_code(t.aggressor),
                liq: t.is_liquidation,
                trade_id: t.trade_id,
            }],
            MarketTickPayload::PerpStats(p) => vec![Row::Stats {
                key: k,
                ts: p.timestamp_ns,
                recv,
                mark: p.mark_price,
                index: p.index_price,
                oi: p.open_interest_base,
                f_raw: p.funding.as_ref().map(|f| f.raw_rate),
                f_int: p.funding.as_ref().map(|f| f.interval_secs),
                f_8h: p.funding.as_ref().map(|f| f.rate_8h),
                f_apr: p.funding.as_ref().map(|f| f.apr),
                next: p.funding.as_ref().and_then(|f| f.next_funding_ns),
            }],
            _ => return Ok(()),
        };
        // Rotation on a UTC-date change: older dates' buffers are committed.
        if self.newest_date.is_none_or(|d| date > d) {
            self.newest_date = Some(date);
            let older: Vec<PartKey> = self
                .buffers
                .keys()
                .filter(|p| p.date < date)
                .cloned()
                .collect();
            if !older.is_empty() {
                self.commit(older, None)?;
            }
        }
        for row in rows {
            self.push(&pk, row)?;
        }
        Ok(())
    }

    fn push(&mut self, pk: &PartKey, row: Row) -> Result<(), StreamError> {
        let b = row.bytes();
        if self.buffered_bytes > 0 && self.buffered_bytes + b > self.max_buffered_bytes {
            let all: Vec<PartKey> = self.buffers.keys().cloned().collect();
            self.commit(all, None)?;
        }
        let buf = self.buffers.entry(pk.clone()).or_default();
        buf.push(row);
        let full = buf.rows.len() >= self.max_rows_per_segment;
        self.buffered_bytes += b;
        self.shared
            .peak_buffered
            .fetch_max(self.buffered_bytes as u64, Ordering::Relaxed);
        if full {
            self.commit(vec![pk.clone()], None)?;
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------
    // Flush tick and commit sequence (§4.6.4).

    /// One flush tick: commit every buffer with a coverage claim up to now, then seal
    /// due partitions and run retention at most every 300 s.
    pub(crate) fn flush_tick(&mut self) -> Result<(), StreamError> {
        let claim = self.now();
        let all: Vec<PartKey> = self.buffers.keys().cloned().collect();
        self.commit(all, Some(claim))?;
        let now = self.now();
        self.seal_due(now)?;
        if now.saturating_sub(self.last_retention_ns) >= RETENTION_EVERY_NS {
            self.retention_pass(now)?;
        }
        self.prune_spans()?;
        Ok(())
    }

    fn segment_metadata(pk: &PartKey, rows: &[Row]) -> Result<Vec<(String, String)>, StreamError> {
        let mut lots: BTreeMap<&str, u64> = BTreeMap::new();
        for r in rows {
            let key = r.key();
            if !lots.contains_key(key) {
                let symbol = key.split_once(':').map_or(key, |(_, s)| s);
                lots.insert(key, LotMultiplier::from_symbol(&pk.venue, symbol));
            }
        }
        let lots = sonic_rs::to_string(&lots)
            .map_err(|_| StreamError::recorder("cannot encode segment metadata"))?;
        Ok(vec![
            ("sentinel.schema_version".into(), "1".into()),
            ("sentinel.venue".into(), pk.venue.clone()),
            ("sentinel.tick_rule".into(), tick_rule_of(&pk.venue).into()),
            ("sentinel.lot_multiplier".into(), lots),
        ])
    }

    /// Commits the buffers of `keys` through the journal. `claim` (flush ticks only)
    /// adds the ledger delta up to that instant; rotations carry an empty delta.
    fn commit(&mut self, keys: Vec<PartKey>, claim: Option<i64>) -> Result<(), StreamError> {
        // 1. Close buffers into synced `.tmp` segments, hashed while written.
        let mut segments = Vec::new();
        let mut tmps = Vec::new();
        for pk in keys {
            let Some(buf) = self.buffers.remove(&pk) else {
                continue;
            };
            self.buffered_bytes = self.buffered_bytes.saturating_sub(buf.bytes);
            let Some(first) = buf.rows.first() else {
                continue;
            };
            let seq = self.state.next_writer_seq;
            self.state.next_writer_seq += 1;
            let name = format!("seg-{:020}-{seq:06}.parquet", first.recv());
            let dir = pk.dir(&self.root)?;
            fs::create_dir_all(&dir)?;
            let tmp = dir.join(format!("{name}.tmp"));
            let props =
                writer_properties(self.zstd_level, Self::segment_metadata(&pk, &buf.rows)?)?;
            let entry = write_segment(&tmp, &name, pk.dataset(), &buf.rows, props)?;
            tmps.push((tmp, dir.join(&name), dir));
            segments.push(JournalSegment {
                partition: pk.rel(),
                segment: entry,
            });
        }
        self.crash_check(CrashPoint::AfterTmpSync)?;
        let deltas = match claim {
            Some(c) => self.claim_deltas(c, &segments)?,
            None if segments.is_empty() => return Ok(()),
            None => Vec::new(),
        };
        // 2. Journal.
        if let Some(c) = claim {
            self.state.alive_until_ns = c;
        }
        let flush_seq = self.state.next_flush_seq;
        self.state.next_flush_seq += 1;
        let journal = Journal {
            format: JOURNAL_FORMAT.into(),
            flush_seq,
            segments,
            deltas,
            state: self.state.clone(),
        };
        let jpath = self
            .control()
            .join("journal")
            .join(format!("{flush_seq:020}.json"));
        write_atomic(&self.root, &jpath, &to_bytes(&journal)?, true)?;
        self.crash_check(CrashPoint::AfterJournal)?;
        // 3. Renames (never over an existing segment).
        for (tmp, fin, dir) in &tmps {
            if fin.exists() {
                return Err(StreamError::Integrity {
                    path: rel_path(&self.root, fin),
                    reason: "rename target already exists",
                });
            }
            rename_retry(tmp, fin)?;
            sync_dir(dir);
        }
        self.crash_check(CrashPoint::AfterRename)?;
        // 4. Apply.
        self.apply(&journal)?;
        self.crash_check(CrashPoint::AfterApply)?;
        // 5. Journal done.
        fs::remove_file(&jpath)?;
        Ok(())
    }

    /// Coverage and marks up to `claim`, per partition (§4.6.6).
    fn claim_deltas(
        &mut self,
        claim: i64,
        segments: &[JournalSegment],
    ) -> Result<Vec<LedgerDelta>, StreamError> {
        self.note_drops(claim, self.shared.dropped_events.load(Ordering::Relaxed));
        let lo = self.window_lo;
        self.window_lo = lo.max(claim);
        type Acc = (Vec<CoverageEntry>, Vec<ReasonMark>);
        let mut acc: BTreeMap<PartKey, Acc> = BTreeMap::new();
        // Every partition a watch span expects over the window exists after this flush.
        for s in &self.state.spans {
            let Some(ac) = ac_of(&s.asset_class) else {
                continue;
            };
            let (a, b) = (s.start_ns.max(lo), s.end_ns.unwrap_or(i64::MAX).min(claim));
            for date in dates_in(a, b)? {
                for ds in expected_datasets(ac) {
                    acc.entry(PartKey {
                        date,
                        ds: PartKey::ds_index(ds),
                        asset_class: ac,
                        venue: s.venue.clone(),
                    })
                    .or_default();
                }
            }
        }
        // Coverage evidence.
        let mut marks: Vec<(ReasonMark, Scope)> = std::mem::take(&mut self.pending);
        for inst in self.insts.values_mut() {
            if let Some((s, detail)) = &inst.source_err {
                marks.push((
                    inst.mark(*s, claim, GapReason::SourceError, detail),
                    inst.scope(),
                ));
            }
            if let Some(s) = inst.no_base_from {
                marks.push((
                    inst.mark(s, claim, GapReason::NoBaseSnapshot, DETAIL_NO_BASE),
                    inst.scope(),
                ));
            }
            let spans = inst.claim(claim);
            if spans.is_empty() {
                continue;
            }
            for ds in expected_datasets(inst.ac) {
                let ds_spans = if ds == StreamDataset::BookDeltas {
                    // Every no-base span is excluded: before the first recorded snapshot,
                    // and from each chain break until the next one (A7.1).
                    match inst.first_snapshot {
                        Some(f) => subtract(&clip(&spans, f, i64::MAX), &inst.no_base_spans()),
                        None => continue,
                    }
                } else {
                    spans.clone()
                };
                for (s, e) in ds_spans {
                    for date in dates_in(s, e)? {
                        let (d0, d1) = day_range(date)?;
                        acc.entry(PartKey {
                            date,
                            ds: PartKey::ds_index(ds),
                            asset_class: inst.ac,
                            venue: inst.venue.clone(),
                        })
                        .or_default()
                        .0
                        .push(CoverageEntry {
                            instrument_key: inst.key.to_string(),
                            start_ns: s.max(d0),
                            end_ns: e.min(d1),
                        });
                    }
                }
            }
        }
        if let Some(s) = self.over_budget_since {
            marks.push((
                ReasonMark {
                    instrument_key: None,
                    start_ns: s,
                    end_ns: claim,
                    reason: GapReason::OverBudget,
                    detail: DETAIL_OVER_BUDGET.into(),
                },
                None,
            ));
        }
        for (mark, scope) in marks {
            self.distribute(mark, scope, &mut acc)?;
        }
        let with_rows: BTreeSet<&str> = segments.iter().map(|s| s.partition.as_str()).collect();
        let mut out = Vec::new();
        for (pk, (coverage, new_marks)) in acc {
            let rel = pk.rel();
            let mut marks = Vec::new();
            match self.parts.get(&pk) {
                Some(PState::Dropped) => continue,
                // Late evidence counts only with late rows; sealed gaps never change.
                Some(PState::Sealed) if !with_rows.contains(rel.as_str()) => continue,
                Some(PState::Sealed) => {}
                Some(PState::Open) | None => add_marks(&mut marks, new_marks),
            }
            out.push(LedgerDelta {
                partition: rel,
                coverage: merge_coverage(coverage),
                marks,
            });
        }
        Ok(out)
    }

    /// Spreads one mark over the partitions it concerns, clipped to each day.
    fn distribute(
        &self,
        mark: ReasonMark,
        scope: Scope,
        acc: &mut BTreeMap<PartKey, (Vec<CoverageEntry>, Vec<ReasonMark>)>,
    ) -> Result<(), StreamError> {
        let mut targets: Vec<(AssetClass, String, i64, i64)> = Vec::new();
        match scope {
            Some((ac, venue)) => targets.push((ac, venue, mark.start_ns, mark.end_ns)),
            None => {
                for s in &self.state.spans {
                    let Some(ac) = ac_of(&s.asset_class) else {
                        continue;
                    };
                    let (a, b) = (
                        mark.start_ns.max(s.start_ns),
                        mark.end_ns.min(s.end_ns.unwrap_or(i64::MAX)),
                    );
                    if b > a {
                        targets.push((ac, s.venue.clone(), a, b));
                    }
                }
            }
        }
        for (ac, venue, a, b) in targets {
            for date in dates_in(a, b)? {
                let (d0, d1) = day_range(date)?;
                for ds in expected_datasets(ac) {
                    if mark.reason == GapReason::NoBaseSnapshot && ds != StreamDataset::BookDeltas {
                        continue;
                    }
                    let mut m = mark.clone();
                    m.detail = bounded_detail(m.detail);
                    m.start_ns = mark.start_ns.max(d0);
                    m.end_ns = mark.end_ns.min(d1);
                    if m.end_ns <= m.start_ns {
                        continue;
                    }
                    acc.entry(PartKey {
                        date,
                        ds: PartKey::ds_index(ds),
                        asset_class: ac,
                        venue: venue.clone(),
                    })
                    .or_default()
                    .1
                    .push(m);
                }
            }
        }
        Ok(())
    }

    fn count_added(&self, added: &[SegmentEntry]) {
        for s in added {
            add(&self.shared.rows_written, s.rows);
            add(&self.shared.segments_committed, 1);
            add(&self.shared.bytes_on_disk, s.bytes);
        }
    }

    /// Step 4, idempotent (set union; a version that already lists the segments is not
    /// rewritten). Also used by recovery.
    fn apply(&mut self, j: &Journal) -> Result<(), StreamError> {
        let now = self.now();
        let mut rels: BTreeSet<&str> = j.segments.iter().map(|s| s.partition.as_str()).collect();
        rels.extend(j.deltas.iter().map(|d| d.partition.as_str()));
        for rel in rels {
            let pk = PartKey::parse_rel(rel).ok_or_else(|| StreamError::Integrity {
                path: rel.to_owned(),
                reason: "malformed partition path",
            })?;
            let dir = pk.dir(&self.root)?;
            let (d0, d1) = day_range(pk.date)?;
            let new: Vec<&SegmentEntry> = j
                .segments
                .iter()
                .filter(|s| s.partition == rel)
                .map(|s| &s.segment)
                .collect();
            let delta = j.deltas.iter().find(|d| d.partition == rel);
            let day_cov = |cov: &mut Vec<CoverageEntry>| {
                if let Some(d) = delta {
                    cov.extend(d.coverage.iter().filter_map(|c| {
                        let (s, e) = (c.start_ns.max(d0), c.end_ns.min(d1));
                        (e > s).then(|| CoverageEntry {
                            instrument_key: c.instrument_key.clone(),
                            start_ns: s,
                            end_ns: e,
                        })
                    }));
                }
            };
            if dir.join("_dropped.json").exists() {
                for s in &new {
                    if remove_if_exists(&dir.join(&s.name))? {
                        add(&self.shared.late_discarded, s.rows);
                    }
                }
                self.parts.insert(pk, PState::Dropped);
                continue;
            }
            if let Some((m, bytes)) = read_highest_manifest(&dir)? {
                self.parts.insert(pk.clone(), PState::Sealed);
                let added: Vec<SegmentEntry> = new
                    .iter()
                    .filter(|s| !m.segments.iter().any(|x| x.name == s.name))
                    .map(|s| (*s).clone())
                    .collect();
                if added.is_empty() {
                    continue;
                }
                let mut coverage = m.coverage.clone();
                day_cov(&mut coverage);
                let coverage = merge_coverage(coverage);
                let gaps = m
                    .gaps
                    .iter()
                    .cloned()
                    .map(|mut g| {
                        if g.filled_at_ns.is_none()
                            && covers(
                                &merge(spans_of(&coverage, &g.instrument_key)),
                                g.start_ns,
                                g.end_ns,
                            )
                        {
                            g.filled_at_ns = Some(now);
                        }
                        g
                    })
                    .collect();
                let mut segments = m.segments.clone();
                segments.extend(added.iter().cloned());
                segments.sort_by(|a, b| a.name.cmp(&b.name));
                let next = PartitionManifest {
                    format: MANIFEST_FORMAT.into(),
                    format_version: 1,
                    dataset: m.dataset.clone(),
                    asset_class: m.asset_class.clone(),
                    venue: m.venue.clone(),
                    date: m.date.clone(),
                    version: m.version + 1,
                    sealed_at_ns: now,
                    supersedes: Some(Supersedes {
                        version: m.version,
                        sha256: sha256_hex(&bytes),
                    }),
                    rows: segments.iter().map(|s| s.rows).sum(),
                    bytes: segments.iter().map(|s| s.bytes).sum(),
                    segments,
                    coverage,
                    gaps,
                };
                write_atomic(
                    &self.root,
                    &dir.join(manifest_name(next.version)),
                    &to_bytes(&next)?,
                    true,
                )?;
                add(&self.shared.versions_created, 1);
                self.count_added(&added);
                continue;
            }
            let path = dir.join("_open.json");
            let existed = path.exists();
            let mut ledger = self.read_open(&pk, &path)?;
            let before = ledger.clone();
            let added: Vec<SegmentEntry> = new
                .iter()
                .filter(|s| !ledger.segments.iter().any(|x| x.name == s.name))
                .map(|s| (*s).clone())
                .collect();
            ledger.segments.extend(added.iter().cloned());
            ledger.segments.sort_by(|a, b| a.name.cmp(&b.name));
            let mut coverage = std::mem::take(&mut ledger.coverage);
            day_cov(&mut coverage);
            ledger.coverage = merge_coverage(coverage);
            if let Some(d) = delta {
                add_marks(
                    &mut ledger.marks,
                    d.marks.iter().filter_map(|m| {
                        let mut m = m.clone();
                        m.start_ns = m.start_ns.max(d0);
                        m.end_ns = m.end_ns.min(d1);
                        (m.end_ns > m.start_ns).then_some(m)
                    }),
                );
            }
            if !existed || ledger != before {
                write_atomic(&self.root, &path, &to_bytes(&ledger)?, false)?;
            }
            self.parts.insert(pk, PState::Open);
            self.count_added(&added);
        }
        let state_path = self.control().join("state.json");
        write_atomic(&self.root, &state_path, &to_bytes(&j.state)?, false)
    }

    // -----------------------------------------------------------------------------
    // Sealing (§4.6.5).

    fn seal_due(&mut self, now: i64) -> Result<(), StreamError> {
        let due: Vec<PartKey> = self
            .parts
            .iter()
            .filter(|(_, s)| **s == PState::Open)
            .map(|(pk, _)| pk.clone())
            .collect();
        for pk in due {
            let (_, d1) = day_range(pk.date)?;
            if now < d1.saturating_add(self.seal_grace_ns) {
                continue;
            }
            let dir = pk.dir(&self.root)?;
            let open_path = dir.join("_open.json");
            let ledger = self.read_open(&pk, &open_path)?;
            let expected = expected_spans(&pk, &self.state.spans)?;
            let gaps = super::ledger::compute_gaps(&expected, &ledger.coverage, &ledger.marks, now);
            let mut segments = ledger.segments;
            segments.sort_by(|a, b| a.name.cmp(&b.name));
            let manifest = PartitionManifest {
                format: MANIFEST_FORMAT.into(),
                format_version: 1,
                dataset: ledger.dataset,
                asset_class: ledger.asset_class,
                venue: ledger.venue,
                date: ledger.date,
                version: 1,
                sealed_at_ns: now,
                supersedes: None,
                rows: segments.iter().map(|s| s.rows).sum(),
                bytes: segments.iter().map(|s| s.bytes).sum(),
                segments,
                coverage: ledger.coverage,
                gaps,
            };
            let n_gaps = manifest.gaps.len() as u64;
            write_atomic(
                &self.root,
                &dir.join(manifest_name(1)),
                &to_bytes(&manifest)?,
                true,
            )?;
            self.crash_check(CrashPoint::AfterManifest)?;
            remove_if_exists(&open_path)?;
            self.parts.insert(pk, PState::Sealed);
            add(&self.shared.partitions_sealed, 1);
            add(&self.shared.gaps_recorded, n_gaps);
        }
        Ok(())
    }

    /// Prunes closed spans that end before the start of every open partition.
    fn prune_spans(&mut self) -> Result<(), StreamError> {
        let mut min_open: Option<i64> = None;
        for (pk, s) in &self.parts {
            if *s == PState::Open {
                let start = day_start(pk.date)?;
                min_open = Some(min_open.map_or(start, |m| m.min(start)));
            }
        }
        self.state
            .spans
            .retain(|s| s.end_ns.is_none_or(|e| min_open.is_some_and(|m| e >= m)));
        for inst in self.insts.values_mut() {
            inst.no_base
                .retain(|&(_, e)| min_open.is_some_and(|m| e >= m));
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------
    // Retention and the disk budget (§4.6.7).

    fn keep_days(&self, ds: StreamDataset) -> Option<u32> {
        match ds {
            StreamDataset::BookDeltas => self.retention.book_deltas,
            StreamDataset::BookSnapshots => self.retention.book_snapshots,
            StreamDataset::Trades => self.retention.trades,
            StreamDataset::PerpStats => self.retention.perp_stats,
        }
    }

    fn retention_pass(&mut self, now: i64) -> Result<(), StreamError> {
        self.last_retention_ns = now;
        let today = utc_date(now)?;
        let sealed: Vec<PartKey> = self
            .parts
            .iter()
            .filter(|(_, s)| **s == PState::Sealed)
            .map(|(pk, _)| pk.clone())
            .collect();
        for pk in &sealed {
            let Some(keep) = self.keep_days(pk.dataset()) else {
                continue;
            };
            let cutoff = today
                .checked_sub(jiff::Span::new().days(i64::from(keep)))
                .map_err(|_| StreamError::recorder("retention cutoff out of range"))?;
            if pk.date < cutoff {
                self.drop_partition(pk, "age", now)?;
            }
        }
        let budget = self.disk_budget_bytes;
        if self.shared.bytes_on_disk.load(Ordering::Relaxed) > budget {
            let target = ninety_percent(budget);
            let rank = |ds: StreamDataset| match ds {
                StreamDataset::BookDeltas => Some(0),
                StreamDataset::BookSnapshots => Some(1),
                StreamDataset::PerpStats => Some(2),
                StreamDataset::Trades => None,
            };
            let mut candidates: Vec<(jiff::civil::Date, u8, &'static str, String, PartKey)> = self
                .parts
                .iter()
                .filter(|(_, s)| **s == PState::Sealed)
                .filter_map(|(pk, _)| {
                    Some((
                        pk.date,
                        rank(pk.dataset())?,
                        pk.asset_class.code(),
                        pk.venue.clone(),
                        pk.clone(),
                    ))
                })
                .collect();
            candidates.sort();
            for (.., pk) in candidates {
                if self.shared.bytes_on_disk.load(Ordering::Relaxed) <= target {
                    break;
                }
                self.drop_partition(&pk, "budget", now)?;
            }
        }
        let bytes = self.shared.bytes_on_disk.load(Ordering::Relaxed);
        let paused = self.shared.over_budget.load(Ordering::Relaxed);
        if !paused && bytes > budget {
            self.shared.over_budget.store(true, Ordering::Relaxed);
            self.over_budget_since = Some(now);
            tracing::warn!(
                bytes_on_disk = bytes,
                budget,
                "recorder over its disk budget: recording paused"
            );
        } else if paused && bytes <= ninety_percent(budget) {
            self.shared.over_budget.store(false, Ordering::Relaxed);
            if let Some(s) = self.over_budget_since.take() {
                self.pending.push((
                    ReasonMark {
                        instrument_key: None,
                        start_ns: s,
                        end_ns: now,
                        reason: GapReason::OverBudget,
                        detail: DETAIL_OVER_BUDGET.into(),
                    },
                    None,
                ));
            }
            tracing::warn!(
                bytes_on_disk = bytes,
                budget,
                "recorder back under its disk budget: recording resumed"
            );
        }
        Ok(())
    }

    fn drop_partition(&mut self, pk: &PartKey, reason: &str, now: i64) -> Result<(), StreamError> {
        let dir = pk.dir(&self.root)?;
        let Some((m, _)) = read_highest_manifest(&dir)? else {
            return Ok(());
        };
        let tomb = DroppedTombstone {
            format: DROPPED_FORMAT.into(),
            format_version: 1,
            dataset: m.dataset.clone(),
            asset_class: m.asset_class.clone(),
            venue: m.venue.clone(),
            date: m.date.clone(),
            dropped_at_ns: now,
            reason: reason.to_owned(),
            version: m.version,
            rows: m.rows,
            bytes: m.bytes,
        };
        write_atomic(
            &self.root,
            &dir.join("_dropped.json"),
            &to_bytes(&tomb)?,
            true,
        )?;
        self.crash_check(CrashPoint::AfterTombstone)?;
        for s in &m.segments {
            remove_if_exists(&dir.join(&s.name))?;
        }
        let _ = self
            .shared
            .bytes_on_disk
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |b| {
                Some(b.saturating_sub(m.bytes))
            });
        self.parts.insert(pk.clone(), PState::Dropped);
        Ok(())
    }
}

#[cfg(test)]
mod inst_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn claim_trims_the_live_run_and_late_evidence_still_widens_it() {
        let key: VenueInstrumentKey = "binance:BTCUSDT".parse().unwrap();
        let mut inst = Inst::new(&key, AssetClass::ALL[0]);
        let mut pending = Vec::new();
        let s = 1_000 * EVIDENCE_NS;
        let mut t = s;
        while t <= s + 100 * EVIDENCE_NS {
            inst.evidence(t, &mut pending);
            t += EVIDENCE_NS / 3;
        }
        let claim = s + 50 * EVIDENCE_NS;
        assert_eq!(inst.claim(claim), [(s, claim)]);
        // The live run now starts at the claim: the next flush only re-claims the new
        // window, and the ledger already holds the part before it.
        let (start, end) = inst.run.unwrap();
        assert_eq!(start, claim);
        assert!(end > claim);
        let next = claim + 10 * EVIDENCE_NS;
        assert_eq!(inst.claim(next), [(claim, next)]);
        // Out-of-order evidence before the claim still widens the run backwards.
        inst.evidence(next - EVIDENCE_NS / 2, &mut pending);
        assert_eq!(inst.run.unwrap().0, next - EVIDENCE_NS / 2);
        assert_eq!(
            inst.claim(next + EVIDENCE_NS),
            [(next - EVIDENCE_NS / 2, next + EVIDENCE_NS)]
        );
        // A run that ended before the claim leaves only an empty remainder behind.
        let mut ended = Inst::new(&key, AssetClass::ALL[0]);
        ended.evidence(s, &mut pending);
        let late = s + 10 * EVIDENCE_NS;
        assert_eq!(ended.claim(late), [(s, s + EVIDENCE_NS)]);
        assert!(ended.claim(late + EVIDENCE_NS).is_empty());
        assert!(pending.is_empty());
    }
}
