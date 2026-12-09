//! The conservative garbage collector (SPEC-0027 §4.10).
//!
//! It may remove only stale temp files under `parquet_root`, stale `.restore-*.tmp` copies
//! that no unfinished restore needs, stale backup work folders, `.old-*` leftovers, and
//! daily sets outside retention. It never touches `*.parquet`, snapshots,
//! `pre-migration-*`, `pre-restore-*`, the lock or the database files, never follows a
//! link, and never descends into the SPEC-0007 recorder trees. No `VACUUM`.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};

use super::backup::{daily_name, folders, retained, tree_size};
use super::plan::unfinished_restore;
use super::restore::temp_of;
use super::{backup_root, parent_dir, sync_dir};
use crate::{StorageConfig, StorageError};

/// Temp leftovers younger than this are kept (6 h).
const STALE_TMP: SignedDuration = SignedDuration::from_secs(21_600);
/// The writer's temp prefix (`partitions.rs`).
const SENTINEL_TMP: &str = ".sentinel-tmp-";

/// What one collection removed (or, in a dry run, would remove).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    pub removed: Vec<PathBuf>,
    pub bytes: u64,
    pub pruned_sets: Vec<Date>,
    pub recovered_old_sets: Vec<Date>,
}

/// Collects garbage under `config` as of `now`. With `dry_run` it returns the same
/// report and changes nothing. The nonce ledger needs no collection here: every rekey
/// deletes the old key's ledger rows in its own transaction (§4.7 step 3).
///
/// # Errors
///
/// `ProfileRefused` before anything is touched, and I/O errors.
pub async fn collect_garbage(
    config: &StorageConfig,
    now: Timestamp,
    dry_run: bool,
) -> Result<GcReport, StorageError> {
    let config = config.clone();
    tokio::task::spawn_blocking(move || collect(&config, now, dry_run)).await?
}

fn collect(
    config: &StorageConfig,
    now: Timestamp,
    dry_run: bool,
) -> Result<GcReport, StorageError> {
    config.verify_isolation()?;
    let cutoff = now - STALE_TMP;
    let mut report = GcReport::default();
    // Parquet temp leftovers.
    for (path, bytes) in parquet_temps(&config.parquet_root, cutoff)? {
        remove(&path, bytes, dry_run, &mut report)?;
    }
    // `.restore-*.tmp` copies next to the state file, except an unfinished restore's.
    let keep: Vec<PathBuf> = unfinished_restore(&config.sqlite_path)?
        .iter()
        .filter_map(|aside| temp_of(&config.sqlite_path, aside))
        .collect();
    let dir = parent_dir(&config.sqlite_path);
    for (path, meta) in entries(&dir)? {
        let name = file_name(&path);
        let restore_temp = name.starts_with(".restore-") && name.ends_with(".tmp");
        if restore_temp && meta.is_file() && older(&meta, cutoff) && !keep.contains(&path) {
            remove(&path, meta.len(), dry_run, &mut report)?;
        }
    }
    // Backups: stale work folders, `.old-*` recovery, retention.
    let root = backup_root(&config.sqlite_path);
    let mut days: Vec<(Date, PathBuf)> = Vec::new();
    for (name, path) in folders(&root)? {
        if name.starts_with(".tmp-") {
            let meta = fs::symlink_metadata(&path)?;
            if older(&meta, cutoff) {
                let bytes = tree_size(&path)?;
                remove(&path, bytes, dry_run, &mut report)?;
            }
        } else if let Some(original) = name.strip_prefix(".old-") {
            let target = root.join(original);
            if target.exists() {
                let bytes = tree_size(&path)?;
                remove(&path, bytes, dry_run, &mut report)?;
            } else {
                if !dry_run {
                    fs::rename(&path, &target)?;
                    sync_dir(&root)?;
                }
                if let Some(day) = daily_name(original) {
                    report.recovered_old_sets.push(day);
                    days.push((day, target));
                }
            }
        } else if let Some(day) = daily_name(&name) {
            days.push((day, path));
        }
    }
    let all: Vec<Date> = days.iter().map(|(day, _)| *day).collect();
    let kept = retained(&all);
    days.sort();
    for (day, path) in days {
        if kept.contains_key(&day) {
            continue;
        }
        // In a dry run a recovered `.old-` set is still under its old name.
        let present = if path.exists() {
            path
        } else {
            root.join(format!(".old-{day}"))
        };
        let bytes = tree_size(&present)?;
        remove(&present, bytes, dry_run, &mut report)?;
        report.pruned_sets.push(day);
    }
    report.recovered_old_sets.sort();
    Ok(report)
}

fn remove(
    path: &Path,
    bytes: u64,
    dry_run: bool,
    report: &mut GcReport,
) -> Result<(), StorageError> {
    if !dry_run {
        let meta = fs::symlink_metadata(path)?;
        if meta.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
        sync_dir(&parent_dir(path))?;
    }
    report.removed.push(path.to_path_buf());
    report.bytes += bytes;
    Ok(())
}

/// `^\.sentinel-tmp-` or `^\.tmp[A-Za-z0-9]{6}$` (tempfile's default name).
fn is_temp_name(name: &str) -> bool {
    if name.starts_with(SENTINEL_TMP) {
        return true;
    }
    name.strip_prefix(".tmp")
        .is_some_and(|rest| rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Stale temp files under `parquet_root`, walked without following links and without
/// entering the recorder trees (`stream_*`, `_stream_recorder`) at the top level.
fn parquet_temps(root: &Path, cutoff: Timestamp) -> Result<Vec<(PathBuf, u64)>, StorageError> {
    let mut found = Vec::new();
    let mut stack = vec![(root.to_path_buf(), true)];
    while let Some((dir, top)) = stack.pop() {
        for (path, meta) in entries(&dir)? {
            let kind = meta.file_type();
            if kind.is_symlink() {
                continue;
            }
            let name = file_name(&path);
            if kind.is_dir() {
                let recorder = top && (name.starts_with("stream_") || name == "_stream_recorder");
                if !recorder {
                    stack.push((path, false));
                }
            } else if kind.is_file() && is_temp_name(&name) && older(&meta, cutoff) {
                found.push((path, meta.len()));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// `(path, symlink_metadata)` of every entry of `dir` (none if it is missing).
fn entries(dir: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>, StorageError> {
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut out = Vec::new();
    for entry in read {
        let path = entry?.path();
        let meta = fs::symlink_metadata(&path)?;
        out.push((path, meta));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Modified strictly before `cutoff`; an unreadable mtime is never stale.
fn older(meta: &fs::Metadata, cutoff: Timestamp) -> bool {
    meta.modified()
        .ok()
        .and_then(|time: SystemTime| Timestamp::try_from(time).ok())
        .is_some_and(|modified| modified < cutoff)
}

#[cfg(test)]
mod tests {
    use super::is_temp_name;

    #[test]
    fn temp_names() {
        for name in [".sentinel-tmp-abc", ".tmpAb12Cd", ".tmp000000"] {
            assert!(is_temp_name(name), "{name}");
        }
        for name in [
            ".tmpAb12Cd.parquet",
            "x.parquet",
            ".tmpAb12C",
            ".tmpAb12Cde",
            "tmpAb12Cd",
            ".tmpAb-2Cd",
        ] {
            assert!(!is_temp_name(name), "{name}");
        }
    }
}
