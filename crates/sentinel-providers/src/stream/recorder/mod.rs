//! Local microstructure and prediction-market recorder (SPEC-0007 §4.6).
//!
//! Recordable envelopes (`PERP`/`PM` topics) are teed by [`RecordingPublisher`] into a
//! bounded channel. One writer task owns every file and does all I/O inside
//! `tokio::task::spawn_blocking` with `std::fs` and `parquet::arrow::ArrowWriter` (ZSTD).
//! It writes only the `stream_*` datasets and its `_stream_recorder/` control directory
//! under `parquet_root` (Rule S1: no `sentinel-storage` import).
//!
//! Durability (A3): segments are hashed while written and committed through a journal
//! (intent → rename → ledger), so a crash at any step recovers on the next
//! [`RecorderHandle::spawn`]. Partitions are sealed with SHA-256 manifests, late rows
//! create new versions instead of rewrites, a coverage and gap ledger records why data
//! is missing, and a disk byte budget bounds the store.
//!
//! Venue `kalshi` is never recorded (A6; owner decision #45, SPEC-0036 A1): every entry
//! point refuses it, and no Kalshi segment, ledger entry or file is ever written.

mod ledger;
pub mod rollup;
mod segment;
mod writer;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sentinel_core::{CoreError, DataHubPublisher, DataHubTopic, MarketTickEnvelope};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

pub use ledger::{
    CoverageEntry, DroppedTombstone, GapEntry, GapReason, OpenLedger, PartitionManifest,
    ReasonMark, SegmentEntry, Supersedes, GAP_TOLERANCE_NS,
};
pub use rollup::{bars_from_trades, rollup_bars, TradeBar, BASE_BAR_SECS};
pub use segment::{
    partition_segments, reconstruct_book_from_segments, trade_bars_from_segments, verify_partition,
};

use crate::official::clock::{system_clock, Clock};
use crate::stream::error::StreamError;
use writer::{recordable, refuse_venue, refused_envelope, Shared, Writer};

/// The [`StreamError::Recorder`] message of every refusal of venue `kalshi` (SPEC-0007
/// A6; owner decision #45, SPEC-0036 A1). Match it with
/// `StreamError::Recorder(m) if m.starts_with(KALSHI_NEVER_RECORDED)`: a refusal in
/// recovery appends `": pending journal <path relative to parquet_root>"`. It carries
/// no Kalshi value.
pub const KALSHI_NEVER_RECORDED: &str = "venue kalshi is never recorded (owner decision #45)";

/// Keep-days per dataset; `None` = never age-dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// Default `Some(7)`.
    pub book_deltas: Option<u32>,
    /// Default `Some(30)`.
    pub book_snapshots: Option<u32>,
    /// Default `None`.
    pub trades: Option<u32>,
    /// Default `None`.
    pub perp_stats: Option<u32>,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            book_deltas: Some(7),
            book_snapshots: Some(30),
            trades: None,
            perp_stats: None,
        }
    }
}

/// Recorder configuration.
#[derive(Debug, Clone)]
pub struct RecorderConfig {
    /// `= StorageConfig::parquet_root`, injected by the composition root.
    pub parquet_root: PathBuf,
    /// Seal, liveness and retention time (A3).
    pub clock: Arc<dyn Clock>,
    /// Default 16 384.
    pub channel_capacity: usize,
    /// Default 32 MiB: hard RAM ceiling of the row buffers.
    pub max_buffered_bytes: usize,
    /// Default 250 000.
    pub max_rows_per_segment: usize,
    /// Default 60 s; also the flush-tick period.
    pub max_segment_age: Duration,
    /// Default 3.
    pub zstd_level: i32,
    /// Default 10 min.
    pub seal_grace: Duration,
    /// Default 8 GiB; `0` is rejected.
    pub disk_budget_bytes: u64,
    /// Default [`RetentionPolicy::default`].
    pub retention: RetentionPolicy,
}

