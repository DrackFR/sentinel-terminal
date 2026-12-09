//! The durable `restore.plan` of a move-aside restore (SPEC-0027 §4.10, issue #90 errata).
//!
//! Plain `key=value` lines, no serde, as for `pre-migration.manifest`.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use super::{backup_root, sync_dir};
use crate::StorageError;

pub(crate) const PLAN: &str = "restore.plan";
/// The plan's temp file, written then renamed; it is never a data file.
pub(crate) const PLAN_TMP: &str = "restore.plan.tmp";
pub(crate) const ASIDE_PREFIX: &str = "pre-restore-";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanState {
    SetAside,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) restore_id: String,
    pub(crate) set: String,
    /// File names (no folders) in move order; each is the main file or a companion.
    pub(crate) files: Vec<String>,
    pub(crate) state: PlanState,
    pub(crate) created_at: String,
}

impl Plan {
    fn render(&self) -> String {
        let state = match self.state {
            PlanState::SetAside => "set_aside",
            PlanState::Completed => "completed",
        };
        format!(
            "version=1\nrestore_id={}\nset={}\nfiles={}\nstate={state}\ncreated_at={}\n",
            self.restore_id,
            self.set,
            self.files.join(","),
            self.created_at
        )
    }

    /// Parses a plan; `None` for anything this version cannot read with certainty.
    /// `main` is the state file name: only it and its companions may be listed.
    pub(crate) fn parse(text: &str, main: &str) -> Option<Self> {
        let mut version = None;
        let (mut restore_id, mut set, mut files, mut state, mut created_at) =
            (None, None, None, None, None);
        for line in text.lines().filter(|line| !line.is_empty()) {
            let (key, value) = line.split_once('=')?;
            let slot = match key {
                "version" => &mut version,
                "restore_id" => &mut restore_id,
                "set" => &mut set,
                "files" => &mut files,
                "state" => &mut state,
                "created_at" => &mut created_at,
                _ => return None,
            };
            if slot.replace(value.to_owned()).is_some() {
                return None;
            }
        }
        if version.as_deref() != Some("1") {
            return None;
        }
        let allowed = |name: &str| {
            name == main
                || ["-journal", "-wal", "-shm"]
                    .iter()
                    .any(|suffix| name.strip_suffix(suffix) == Some(main))
        };
        let files: Vec<String> = match files?.as_str() {
            "" => Vec::new(),
            list => list.split(',').map(str::to_owned).collect(),
        };
        let mut seen = Vec::new();
        for name in &files {
            if !allowed(name) || seen.contains(&name) {
                return None;
            }
            seen.push(name);
        }
        let state = match state?.as_str() {
            "set_aside" => PlanState::SetAside,
            "completed" => PlanState::Completed,
            _ => return None,
        };
        Some(Self {
            restore_id: restore_id?,
            set: set?,
            files,
            state,
            created_at: created_at?,
        })
    }

    /// Writes `dir/restore.plan` durably: temp file, `sync_all`, rename, folder sync.
    pub(crate) fn write(&self, dir: &Path) -> Result<(), StorageError> {
        let temp = dir.join(PLAN_TMP);
        let mut file = File::create(&temp)?;
        file.write_all(self.render().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, dir.join(PLAN))?;
        sync_dir(dir)
    }
}

/// How one aside folder reads.
#[derive(Debug)]
pub(crate) enum AsideState {
    /// A readable plan.
    Plan(Plan),
    /// No readable plan, and data files are present.
    Unreadable,
    /// No readable plan and no data file: nothing to reconcile.
    Empty,
}

/// Reads one `pre-restore-*` folder. `main` is the state file name.
pub(crate) fn read_aside(dir: &Path, main: &str) -> Result<AsideState, StorageError> {
    match fs::read_to_string(dir.join(PLAN)) {
        Ok(text) => {
            if let Some(plan) = Plan::parse(&text, main) {
                return Ok(AsideState::Plan(plan));
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) if error.kind() == ErrorKind::InvalidData => {}
        Err(error) => return Err(error.into()),
    }
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        if name != PLAN && name != PLAN_TMP {
            return Ok(AsideState::Unreadable);
        }
    }
    Ok(AsideState::Empty)
}

/// Every `backups/pre-restore-*/` folder whose restore is unfinished (§4.3 step 4): a plan
/// in `state=set_aside`, or data files with no readable plan. It only lists `backups/` and
/// reads plan files; it never moves anything.
pub(crate) fn unfinished_restore(sqlite_path: &Path) -> Result<Vec<PathBuf>, StorageError> {
    let root = backup_root(sqlite_path);
    let main = main_name(sqlite_path)?;
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut unfinished = Vec::new();
    for entry in entries {
        let entry = entry?;
        let is_aside = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(ASIDE_PREFIX));
        if !is_aside || !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        match read_aside(&dir, &main)? {
            AsideState::Plan(plan) if plan.state == PlanState::Completed => {}
            AsideState::Empty => {}
            AsideState::Plan(_) | AsideState::Unreadable => unfinished.push(dir),
        }
    }
    unfinished.sort();
    Ok(unfinished)
}

pub(crate) fn main_name(sqlite_path: &Path) -> Result<String, StorageError> {
    sqlite_path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or(StorageError::InvalidInput(
            "the state file name must be valid UTF-8",
        ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn plan(files: &[&str]) -> Plan {
        Plan {
            restore_id: "0123456789abcdef".to_owned(),
            set: "2026-12-07".to_owned(),
            files: files.iter().map(|f| (*f).to_owned()).collect(),
            state: PlanState::SetAside,
            created_at: "2026-12-07T12:00:00Z".to_owned(),
        }
    }

    #[test]
    fn plan_round_trips_and_refuses_foreign_names() {
        let main = "state.sqlite3";
        for files in [
            &[][..],
            &["state.sqlite3"][..],
            &[
                "state.sqlite3-journal",
                "state.sqlite3-wal",
                "state.sqlite3-shm",
                "state.sqlite3",
            ][..],
        ] {
            let plan = plan(files);
            assert_eq!(Plan::parse(&plan.render(), main), Some(plan));
        }
        for bad in [
            plan(&["../x"]),
            plan(&["other.db"]),
            plan(&["state.sqlite3", "state.sqlite3"]),
        ] {
            assert_eq!(Plan::parse(&bad.render(), main), None);
        }
        assert_eq!(Plan::parse("version=2\n", main), None);
        assert_eq!(
            Plan::parse(&plan(&[]).render().replace("set_aside", "x"), main),
            None
        );
    }
}
