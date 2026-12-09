//! History floors and the brapi `plan_lacks_include_raw` mark (SPEC-0026 §0.5.4,
//! §0.5.5 "History floor"), in `<data_root>/host/history_floor.json`.
//!
//! A corrupt or missing file is "no floors, no marks", which errs towards probing once,
//! never towards blocking. Writes follow the quota-ledger rules (temp file, sync, rename).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use super::statefile;

/// File name.
pub const FLOOR_FILE: &str = "history_floor.json";
/// Lifetime of a `plan_lacks_include_raw` mark.
pub const PLAN_MARK_TTL: SignedDuration = SignedDuration::from_hours(24);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FloorRow {
    figi: String,
    provider: String,
    floor: Date,
    recorded_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PlanMark {
    provider: String,
    set_at: Timestamp,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct FloorFile {
    version: u32,
    seq: u64,
    floors: Vec<FloorRow>,
    brapi_plan_marks: Vec<PlanMark>,
}

#[derive(Debug, Default)]
struct State {
    seq: u64,
    floors: BTreeMap<(String, String), (Date, Timestamp)>,
    plan_mark: Option<Timestamp>,
}

impl State {
    fn file(&self) -> FloorFile {
        FloorFile {
            version: 1,
            seq: self.seq,
            floors: self
                .floors
                .iter()
                .map(|((figi, provider), (floor, recorded_at))| FloorRow {
                    figi: figi.clone(),
                    provider: provider.clone(),
                    floor: *floor,
                    recorded_at: *recorded_at,
                })
                .collect(),
            brapi_plan_marks: self
                .plan_mark
                .map(|set_at| PlanMark {
                    provider: "brapi".to_owned(),
                    set_at,
                })
                .into_iter()
                .collect(),
        }
    }
}

/// The floor store.
#[derive(Debug)]
pub struct FloorStore {
    dir: PathBuf,
    state: Mutex<State>,
    write: tokio::sync::Mutex<()>,
}

impl FloorStore {
    /// Loads `dir/history_floor.json`. Blocking.
    #[must_use]
    pub fn open_blocking(dir: PathBuf) -> Self {
        let file: FloorFile = statefile::read_optional(&dir.join(FLOOR_FILE))
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let state = State {
            seq: file.seq,
            floors: file
                .floors
                .into_iter()
                .map(|row| ((row.figi, row.provider), (row.floor, row.recorded_at)))
                .collect(),
            plan_mark: file
                .brapi_plan_marks
                .into_iter()
                .filter(|m| m.provider == "brapi")
                .map(|m| m.set_at)
                .max(),
        };
        Self {
            dir,
            state: Mutex::new(state),
            write: tokio::sync::Mutex::new(()),
        }
    }

    /// The live floor of `(figi, provider)` at `now` (within `ttl` of being recorded).
    #[must_use]
    pub fn floor(
        &self,
        figi: &str,
        provider: &str,
        now: Timestamp,
        ttl: SignedDuration,
    ) -> Option<Date> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (floor, recorded_at) = *state.floors.get(&(figi.to_owned(), provider.to_owned()))?;
        let expires = recorded_at.checked_add(ttl).ok()?;
        (now < expires).then_some(floor)
    }

    /// Whether brapi's credential is marked `plan_lacks_include_raw` at `now`.
    #[must_use]
    pub fn plan_mark(&self, now: Timestamp) -> bool {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .plan_mark
            .and_then(|set_at| set_at.checked_add(PLAN_MARK_TTL).ok())
            .is_some_and(|until| now < until)
    }

    /// Records a floor.
    pub async fn record_floor(&self, figi: &str, provider: &str, floor: Date, now: Timestamp) {
        self.update(|state| {
            state
                .floors
                .insert((figi.to_owned(), provider.to_owned()), (floor, now));
        })
        .await;
    }

    /// Sets or clears the brapi plan mark.
    pub async fn set_plan_mark(&self, at: Option<Timestamp>) {
        self.update(|state| state.plan_mark = at).await;
    }

    async fn update(&self, change: impl FnOnce(&mut State)) {
        let _writer = self.write.lock().await;
        let (seq, bytes) = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            change(&mut state);
            state.seq = state.seq.saturating_add(1);
            (state.seq, serde_json::to_vec_pretty(&state.file()))
        };
        let Ok(bytes) = bytes else { return };
        let dir = self.dir.clone();
        let result =
            tokio::task::spawn_blocking(move || statefile::replace(&dir, FLOOR_FILE, seq, &bytes))
                .await;
        if !matches!(result, Ok(Ok(()))) {
            tracing::error!("history floor write failed");
        }
    }
}