impl RecorderConfig {
    /// Every default, with the system clock.
    #[must_use]
    pub fn new(parquet_root: PathBuf) -> Self {
        Self {
            parquet_root,
            clock: system_clock(),
            channel_capacity: 16_384,
            max_buffered_bytes: 32 * 1024 * 1024,
            max_rows_per_segment: 250_000,
            max_segment_age: Duration::from_secs(60),
            zstd_level: 3,
            seal_grace: Duration::from_secs(600),
            disk_budget_bytes: 8 * 1024 * 1024 * 1024,
            retention: RetentionPolicy::default(),
        }
    }

    fn validate(&self) -> Result<(), StreamError> {
        if self.disk_budget_bytes == 0 {
            return Err(StreamError::recorder("disk_budget_bytes must be positive"));
        }
        if self.channel_capacity == 0
            || self.max_buffered_bytes == 0
            || self.max_rows_per_segment == 0
            || self.max_segment_age.is_zero()
        {
            return Err(StreamError::recorder(
                "channel capacity, buffer bytes, rows per segment and segment age must be positive",
            ));
        }
        parquet::basic::ZstdLevel::try_new(self.zstd_level)
            .map_err(|_| StreamError::recorder("invalid zstd level"))?;
        Ok(())
    }
}

/// What recovery did before the first event (§4.6.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Journals replayed and deleted.
    pub journals_replayed: u64,
    /// `.tmp` segments renamed after a hash match.
    pub segments_completed: u64,
    /// Journaled segments missing or corrupt.
    pub segments_abandoned: u64,
    /// `*.tmp` files deleted.
    pub tmp_removed: u64,
    /// `_open.json` files deleted next to a manifest.
    pub open_ledgers_removed: u64,
    /// Segments deleted in dropped partitions.
    pub dropped_files_removed: u64,
    /// Segments listed in no ledger (counted, never read or deleted).
    pub unreferenced_ignored: u64,
}

/// Lock-free recorder counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecorderStats {
    /// Rows committed in segments.
    pub rows_written: u64,
    /// Segments committed.
    pub segments_committed: u64,
    /// Envelopes lost on a full channel.
    pub dropped_events: u64,
    /// Partitions sealed (version 1).
    pub partitions_sealed: u64,
    /// Later versions written by late corrections.
    pub versions_created: u64,
    /// Rows recorded into sealed partitions.
    pub late_rows: u64,
    /// Rows discarded for dropped partitions.
    pub late_discarded: u64,
    /// Gaps written by seals.
    pub gaps_recorded: u64,
    /// Rows discarded while over budget.
    pub budget_discarded: u64,
    /// Σ segment bytes of non-dropped partitions.
    pub bytes_on_disk: u64,
    /// Recording paused by the disk budget.
    pub over_budget: bool,
    /// Recovery run by `spawn`.
    pub recovery: RecoveryReport,
    /// Book chains broken by a recorder loss (A7.1): one per instrument with a running
    /// chain when the recorder loses one of its book rows (a channel drop breaks every
    /// such instrument; a book row discarded over budget or for a dropped partition
    /// breaks its own). The instrument's deltas are then skipped until its next
    /// recorded snapshot.
    pub chain_breaks: u64,
}

enum Cmd {
    /// An envelope and `dropped_events` read just before it was queued (A7.1 (i)).
    Event(MarketTickEnvelope, u64),
    Watch(DataHubTopic, oneshot::Sender<()>),
    Unwatch(DataHubTopic, oneshot::Sender<()>),
    Flush(oneshot::Sender<Result<(), StreamError>>),
    Shutdown(oneshot::Sender<Result<(), StreamError>>),
    #[cfg(test)]
    Crash(writer::CrashPoint, oneshot::Sender<()>),
}

/// Commands drained per writer wake-up.
const BATCH: usize = 512;

/// Handle to the recorder's writer task.
#[derive(Debug)]
pub struct RecorderHandle {
    tx: mpsc::Sender<Cmd>,
    join: JoinHandle<()>,
    shared: Arc<Shared>,
    recovery: RecoveryReport,
}

