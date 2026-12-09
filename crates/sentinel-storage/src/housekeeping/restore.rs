//! The move-aside restore and its reconcile (SPEC-0027 §4.10, issue #90 errata).
//!
//! A restore never reads, rewrites or deletes the files it replaces: it renames them into
//! `backups/pre-restore-<restore_id>/` after writing a durable `restore.plan`, swaps in a
//! validated copy of the backup, and marks the plan `completed`. `reconcile_restore`
//! brings an interrupted restore back to exactly one whole state.

use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use jiff::Timestamp;

use super::backup::{fsync_file, inspect_copy, DbFacts, SET_FILE};
use super::plan::{
    main_name, read_aside, unfinished_restore, AsideState, Plan, PlanState, ASIDE_PREFIX, PLAN,
    PLAN_TMP,
};
use super::{backup_root, parent_dir, relative, sync_dir, BackupSet};
use crate::state::{latest_version, try_lock, LockMode, APPLICATION_ID};
use crate::{StorageConfig, StorageError};

/// Companions moved before the main file, in this order.
const COMPANIONS: [&str; 3] = ["-journal", "-wal", "-shm"];

/// How a restore or a reconcile ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// The backup is in place.
    Restored,
    /// An interrupted restore was finished forward (the swap had happened).
    Completed,
    /// An interrupted restore was undone: the files from before it are back in place.
    RolledBack,
    /// Nothing was moved.
    Unchanged,
}

/// Where every file of one restore is, relative to the data root. The backup set itself
/// is never modified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReport {
    pub outcome: RestoreOutcome,
    pub restore_id: String,
    /// The aside folder `backups/pre-restore-<restore_id>`, relative to the data root,
    /// when one was created.
    pub aside: Option<String>,
    /// Each listed file name and where it is now (relative path, or `missing`).
    pub files: Vec<(String, String)>,
    /// What happened, in words.
    pub note: String,
}

impl fmt::Display for RestoreReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "restore {} ({:?}): {}",
            self.restore_id, self.outcome, self.note
        )?;
        if let Some(aside) = &self.aside {
            write!(f, "; aside folder {aside}")?;
        }
        for (name, place) in &self.files {
            write!(f, "; {name} is at {place}")?;
        }
        f.write_str("; the backup set is unchanged")
    }
}

/// Unit-test failure points (§4.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestorePoint {
    PlanWritten,
    /// After the set-aside rename of the listed file with this index.
    SetAside(usize),
    Swapped,
    MarkedCompleted,
    /// After the move-back rename of the n-th move (main file first).
    MovedBack(usize),
    TempRemoved,
    PlanRemoved,
}

// `Fail` and `Crash` are injected by unit tests only; production passes `NoHooks`.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookAction {
    Continue,
    /// An in-process error: the restore runs the reconcile at once (step 9).
    Fail,
    /// A process death: return at once, skip every clean-up.
    Crash,
}

pub(crate) trait RestoreHooks {
    fn at(&self, point: RestorePoint) -> HookAction;
}

struct NoHooks;

impl RestoreHooks for NoHooks {
    fn at(&self, _: RestorePoint) -> HookAction {
        HookAction::Continue
    }
}

/// Why a step stopped.
enum Stop {
    Error(StorageError),
    Crash,
}

impl From<StorageError> for Stop {
    fn from(error: StorageError) -> Self {
        Self::Error(error)
    }
}

impl From<std::io::Error> for Stop {
    fn from(error: std::io::Error) -> Self {
        Self::Error(error.into())
    }
}

fn hook(hooks: &dyn RestoreHooks, point: RestorePoint) -> Result<(), Stop> {
    match hooks.at(point) {
        HookAction::Continue => Ok(()),
        HookAction::Fail => Err(Stop::Error(StorageError::RestoreFailed(format!(
            "injected failure at {point:?}"
        )))),
        HookAction::Crash => Err(Stop::Crash),
    }
}

fn crashed() -> StorageError {
    StorageError::RestoreFailed("crashed (test hook)".to_owned())
}

