//! Completed US ALFRED per-series watermarks, in `<data_root>/host/macro_watermarks.json`.
//!
//! A series's incremental `since` date is persisted **only after** every year partition of
//! a US `macro_series` job has been written. If a job crashes or hits an I/O error
//! mid-way, the watermark stays at its previous completed value (or `None` on a first
//! sync), so the next run refetches from the last completed point (or full history) and
//! recovers every vintage of the unwritten year partitions with its true ALFRED `known_at`
//! (Rule D3).
//!
//! A corrupt or missing file is treated as "no watermarks" (`None`), which errs towards a
//! safe full refetch (`new_alfred_rows` drops already-stored vintages), never towards data
//! loss. Writes follow the host state-file rules ([`statefile::replace`]: temp file,
//! `sync_all`, atomic rename).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::ingest::statefile;

/// File name under `<data_root>/host/`.
pub const WATERMARKS_FILE: &str = "macro_watermarks.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct WatermarkFile {
    version: u32,
    seq: u64,
    us_series: BTreeMap<String, Date>,
}

#[derive(Debug, Default)]
struct State {
    seq: u64,
    us_series: BTreeMap<String, Date>,
}

/// Durable store of per-series completed US ALFRED watermarks.
#[derive(Debug)]
pub(crate) struct MacroWatermarks {
    dir: PathBuf,
    state: Mutex<State>,
    write: tokio::sync::Mutex<()>,
}

impl MacroWatermarks {
    /// Loads `dir/macro_watermarks.json` and removes any stale `macro_watermarks.json.*.tmp`
    /// left by an interrupted write. Blocking.
    #[must_use]
    pub(crate) fn open_blocking(dir: PathBuf) -> Self {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            let prefix = format!("{WATERMARKS_FILE}.");
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".tmp"))
                {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        let file: WatermarkFile = statefile::read_optional(&dir.join(WATERMARKS_FILE))
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<WatermarkFile>(&bytes).ok())
            .filter(|f| f.version == 1)
            .unwrap_or_default();
        Self {
            dir,
            state: Mutex::new(State {
                seq: file.seq,
                us_series: file.us_series,
            }),
            write: tokio::sync::Mutex::new(()),
        }
    }

    /// Last completed ALFRED `realtime_start` watermark date for `series_id`, or `None`
    /// if no US `macro_series` job has completed all writes for this series.
    #[must_use]
    pub(crate) fn us_series(&self, series_id: &str) -> Option<Date> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .us_series
            .get(series_id)
            .copied()
    }

    /// Persists completed per-series watermarks after every year partition of a job has
    /// been written. In-memory state advances only if the atomic disk write succeeds.
    pub(crate) async fn record_us_series(&self, updates: BTreeMap<String, Date>) {
        if updates.is_empty() {
            return;
        }
        let _writer = self.write.lock().await;
        let (next_seq, next_map, bytes) = {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let mut merged = state.us_series.clone();
            for (series_id, date) in updates {
                merged.insert(series_id, date);
            }
            if merged == state.us_series {
                return;
            }
            let seq = state.seq.saturating_add(1);
            let file = WatermarkFile {
                version: 1,
                seq,
                us_series: merged.clone(),
            };
            let bytes = serde_json::to_vec_pretty(&file);
            (seq, merged, bytes)
        };
        let Ok(bytes) = bytes else {
            tracing::error!("macro watermark serialization failed");
            return;
        };
        let dir = self.dir.clone();
        let result = tokio::task::spawn_blocking(move || {
            statefile::replace(&dir, WATERMARKS_FILE, next_seq, &bytes)
        })
        .await;
        match result {
            Ok(Ok(())) => {
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.seq = next_seq;
                state.us_series = next_map;
            }
            _ => {
                tracing::error!("macro watermark write failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use jiff::civil::date;

    #[tokio::test]
    async fn persists_reloads_and_treats_corrupt_file_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = MacroWatermarks::open_blocking(dir.path().to_path_buf());
        assert_eq!(store.us_series("fred.GDPC1"), None);

        let mut updates = BTreeMap::new();
        updates.insert("fred.GDPC1".to_owned(), date(2026, 9, 25));
        store.record_us_series(updates.clone()).await;
        assert_eq!(store.us_series("fred.GDPC1"), Some(date(2026, 9, 25)));

        // Unchanged write is a no-op (seq does not advance).
        let before = std::fs::read(dir.path().join(WATERMARKS_FILE)).unwrap();
        store.record_us_series(updates).await;
        let after = std::fs::read(dir.path().join(WATERMARKS_FILE)).unwrap();
        assert_eq!(before, after);

        // Reload sees the persisted watermark and cleans stale tmp files.
        let stale = dir.path().join(format!("{WATERMARKS_FILE}.99.tmp"));
        std::fs::write(&stale, b"partial").unwrap();
        let reopened = MacroWatermarks::open_blocking(dir.path().to_path_buf());
        assert_eq!(reopened.us_series("fred.GDPC1"), Some(date(2026, 9, 25)));
        assert!(!stale.exists());

        // Corrupt file degrades to empty (safe full refetch).
        std::fs::write(dir.path().join(WATERMARKS_FILE), b"{not valid json").unwrap();
        let corrupt = MacroWatermarks::open_blocking(dir.path().to_path_buf());
        assert_eq!(corrupt.us_series("fred.GDPC1"), None);
    }
}