impl RecorderHandle {
    /// Takes the root lock and runs recovery (§4.6.4) before the first event is accepted.
    pub async fn spawn(cfg: RecorderConfig) -> Result<Self, StreamError> {
        cfg.validate()?;
        let shared = Arc::new(Shared::default());
        let period = cfg.max_segment_age;
        let capacity = cfg.channel_capacity;
        let opened = {
            let shared = Arc::clone(&shared);
            tokio::task::spawn_blocking(move || Writer::open(&cfg, shared))
                .await
                .map_err(|_| StreamError::recorder("recovery task failed"))??
        };
        let (writer, recovery) = opened;
        let (tx, rx) = mpsc::channel(capacity);
        let join = tokio::spawn(run(writer, rx, period));
        Ok(Self {
            tx,
            join,
            shared,
            recovery,
        })
    }

    /// Opens a watch span for a `Perp*`/`Prediction*` topic (A3). A Kalshi topic returns
    /// `StreamError::Recorder(KALSHI_NEVER_RECORDED)` and queues nothing (A6).
    pub async fn watch(&self, topic: &DataHubTopic) -> Result<(), StreamError> {
        Self::check(topic)?;
        let (reply, rx) = oneshot::channel();
        self.send(Cmd::Watch(topic.clone(), reply)).await?;
        rx.await.map_err(|_| StreamError::Closed)
    }

    /// Closes the watch span of a `Perp*`/`Prediction*` topic (A3). A Kalshi topic is
    /// refused as in [`Self::watch`] (A6).
    pub async fn unwatch(&self, topic: &DataHubTopic) -> Result<(), StreamError> {
        Self::check(topic)?;
        let (reply, rx) = oneshot::channel();
        self.send(Cmd::Unwatch(topic.clone(), reply)).await?;
        rx.await.map_err(|_| StreamError::Closed)
    }

    /// Runs one flush tick now (§4.6.4).
    pub async fn flush(&self) -> Result<(), StreamError> {
        let (reply, rx) = oneshot::channel();
        self.send(Cmd::Flush(reply)).await?;
        rx.await.map_err(|_| StreamError::Closed)?
    }

    /// Lock-free read of the counters.
    #[must_use]
    pub fn stats(&self) -> RecorderStats {
        let s = &self.shared;
        let get = |c: &AtomicU64| c.load(Ordering::Relaxed);
        RecorderStats {
            rows_written: get(&s.rows_written),
            segments_committed: get(&s.segments_committed),
            dropped_events: get(&s.dropped_events),
            partitions_sealed: get(&s.partitions_sealed),
            versions_created: get(&s.versions_created),
            late_rows: get(&s.late_rows),
            late_discarded: get(&s.late_discarded),
            gaps_recorded: get(&s.gaps_recorded),
            budget_discarded: get(&s.budget_discarded),
            bytes_on_disk: get(&s.bytes_on_disk),
            over_budget: s.over_budget.load(Ordering::Relaxed),
            recovery: self.recovery,
            chain_breaks: get(&s.chain_breaks),
        }
    }

    /// Final flush tick, then stops the writer. Does not seal early and does not close
    /// watch spans (closed-app time becomes `collector_off`).
    pub async fn shutdown(self) -> Result<RecorderStats, StreamError> {
        let (reply, rx) = oneshot::channel();
        self.send(Cmd::Shutdown(reply)).await?;
        let result = rx.await.map_err(|_| StreamError::Closed)?;
        let stats = self.stats();
        drop(self.tx);
        self.join
            .await
            .map_err(|_| StreamError::recorder("writer task failed"))?;
        result.map(|()| stats)
    }