/// Restores `set` over the state database (SPEC-0027 §4.10). `restore_id` is the nonce
/// of the desktop's `pending-restore.json` marker and names the aside folder. The store
/// must be closed in every process: the exclusive lock is taken without waiting.
///
/// # Errors
///
/// [`StorageError::InvalidInput`] (bad `restore_id` or set name), `ProfileRefused`,
/// [`StorageError::StoreBusy`], [`StorageError::RestoreUnfinished`], and
/// [`StorageError::RestoreFailed`] whose text says where every file is.
pub async fn restore_state_backup(
    config: &StorageConfig,
    set: BackupSet,
    restore_id: &str,
) -> Result<RestoreReport, StorageError> {
    let (config, restore_id) = (config.clone(), restore_id.to_owned());
    tokio::task::spawn_blocking(move || restore_inner(&config, &set, &restore_id, &NoHooks)).await?
}

/// Brings an interrupted restore back to one whole state: rolled back before the swap,
/// completed after it. Idempotent; `Ok(None)` when nothing is unfinished. The desktop
/// calls it at every start, before opening storage.
///
/// # Errors
///
/// `ProfileRefused`, [`StorageError::StoreBusy`], and [`StorageError::RestoreFailed`]
/// for a state it cannot classify (nothing is moved; the text is the recovery message).
pub async fn reconcile_restore(
    config: &StorageConfig,
) -> Result<Option<RestoreReport>, StorageError> {
    let config = config.clone();
    tokio::task::spawn_blocking(move || reconcile_inner(&config, &NoHooks)).await?
}