    /// Non-blocking tee of one envelope. A full channel counts a dropped event (the
    /// writer turns it into a `recorder_dropped` mark); never awaits. A Kalshi envelope
    /// is discarded first (A6 defensive guard); that is not a loss and counts nothing.
    ///
    /// The envelope carries `dropped_events` read before it is queued, so the writer
    /// breaks the book chains at the first envelope queued after a drop, never at one
    /// queued before it (A7.1 (i)). A drop by a concurrent producer between the read and
    /// the send is seen at the next envelope.
    pub(crate) fn record(&self, envelope: MarketTickEnvelope) {
        if refused_envelope(&envelope) {
            return;
        }
        let dropped = self.shared.dropped_events.load(Ordering::Relaxed);
        match self.tx.try_send(Cmd::Event(envelope, dropped)) {
            Ok(()) => {}
            Err(_) => self.note_dropped(),
        }
    }

    fn note_dropped(&self) {
        let n = self.shared.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
        if n == 1 || n.is_multiple_of(1_000) {
            tracing::warn!(dropped_events = n, "recorder channel full: event dropped");
        }
    }

    fn check(topic: &DataHubTopic) -> Result<(), StreamError> {
        let Some((key, _)) = recordable(topic) else {
            return Err(StreamError::recorder(
                "only perp and prediction topics are recorded",
            ));
        };
        refuse_venue(key.venue.as_str())
    }

    async fn send(&self, cmd: Cmd) -> Result<(), StreamError> {
        self.tx.send(cmd).await.map_err(|_| StreamError::Closed)
    }

    /// Peak of the row-buffer byte accounting.
    #[cfg(test)]
    pub(crate) fn peak_buffered_bytes(&self) -> u64 {
        self.shared.peak_buffered.load(Ordering::Relaxed)
    }

    /// Simulates `k` drops on a full channel.
    #[cfg(test)]
    pub(crate) fn simulate_drops(&self, k: u64) {
        for _ in 0..k {
            self.note_dropped();
        }
    }

    /// Arms a crash point: the writer stops there, as if the process died.
    #[cfg(test)]
    pub(crate) async fn arm_crash(&self, point: writer::CrashPoint) -> Result<(), StreamError> {
        let (reply, rx) = oneshot::channel();
        self.send(Cmd::Crash(point, reply)).await?;
        rx.await.map_err(|_| StreamError::Closed)
    }

    /// Waits for the writer task to end (after an injected crash).
    #[cfg(test)]
    pub(crate) async fn abandon(self) {
        drop(self.tx);
        let _ = self.join.await;
    }
}

/// Runs `f` on the writer inside `spawn_blocking`; `None` when the task panicked.
async fn blocking<T: Send + 'static>(
    mut w: Writer,
    f: impl FnOnce(&mut Writer) -> T + Send + 'static,
) -> Option<(Writer, T)> {
    tokio::task::spawn_blocking(move || {
        let out = f(&mut w);
        (w, out)
    })
    .await
    .ok()
}

/// Applies a batch of commands; returns `true` when the writer must stop.
fn run_batch(w: &mut Writer, cmds: Vec<Cmd>) -> bool {
    for cmd in cmds {
        match cmd {
            Cmd::Event(env, dropped) => {
                if let Err(err) = w.ingest(env, dropped) {
                    tracing::error!(error = %err, "recorder stopped on a write failure");
                    return true;
                }
            }
            Cmd::Watch(topic, reply) => {
                if let Some((key, ac)) = recordable(&topic) {
                    w.watch(key, ac);
                }
                let _ = reply.send(());
            }
            Cmd::Unwatch(topic, reply) => {
                if let Some((key, _)) = recordable(&topic) {
                    w.unwatch(key);
                }
                let _ = reply.send(());
            }
            Cmd::Flush(reply) => {
                let result = w.flush_tick();
                let failed = result.is_err();
                if let Err(err) = &result {
                    tracing::error!(error = %err, "recorder stopped on a flush failure");
                }
                let _ = reply.send(result);
                if failed {
                    return true;
                }
            }
            Cmd::Shutdown(reply) => {
                let _ = reply.send(w.flush_tick());
                return true;
            }
            #[cfg(test)]
            Cmd::Crash(point, reply) => {
                w.crash = Some(point);
                let _ = reply.send(());
            }
        }
    }
    false
}