fn valid_restore_id(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `^pre-migration-\d{8}T\d{6}Z(-\d+)?$`
fn valid_pre_migration(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("pre-migration-") else {
        return false;
    };
    let bytes = rest.as_bytes();
    if bytes.len() < 16 {
        return false;
    }
    let stamp = &bytes[..16];
    let shape = stamp.iter().enumerate().all(|(i, b)| match i {
        8 => *b == b'T',
        15 => *b == b'Z',
        _ => b.is_ascii_digit(),
    });
    let suffix = &bytes[16..];
    shape
        && (suffix.is_empty()
            || (suffix.len() >= 2
                && suffix[0] == b'-'
                && suffix[1..].iter().all(u8::is_ascii_digit)))
}

fn set_name(set: &BackupSet) -> Result<String, StorageError> {
    match set {
        BackupSet::Daily(day) => Ok(day.to_string()),
        BackupSet::PreMigration(name) if valid_pre_migration(name) => Ok(name.clone()),
        BackupSet::PreMigration(_) => Err(StorageError::InvalidInput(
            "pre-migration set name must match ^pre-migration-\\d{8}T\\d{6}Z(-\\d+)?$",
        )),
    }
}

/// The paths of one restore.
struct Layout {
    dir: PathBuf,
    data_root: PathBuf,
    main: String,
    sqlite: PathBuf,
    aside: PathBuf,
    temp: PathBuf,
}

impl Layout {
    fn new(config: &StorageConfig, restore_id: &str) -> Result<Self, StorageError> {
        let main = main_name(&config.sqlite_path)?;
        let dir = parent_dir(&config.sqlite_path);
        Ok(Self {
            aside: backup_root(&config.sqlite_path).join(format!("{ASIDE_PREFIX}{restore_id}")),
            temp: dir.join(format!(".restore-{main}-{restore_id}.tmp")),
            sqlite: config.sqlite_path.clone(),
            data_root: config.data_root.clone(),
            dir,
            main,
        })
    }

    fn rel(&self, path: &Path) -> String {
        relative(path, &self.data_root)
    }

    fn report(
        &self,
        outcome: RestoreOutcome,
        id: &str,
        files: &[String],
        note: &str,
    ) -> RestoreReport {
        let aside_exists = self.aside.exists();
        RestoreReport {
            outcome,
            restore_id: id.to_owned(),
            aside: aside_exists.then(|| self.rel(&self.aside)),
            files: files
                .iter()
                .map(|name| {
                    let (here, away) = (self.dir.join(name), self.aside.join(name));
                    let place = match (exists(&here), exists(&away)) {
                        (true, true) => format!("{} and {}", self.rel(&here), self.rel(&away)),
                        (true, false) => self.rel(&here),
                        (false, true) => self.rel(&away),
                        (false, false) => "missing".to_owned(),
                    };
                    (name.clone(), place)
                })
                .collect(),
            note: note.to_owned(),
        }
    }
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn remove_if_present(path: &Path) -> Result<(), StorageError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// The restore body; `hooks` inject failures in unit tests.
pub(crate) fn restore_inner(
    config: &StorageConfig,
    set: &BackupSet,
    restore_id: &str,
    hooks: &dyn RestoreHooks,
) -> Result<RestoreReport, StorageError> {
    if !valid_restore_id(restore_id) {
        return Err(StorageError::InvalidInput(
            "restore id must match ^[0-9a-f]{16}$",
        ));
    }
    let set_name = set_name(set)?;
    // 1.
    config.verify_isolation()?;
    // 2. Exclusive, no wait.
    let lock = crate::state::lock_path(&config.sqlite_path);
    let Some(_lock) = try_lock(&lock, LockMode::Exclusive)? else {
        return Err(StorageError::StoreBusy);
    };
    let layout = Layout::new(config, restore_id)?;
    // 3. Never stack restores.
    if let Some(aside) = unfinished_restore(&config.sqlite_path)?.first() {
        return Err(StorageError::RestoreUnfinished(layout.rel(aside)));
    }
    if exists(&layout.aside) {
        return Err(StorageError::RestoreFailed(
            "restore id already used".to_owned(),
        ));
    }
    remove_restore_temps(&layout)?;
    // 4–5. Validate the source, copy it to T and validate the copy; nothing moves yet.
    let source = backup_root(&config.sqlite_path)
        .join(&set_name)
        .join(SET_FILE);
    if let Err(error) = prepare_copy(&source, &layout.temp) {
        let _ = remove_if_present(&layout.temp);
        let note = format!("nothing was moved and no temp copy is left: {error}");
        return Err(StorageError::RestoreFailed(
            layout
                .report(RestoreOutcome::Unchanged, restore_id, &[], &note)
                .to_string(),
        ));
    }
    // 6–8.
    let mut files: Vec<String> = COMPANIONS
        .iter()
        .map(|suffix| format!("{}{suffix}", layout.main))
        .collect();
    files.push(layout.main.clone());
    files.retain(|name| exists(&layout.dir.join(name)));
    let mut plan = Plan {
        restore_id: restore_id.to_owned(),
        set: set_name,
        files: files.clone(),
        state: PlanState::SetAside,
        created_at: Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
    };
    match move_aside_and_swap(&layout, &mut plan, hooks) {
        Ok(()) => Ok(layout.report(
            RestoreOutcome::Restored,
            restore_id,
            &files,
            "the backup is in place; the replaced files are kept in the aside folder",
        )),
        Err(Stop::Crash) => Err(crashed()),
        // 9. Reconcile at once, under the lock this restore holds.
        Err(Stop::Error(error)) => {
            if files.is_empty() {
                let _ = remove_if_present(&layout.temp);
                let note = format!("nothing was moved: {error}");
                return Err(StorageError::RestoreFailed(
                    layout
                        .report(RestoreOutcome::Unchanged, restore_id, &files, &note)
                        .to_string(),
                ));
            }
            match reconcile_locked(&layout, hooks) {
                Ok(report) if report.outcome == RestoreOutcome::Completed => Ok(report),
                Ok(report) => Err(StorageError::RestoreFailed(report.to_string())),
                Err(Stop::Crash) => Err(crashed()),
                Err(Stop::Error(error)) => Err(error),
            }
        }
    }
}

/// Removes `.restore-*.tmp` leftovers next to the state file (no restore is unfinished).
fn remove_restore_temps(layout: &Layout) -> Result<(), StorageError> {
    for entry in fs::read_dir(&layout.dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(".restore-") && name.ends_with(".tmp") && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
            sync_dir(&layout.dir)?;
        }
    }
    Ok(())
}

/// Steps 4–5.
fn prepare_copy(source: &Path, temp: &Path) -> Result<(), StorageError> {
    let facts = validate_source(source)?;
    fs::copy(source, temp)?;
    let copied = inspect_copy(temp)?.map_err(|reason| {
        StorageError::RestoreFailed(format!("the temp copy is unreadable: {reason}"))
    })?;
    if copied.row_counts != facts.row_counts {
        return Err(StorageError::RestoreFailed(
            "the temp copy differs from the backup".to_owned(),
        ));
    }
    fsync_file(temp)?;
    sync_dir(&parent_dir(temp))
}

fn validate_source(source: &Path) -> Result<DbFacts, StorageError> {
    if !source.is_file() {
        return Err(StorageError::RestoreFailed(format!(
            "backup {} does not exist",
            source.display()
        )));
    }
    let facts = inspect_copy(source)?.map_err(|reason| {
        StorageError::RestoreFailed(format!(
            "backup {} is not valid: {reason}",
            source.display()
        ))
    })?;
    let identity_ok = facts.application_id == APPLICATION_ID
        || (facts.application_id == 0 && facts.user_version >= 1);
    let version_ok = (1..=latest_version()).contains(&facts.user_version);
    let tables = facts.tables();
    let tables_ok = tables.contains("watchlists") && tables.contains("byok_vault");
    if !(identity_ok && version_ok && tables_ok) {
        return Err(StorageError::RestoreFailed(format!(
            "backup {} is not a Sentinel state database this version can restore",
            source.display()
        )));
    }
    Ok(facts)
}

/// Steps 6–8.
fn move_aside_and_swap(
    layout: &Layout,
    plan: &mut Plan,
    hooks: &dyn RestoreHooks,
) -> Result<(), Stop> {
    if !plan.files.is_empty() {
        let root = parent_dir(&layout.aside);
        fs::create_dir_all(&root)?;
        fs::create_dir(&layout.aside)?;
        sync_dir(&root)?;
        // The plan is durable before the first move.
        plan.write(&layout.aside)?;
        hook(hooks, RestorePoint::PlanWritten)?;
        for (index, name) in plan.files.iter().enumerate() {
            fs::rename(layout.dir.join(name), layout.aside.join(name))?;
            sync_dir(&layout.dir)?;
            sync_dir(&layout.aside)?;
            hook(hooks, RestorePoint::SetAside(index))?;
        }
    }
    // 7. The swap.
    fs::rename(&layout.temp, &layout.sqlite)?;
    sync_dir(&layout.dir)?;
    hook(hooks, RestorePoint::Swapped)?;
    // 8.
    if !plan.files.is_empty() {
        plan.state = PlanState::Completed;
        plan.write(&layout.aside)?;
        hook(hooks, RestorePoint::MarkedCompleted)?;
    }
    Ok(())
}

/// The reconcile body; `hooks` inject failures in unit tests.
pub(crate) fn reconcile_inner(
    config: &StorageConfig,
    hooks: &dyn RestoreHooks,
) -> Result<Option<RestoreReport>, StorageError> {
    config.verify_isolation()?;
    // First start or a new dev slot: no state folder means no restore can be pending, and
    // nothing is created (review HK-1).
    match fs::symlink_metadata(parent_dir(&config.sqlite_path)) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    let lock = crate::state::lock_path(&config.sqlite_path);
    let Some(_lock) = try_lock(&lock, LockMode::Exclusive)? else {
        return Err(StorageError::StoreBusy);
    };
    let unfinished = unfinished_restore(&config.sqlite_path)?;
    let Some(aside) = unfinished.first() else {
        return Ok(None);
    };
    let main = main_name(&config.sqlite_path)?;
    let id = aside
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(ASIDE_PREFIX))
        .unwrap_or_default()
        .to_owned();
    let layout = Layout::new(config, &id)?;
    if unfinished.len() > 1 {
        let folders: Vec<String> = unfinished.iter().map(|dir| layout.rel(dir)).collect();
        return Err(StorageError::RestoreFailed(format!(
            "more than one unfinished restore ({}); move the files back by hand",
            folders.join(", ")
        )));
    }
    let plan_ok = matches!(read_aside(aside, &main)?, AsideState::Plan(_));
    if !plan_ok || layout.aside != *aside {
        let held: Vec<String> = fs::read_dir(aside)?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != PLAN && name != PLAN_TMP)
            .collect();
        let report = layout.report(
            RestoreOutcome::Unchanged,
            &id,
            &held,
            "the restore plan is missing or unreadable; nothing was moved",
        );
        return Err(StorageError::RestoreFailed(report.to_string()));
    }
    match reconcile_locked(&layout, hooks) {
        Ok(report) if report.outcome == RestoreOutcome::Unchanged => {
            Err(StorageError::RestoreFailed(report.to_string()))
        }
        Ok(report) => Ok(Some(report)),
        Err(Stop::Crash) => Err(crashed()),
        Err(Stop::Error(error)) => Err(error),
    }
}

enum Action {
    Complete,
    RollBack,
    Refuse(&'static str),
}

/// Classifies the plan's state on disk (§4.10 reconcile step 3).
fn classify(layout: &Layout, plan: &Plan) -> Action {
    let here = |name: &str| exists(&layout.dir.join(name));
    let away = |name: &str| exists(&layout.aside.join(name));
    let temp = exists(&layout.temp);
    let sqlite = exists(&layout.sqlite);
    let main_listed = plan.files.contains(&layout.main);
    for name in plan.files.iter().filter(|name| **name != layout.main) {
        match (here(name), away(name)) {
            (true, true) => return Action::Refuse("a listed file is both in place and aside"),
            (false, false) => return Action::Refuse("a listed file is neither in place nor aside"),
            _ => {}
        }
    }
    let all_aside = plan.files.iter().all(|name| away(name));
    if main_listed && !away(&layout.main) {
        // The main file was never set aside: the swap cannot have happened.
        return if sqlite {
            Action::RollBack
        } else {
            Action::Refuse("a listed file is neither in place nor aside")
        };
    }
    match (sqlite, temp) {
        (false, _) => Action::RollBack,
        (true, false) if all_aside => Action::Complete,
        _ => Action::Refuse("the state file is not accounted for by the plan"),
    }
}

/// Reconcile steps 3–5 under a held exclusive lock. `Unchanged` = refused.
fn reconcile_locked(layout: &Layout, hooks: &dyn RestoreHooks) -> Result<RestoreReport, Stop> {
    let main = layout.main.clone();
    let id = layout
        .aside
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(ASIDE_PREFIX))
        .unwrap_or_default()
        .to_owned();
    let plan = match read_aside(&layout.aside, &main)? {
        AsideState::Plan(plan) => plan,
        _ => {
            return Ok(layout.report(
                RestoreOutcome::Unchanged,
                &id,
                &[],
                "the restore plan is missing or unreadable; nothing was moved",
            ))
        }
    };
    if plan.state == PlanState::Completed {
        return Ok(layout.report(
            RestoreOutcome::Completed,
            &id,
            &plan.files,
            "the restore had completed",
        ));
    }
    match classify(layout, &plan) {
        Action::Refuse(reason) => Ok(layout.report(
            RestoreOutcome::Unchanged,
            &id,
            &plan.files,
            &format!("{reason}; nothing was moved, move the files back by hand"),
        )),
        Action::Complete => {
            let mut done = plan.clone();
            done.state = PlanState::Completed;
            done.write(&layout.aside)?;
            Ok(layout.report(
                RestoreOutcome::Completed,
                &id,
                &plan.files,
                "the swap had happened: the restore is completed",
            ))
        }
        Action::RollBack => {
            // Main file first, so a `-wal` is never back without its main file.
            let mut order: Vec<&String> = plan.files.iter().filter(|name| **name == main).collect();
            order.extend(plan.files.iter().filter(|name| **name != main));
            for (index, name) in order.iter().enumerate() {
                let away = layout.aside.join(name);
                if exists(&away) {
                    fs::rename(&away, layout.dir.join(name))?;
                    sync_dir(&layout.dir)?;
                    sync_dir(&layout.aside)?;
                    hook(hooks, RestorePoint::MovedBack(index))?;
                }
            }
            remove_if_present(&layout.temp)?;
            sync_dir(&layout.dir)?;
            hook(hooks, RestorePoint::TempRemoved)?;
            remove_if_present(&layout.aside.join(PLAN_TMP))?;
            remove_if_present(&layout.aside.join(PLAN))?;
            sync_dir(&layout.aside)?;
            hook(hooks, RestorePoint::PlanRemoved)?;
            fs::remove_dir(&layout.aside)?;
            sync_dir(&parent_dir(&layout.aside))?;
            Ok(layout.report(
                RestoreOutcome::RolledBack,
                &id,
                &plan.files,
                "the restore was rolled back: the files from before it are in place",
            ))
        }
    }
}