async fn run(mut w: Writer, mut rx: mpsc::Receiver<Cmd>, period: Duration) {
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut buf = Vec::with_capacity(BATCH);
    loop {
        tokio::select! {
            n = rx.recv_many(&mut buf, BATCH) => {
                if n == 0 {
                    // Every handle is gone: last flush tick (no early seal).
                    let _ = blocking(w, Writer::flush_tick).await;
                    return;
                }
                let cmds = std::mem::take(&mut buf);
                match blocking(w, move |w| run_batch(w, cmds)).await {
                    Some((next, false)) => w = next,
                    _ => return,
                }
            }
            _ = ticker.tick() => {
                // Ingest what is already queued before claiming coverage up to now():
                // every drained command goes through `run_batch` (a drained `Flush` or
                // `Shutdown` is answered, and `Shutdown` still stops the writer). Bounded
                // by the queue length at the tick, so producers cannot starve the flush.
                // Envelopes stamped but not yet queued remain a residual window.
                let queued = rx.len();
                let mut cmds = Vec::with_capacity(queued);
                while cmds.len() < queued {
                    match rx.try_recv() {
                        Ok(cmd) => cmds.push(cmd),
                        Err(_) => break,
                    }
                }
                let flushed = blocking(w, move |w| {
                    if run_batch(w, cmds) {
                        return None;
                    }
                    Some(w.flush_tick())
                });
                match flushed.await {
                    Some((next, Some(Ok(())))) => w = next,
                    Some((_, Some(Err(err)))) => {
                        tracing::error!(error = %err, "recorder stopped on a flush failure");
                        return;
                    }
                    Some((_, None)) | None => return,
                }
            }
        }
    }
}

/// Tee publisher: forwards every envelope to `inner` and records the recordable ones
/// (one envelope clone per recorded event). Recording never blocks the caller.
///
/// Recording does not depend on the hub's ring: an envelope that passes
/// [`MarketTickEnvelope::validate`] is recorded even when `inner` rejects it (ring
/// overflow, a delta while the hub book waits for a snapshot), and the inner error is
/// still returned. An invalid envelope is never recorded.
///
/// A Kalshi envelope (topic venue or `source_provider` `kalshi`) is never recorded
/// (A6): it is forwarded to `inner` unchanged, for on-demand live display, and is not
/// copied. That is not a loss: `dropped_events` does not move.
///
/// The same holds for the other hub rejections, which are not filtered on the error
/// variant: a non-increasing sequence (`CoreError::InvalidTopic`) is still venue data
/// and is recorded (unreachable from one `Supervisor`, whose topic sequences only
/// grow; duplicate rows are possible only when two producers share one
/// `source_provider`), and a closed hub (`CoreError::Provider("datahub is closed")`)
/// does not stop recording: the recorder keeps what the venue sent until
/// [`RecorderHandle::shutdown`].
#[derive(Debug)]
pub struct RecordingPublisher<P> {
    inner: P,
    recorder: RecorderHandle,
}

impl<P> RecordingPublisher<P> {
    /// Tee over `inner`.
    pub fn new(inner: P, recorder: RecorderHandle) -> Self {
        Self { inner, recorder }
    }

    /// The recorder.
    pub fn recorder(&self) -> &RecorderHandle {
        &self.recorder
    }

    /// Splits the tee back into its parts.
    pub fn into_parts(self) -> (P, RecorderHandle) {
        (self.inner, self.recorder)
    }
}

impl<P: DataHubPublisher + Sync> DataHubPublisher for RecordingPublisher<P> {
    fn publish(
        &self,
        envelope: MarketTickEnvelope,
    ) -> impl std::future::Future<Output = Result<(), CoreError>> + Send {
        let copy = (recordable(&envelope.topic).is_some()
            && !refused_envelope(&envelope)
            && envelope.validate().is_ok())
        .then(|| envelope.clone());
        async move {
            let result = self.inner.publish(envelope).await;
            if let Some(copy) = copy {
                self.recorder.record(copy);
            }
            result
        }
    }
}