/// The temp copy name of the restore whose aside folder is `aside`, if it is a restore folder.
pub(crate) fn temp_of(sqlite_path: &Path, aside: &Path) -> Option<PathBuf> {
    let id = aside.file_name()?.to_str()?.strip_prefix(ASIDE_PREFIX)?;
    let main = sqlite_path.file_name()?.to_str()?;
    Some(parent_dir(sqlite_path).join(format!(".restore-{main}-{id}.tmp")))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::{collect_garbage, StateStore};

    const ID: &str = "0123456789abcdef";
    const DAY: &str = "2026-12-07";

    struct FnHooks<F: Fn(RestorePoint) -> HookAction>(F);

    impl<F: Fn(RestorePoint) -> HookAction> RestoreHooks for FnHooks<F> {
        fn at(&self, point: RestorePoint) -> HookAction {
            (self.0)(point)
        }
    }

    fn at(
        target: RestorePoint,
        action: HookAction,
    ) -> FnHooks<impl Fn(RestorePoint) -> HookAction> {
        FnHooks(move |point| {
            if point == target {
                action
            } else {
                HookAction::Continue
            }
        })
    }

    fn day() -> BackupSet {
        BackupSet::Daily(DAY.parse().unwrap())
    }

    /// Waits until no handle of this process holds the state lock (closes are async).
    fn wait_free(config: &StorageConfig) {
        let lock = crate::state::lock_path(&config.sqlite_path);
        for _ in 0..400 {
            if try_lock(&lock, LockMode::Exclusive).unwrap().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("state lock still held");
    }

    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    fn companion(path: &Path, suffix: &str) -> PathBuf {
        super::super::companion(path, suffix)
    }

    /// The undo rehearsal's database: `backups/2026-12-07` holds `base`; the live store
    /// holds `base` plus `wal-1` and `wal-2`, which exist only in its `-wal`. `-shm` and a
    /// zero-filled `-journal` are planted too.
    async fn wal_target() -> (tempfile::TempDir, tempfile::TempDir, StorageConfig) {
        let source = tempfile::tempdir().unwrap();
        let source_config = StorageConfig::for_test(source.path());
        let state = StateStore::open(&source_config).await.unwrap();
        state.create_watchlist("base").await.unwrap();
        state.backup_now(DAY.parse().unwrap()).await.unwrap();
        drop(state);
        wait_free(&source_config);
        let writer = rusqlite::Connection::open(&source_config.sqlite_path).unwrap();
        writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        writer
            .execute_batch("INSERT INTO watchlists (name) VALUES ('wal-1'), ('wal-2');")
            .unwrap();
        let target = tempfile::tempdir().unwrap();
        for suffix in ["", "-wal", "-shm"] {
            fs::copy(
                companion(&source_config.sqlite_path, suffix),
                target.path().join(format!("state.sqlite3{suffix}")),
            )
            .unwrap();
        }
        copy_tree(
            &source.path().join("backups"),
            &target.path().join("backups"),
        );
        let config = StorageConfig::for_test(target.path());
        fs::write(companion(&config.sqlite_path, "-journal"), [0u8; 512]).unwrap();
        assert!(
            fs::metadata(companion(&config.sqlite_path, "-wal"))
                .unwrap()
                .len()
                > 0
        );
        drop(writer);
        (source, target, config)
    }

    /// Watchlist names through a real `StateStore` open (then closed again).
    async fn rows(config: &StorageConfig) -> Vec<String> {
        let state = StateStore::open(config).await.unwrap();
        let names = state
            .connection
            .run(|db| {
                Ok(db
                    .prepare("SELECT name FROM watchlists ORDER BY name")?
                    .query_map([], |row| row.get(0))?
                    .collect::<Result<Vec<String>, _>>()?)
            })
            .await
            .unwrap();
        drop(state);
        wait_free(config);
        names
    }

    fn original() -> Vec<String> {
        vec!["base".to_owned(), "wal-1".to_owned(), "wal-2".to_owned()]
    }

    fn backup_rows() -> Vec<String> {
        vec!["base".to_owned()]
    }

    fn listing(dir: &Path) -> BTreeMap<PathBuf, (u64, String)> {
        let mut out = BTreeMap::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            for entry in fs::read_dir(&current).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    out.insert(path.clone(), (0, String::new()));
                    stack.push(path);
                } else {
                    let bytes = fs::read(&path).unwrap();
                    let hash = super::super::hex(&Sha256::digest(&bytes));
                    out.insert(path, (bytes.len() as u64, hash));
                }
            }
        }
        out
    }

    fn aside(config: &StorageConfig) -> PathBuf {
        backup_root(&config.sqlite_path).join(format!("pre-restore-{ID}"))
    }

    const FILES: [&str; 4] = [
        "state.sqlite3-journal",
        "state.sqlite3-wal",
        "state.sqlite3-shm",
        "state.sqlite3",
    ];

    #[tokio::test(flavor = "multi_thread")]
    async fn crash_at_every_restore_point_then_reconcile() {
        let points = [
            RestorePoint::PlanWritten,
            RestorePoint::SetAside(0),
            RestorePoint::SetAside(1),
            RestorePoint::SetAside(2),
            RestorePoint::SetAside(3),
            RestorePoint::Swapped,
            RestorePoint::MarkedCompleted,
        ];
        for point in points {
            let (_source, _dir, config) = wal_target().await;
            let result = restore_inner(&config, &day(), ID, &at(point, HookAction::Crash));
            assert!(result.is_err(), "{point:?}");
            let before = listing(&config.data_root);
            if point == RestorePoint::MarkedCompleted {
                assert_eq!(rows(&config).await, backup_rows(), "{point:?}");
            } else {
                let refused = StateStore::open(&config).await;
                assert!(
                    matches!(refused, Err(StorageError::RestoreUnfinished(_))),
                    "{point:?}"
                );
                assert_eq!(
                    listing(&config.data_root),
                    before,
                    "open created a file at {point:?}"
                );
            }
            let report = reconcile_inner(&config, &NoHooks).unwrap();
            let expected = match point {
                RestorePoint::MarkedCompleted => None,
                RestorePoint::Swapped => Some(RestoreOutcome::Completed),
                _ => Some(RestoreOutcome::RolledBack),
            };
            assert_eq!(report.as_ref().map(|r| r.outcome), expected, "{point:?}");
            let settled = listing(&config.data_root);
            assert_eq!(
                reconcile_inner(&config, &NoHooks).unwrap(),
                None,
                "{point:?}"
            );
            assert_eq!(listing(&config.data_root), settled, "{point:?}");
            let want = if matches!(point, RestorePoint::Swapped | RestorePoint::MarkedCompleted) {
                backup_rows()
            } else {
                original()
            };
            assert_eq!(rows(&config).await, want, "{point:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn crash_inside_a_reconcile_then_reconcile_again() {
        let points = [
            RestorePoint::MovedBack(0),
            RestorePoint::MovedBack(1),
            RestorePoint::MovedBack(2),
            RestorePoint::MovedBack(3),
            RestorePoint::TempRemoved,
            RestorePoint::PlanRemoved,
        ];
        for point in points {
            let (_source, _dir, config) = wal_target().await;
            let crash = at(RestorePoint::SetAside(3), HookAction::Crash);
            assert!(restore_inner(&config, &day(), ID, &crash).is_err());
            assert!(reconcile_inner(&config, &at(point, HookAction::Crash)).is_err());
            let report = reconcile_inner(&config, &NoHooks).unwrap();
            assert!(
                report
                    .as_ref()
                    .is_none_or(|r| r.outcome == RestoreOutcome::RolledBack),
                "{point:?}: {report:?}"
            );
            assert_eq!(reconcile_inner(&config, &NoHooks).unwrap(), None);
            for name in FILES {
                assert!(config.data_root.join(name).exists(), "{point:?} {name}");
            }
            assert_eq!(rows(&config).await, original(), "{point:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fail_after_the_first_set_aside_rolls_back() {
        let (_source, _dir, config) = wal_target().await;
        let before = listing(&config.data_root);
        let hooks = at(RestorePoint::SetAside(0), HookAction::Fail);
        let result = restore_inner(&config, &day(), ID, &hooks);
        assert!(matches!(result, Err(StorageError::RestoreFailed(_))));
        assert!(!aside(&config).exists());
        let after = listing(&config.data_root);
        for (path, entry) in &before {
            assert_eq!(after.get(path), Some(entry), "{}", path.display());
        }
        let extra: Vec<_> = after
            .keys()
            .filter(|path| !before.contains_key(*path))
            .collect();
        assert_eq!(extra, vec![&crate::state::lock_path(&config.sqlite_path)]);
        assert_eq!(rows(&config).await, original());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fail_after_the_swap_completes() {
        let (_source, _dir, config) = wal_target().await;
        let hooks = at(RestorePoint::Swapped, HookAction::Fail);
        let report = restore_inner(&config, &day(), ID, &hooks).unwrap();
        assert_eq!(report.outcome, RestoreOutcome::Completed);
        let expected = Path::new("backups").join(format!("pre-restore-{ID}"));
        assert_eq!(report.aside, Some(expected.display().to_string()));
        let plan = fs::read_to_string(aside(&config).join(PLAN)).unwrap();
        assert!(plan.contains("state=completed"), "{plan}");
        assert_eq!(rows(&config).await, backup_rows());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reoccupied_location_is_refused_and_nothing_moves_back() {
        let (_source, _dir, config) = wal_target().await;
        let journal = companion(&config.sqlite_path, "-journal");
        let hooks = FnHooks(|point| {
            if point == RestorePoint::SetAside(0) {
                fs::write(&journal, b"someone else").unwrap();
                HookAction::Fail
            } else {
                HookAction::Continue
            }
        });
        let error = restore_inner(&config, &day(), ID, &hooks).unwrap_err();
        let StorageError::RestoreFailed(text) = error else {
            panic!("expected RestoreFailed");
        };
        assert!(text.contains("pre-restore-"), "{text}");
        let plan = fs::read_to_string(aside(&config).join(PLAN)).unwrap();
        assert!(plan.contains("state=set_aside"), "{plan}");
        assert!(aside(&config).join("state.sqlite3-journal").exists());
        assert!(matches!(
            StateStore::open(&config).await,
            Err(StorageError::RestoreUnfinished(_))
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unreconcilable_states_are_refused() {
        // 0: a listed `-wal` both in place and aside; 1: a listed file in neither place;
        // 2: an aside folder holding files but no plan.
        for case in 0..3 {
            let (_source, _dir, config) = wal_target().await;
            let crash = at(RestorePoint::SetAside(3), HookAction::Crash);
            assert!(restore_inner(&config, &day(), ID, &crash).is_err());
            let wal_aside = aside(&config).join("state.sqlite3-wal");
            match case {
                0 => {
                    fs::copy(&wal_aside, companion(&config.sqlite_path, "-wal")).unwrap();
                }
                1 => fs::remove_file(aside(&config).join("state.sqlite3-shm")).unwrap(),
                _ => fs::remove_file(aside(&config).join(PLAN)).unwrap(),
            }
            let before = listing(&config.data_root);
            let error = reconcile_inner(&config, &NoHooks).unwrap_err();
            let StorageError::RestoreFailed(text) = error else {
                panic!("case {case}: expected RestoreFailed");
            };
            let wal_place = Path::new("backups")
                .join(format!("pre-restore-{ID}"))
                .join("state.sqlite3-wal");
            assert!(
                text.contains(&wal_place.display().to_string()),
                "case {case}: {text}"
            );
            assert_eq!(
                listing(&config.data_root),
                before,
                "case {case}: nothing moves"
            );
            assert!(matches!(
                StateStore::open(&config).await,
                Err(StorageError::RestoreUnfinished(_))
            ));
            assert!(matches!(
                restore_inner(&config, &day(), "fedcba9876543210", &NoHooks),
                Err(StorageError::RestoreUnfinished(_))
            ));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gc_keeps_an_unfinished_restores_temp_copy() {
        let (_source, _dir, config) = wal_target().await;
        let crash = at(RestorePoint::PlanWritten, HookAction::Crash);
        assert!(restore_inner(&config, &day(), ID, &crash).is_err());
        let temp = config
            .data_root
            .join(format!(".restore-state.sqlite3-{ID}.tmp"));
        let old = std::time::SystemTime::now() - Duration::from_secs(7 * 3600);
        let age = |path: &Path| {
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        };
        age(&temp);
        // A stray temp copy of no unfinished restore is collected.
        let stray = config
            .data_root
            .join(".restore-state.sqlite3-ffffffffffffffff.tmp");
        fs::write(&stray, b"x").unwrap();
        age(&stray);
        let report = collect_garbage(&config, Timestamp::now(), false)
            .await
            .unwrap();
        assert!(temp.exists());
        assert!(!stray.exists());
        assert_eq!(report.removed, vec![stray]);
    }

    #[test]
    fn ids_and_names() {
        assert!(valid_restore_id("0123456789abcdef"));
        for bad in [
            "../x",
            "ABCDEF0123456789",
            "0123456789abcde",
            "0123456789abcdeg",
        ] {
            assert!(!valid_restore_id(bad), "{bad}");
        }
        assert!(valid_pre_migration("pre-migration-20261207T120000Z"));
        assert!(valid_pre_migration("pre-migration-20261207T120000Z-2"));
        for bad in [
            "../x",
            "pre-migration-bad",
            "pre-migration-20261207T120000Z-",
            "pre-migration-20261207T120000Zx",
        ] {
            assert!(!valid_pre_migration(bad), "{bad}");
        }
    }
}
