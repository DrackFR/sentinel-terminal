use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::housekeeping::backup_root;
use crate::path_guard::{self, Location};
use crate::profile::{local_data_dirs, StorageProfile, DEV_DIR_NAME, PROD_DIR_NAME};
use crate::StorageError;

const DEFAULT_DUCKDB_MEMORY_LIMIT_MB: u32 = 256;

/// Paths and resource limits for the local stores, under one explicit [`StorageProfile`].
///
/// A `Dev` or `Test` config refuses every path inside, or not provably outside, a
/// protected production folder ([`Self::verify_isolation`], SPEC-0027 §4.1, §4.2).
#[derive(Debug, Clone)]
pub struct StorageConfig {
    pub data_root: PathBuf,
    pub duckdb_path: PathBuf,
    pub parquet_root: PathBuf,
    pub sqlite_path: PathBuf,
    pub duckdb_memory_limit_mb: u32,
    pub duckdb_threads: Option<u16>,
    profile: StorageProfile,
    protected_roots: Vec<PathBuf>,
    /// False when no platform data folder was found: dev and test then refuse everything.
    production_located: bool,
}

impl StorageConfig {
    /// Legacy compatibility constructor (SPEC-0027 §4.1): the standard layout under the
    /// profile of `SENTINEL_PROFILE`, falling back to `Test` when the variable is invalid.
    /// An unset variable resolves `Prod` in a release build and `Dev` in a debug build, so
    /// a debug build pointed at the production folder is refused when it opens a store.
    /// New code uses [`Self::for_profile`], [`Self::for_test`] or [`Self::for_desktop`].
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        Self::for_profile(legacy_profile(StorageProfile::from_env()), data_root)
    }

    /// The standard layout (`analytical.duckdb`, `parquet/`, `state.sqlite3`) and a 256 MB
    /// DuckDB limit under `profile`. The production folders are always protected.
    pub fn for_profile(profile: StorageProfile, data_root: impl Into<PathBuf>) -> Self {
        Self::layout(profile, data_root.into(), &local_data_dirs())
    }

    /// `Prod` at the first production root.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`] when no platform data folder is known.
    pub fn production() -> Result<Self, StorageError> {
        let dirs = local_data_dirs();
        let first = first_dir(&dirs)?;
        Ok(Self::layout(
            StorageProfile::Prod,
            first.join(PROD_DIR_NAME),
            &dirs,
        ))
    }

    /// `Dev` at `<first local data folder>/dev.sentinel.devprofile/<slot>`.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`] when `slot` does not match `^[a-z0-9][a-z0-9-]{0,63}$`
    /// or no platform data folder is known.
    pub fn dev(slot: &str) -> Result<Self, StorageError> {
        if !valid_slot(slot) {
            return Err(StorageError::InvalidInput(
                "dev slot must match ^[a-z0-9][a-z0-9-]{0,63}$",
            ));
        }
        let dirs = local_data_dirs();
        let first = first_dir(&dirs)?;
        Ok(Self::layout(
            StorageProfile::Dev,
            first.join(DEV_DIR_NAME).join(slot),
            &dirs,
        ))
    }

    /// `Test` at `dir`; callers pass a temporary folder.
    pub fn for_test(dir: impl Into<PathBuf>) -> Self {
        Self::for_profile(StorageProfile::Test, dir)
    }

    /// The desktop composition root's config (SPEC-0027 Amendment A3). The profile is
    /// [`StorageProfile::from_env`]. `Prod` resolves [`Self::production`]. `Dev` resolves
    /// [`Self::dev`] with `SENTINEL_DEV_SLOT` when set, else
    /// [`dev_slot_for_checkout`]`(checkout)` when `checkout` is given, else `"default"`.
    /// Reads the environment only and touches no file; opening a store runs
    /// [`Self::verify_isolation`].
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`] for an invalid `SENTINEL_PROFILE` or
    /// `SENTINEL_DEV_SLOT`, or when no platform data folder is known;
    /// [`StorageError::ProfileRefused`] for the `Test` profile.
    pub fn for_desktop(checkout: Option<&Path>) -> Result<Self, StorageError> {
        let profile = StorageProfile::from_env()?;
        let slot = match std::env::var_os("SENTINEL_DEV_SLOT") {
            None => None,
            Some(value) => Some(value.into_string().map_err(|_| {
                StorageError::InvalidInput("SENTINEL_DEV_SLOT must match ^[a-z0-9][a-z0-9-]{0,63}$")
            })?),
        };
        Self::for_desktop_with(profile, slot.as_deref(), checkout, &local_data_dirs())
    }

    /// The pure logic of [`Self::for_desktop`] with the environment passed in, so tests
    /// need no process environment. `local_dirs` replaces the platform data folders for
    /// the data root; every real production root stays protected in addition to those of
    /// `local_dirs`. Not a stable API.
    ///
    /// # Errors
    ///
    /// As [`Self::for_desktop`].
    #[doc(hidden)]
    pub fn for_desktop_with(
        profile: StorageProfile,
        slot_env: Option<&str>,
        checkout: Option<&Path>,
        local_dirs: &[PathBuf],
    ) -> Result<Self, StorageError> {
        let data_root = match profile {
            StorageProfile::Test => {
                return Err(StorageError::ProfileRefused(
                    "the desktop never runs the test profile".to_owned(),
                ))
            }
            StorageProfile::Prod => first_dir(local_dirs)?.join(PROD_DIR_NAME),
            StorageProfile::Dev => {
                let slot = match (slot_env, checkout) {
                    (Some(slot), _) if valid_slot(slot) => slot.to_owned(),
                    (Some(_), _) => {
                        return Err(StorageError::InvalidInput(
                            "SENTINEL_DEV_SLOT must match ^[a-z0-9][a-z0-9-]{0,63}$",
                        ))
                    }
                    (None, Some(checkout)) => dev_slot_for_checkout(checkout),
                    (None, None) => "default".to_owned(),
                };
                first_dir(local_dirs)?.join(DEV_DIR_NAME).join(slot)
            }
        };
        let mut config = Self::for_profile(profile, data_root);
        for dir in local_dirs {
            config = config.with_extra_protected_root(dir.join(PROD_DIR_NAME));
        }
        Ok(config)
    }

    /// Adds a protected root. Additive only: the production roots always stay.
    #[must_use]
    pub fn with_extra_protected_root(mut self, root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        if !self.protected_roots.contains(&root) {
            self.protected_roots.push(root);
        }
        self
    }

    #[must_use]
    pub fn profile(&self) -> StorageProfile {
        self.profile
    }

    #[must_use]
    pub fn protected_roots(&self) -> &[PathBuf] {
        &self.protected_roots
    }

    /// Fails for `Dev`/`Test` when any of `data_root`, `duckdb_path`, `parquet_root` or
    /// `sqlite_path` is `Inside` or `Unresolvable` (§4.2) with respect to any protected
    /// root, or when the production folder cannot be located. Always `Ok` for `Prod`.
    /// Never touches the disk except stat/canonicalize.
    ///
    /// # Errors
    ///
    /// [`StorageError::ProfileRefused`], naming the field, the path and the root.
    pub fn verify_isolation(&self) -> Result<(), StorageError> {
        if self.profile == StorageProfile::Prod {
            return Ok(());
        }
        let profile = self.profile;
        if !self.production_located {
            return Err(StorageError::ProfileRefused(
                "cannot locate the production data folder to guard it".to_owned(),
            ));
        }
        // The stores work on the configured paths lexically (parents, companions such as
        // `-wal`, the derived `backups/`), so a path must mean what it says: no `.` or `..`
        // anywhere, and a file or folder name at the end (review ISO-1).
        let configured = [
            ("data_root", &self.data_root),
            ("duckdb_path", &self.duckdb_path),
            ("parquet_root", &self.parquet_root),
            ("sqlite_path", &self.sqlite_path),
        ];
        for (field, path) in configured {
            let plain = path
                .components()
                .all(|part| !matches!(part, Component::ParentDir | Component::CurDir));
            let named = matches!(path.components().next_back(), Some(Component::Normal(_)));
            if !plain || !named {
                return Err(StorageError::ProfileRefused(format!(
                    "{profile} profile refused: {field}={} must be a plain path ending in a file or folder name",
                    path.display()
                )));
            }
        }
        // The derived backup root is guarded too: its sets and restore folders are written,
        // renamed and pruned.
        let backups = backup_root(&self.sqlite_path);
        let mut fields: Vec<(&str, &Path)> = configured
            .iter()
            .map(|&(field, path)| (field, path.as_path()))
            .collect();
        fields.push(("backup_root", backups.as_path()));
        let candidates: Vec<_> = fields
            .iter()
            .map(|&(field, path)| (field, path, path_guard::canonical(path)))
            .collect();
        for root in &self.protected_roots {
            let resolved = path_guard::Resolved::new(root);
            for (field, path, candidate) in &candidates {
                let location = match (&resolved, candidate) {
                    (Err(_), _) => {
                        Location::Unresolvable("the production data folder cannot be resolved")
                    }
                    (Ok(_), Err(reason)) => Location::Unresolvable(reason),
                    (Ok(resolved), Ok(candidate)) => resolved.locate(candidate),
                };
                let (path, root) = (path.display(), root.display());
                match location {
                    Location::Outside => {}
                    Location::Inside => {
                        return Err(StorageError::ProfileRefused(format!(
                            "{profile} profile refused: {field}={path} is inside the production data folder {root}"
                        )))
                    }
                    Location::Unresolvable(reason) => {
                        return Err(StorageError::ProfileRefused(format!(
                            "{profile} profile refused: {field}={path} cannot be told apart from the production data folder {root} ({reason})"
                        )))
                    }
                }
            }
        }
        Ok(())
    }

    fn layout(profile: StorageProfile, data_root: PathBuf, local_dirs: &[PathBuf]) -> Self {
        let mut protected_roots: Vec<PathBuf> = Vec::new();
        for dir in local_dirs {
            let root = dir.join(PROD_DIR_NAME);
            if !protected_roots.contains(&root) {
                protected_roots.push(root);
            }
        }
        Self {
            duckdb_path: data_root.join("analytical.duckdb"),
            parquet_root: data_root.join("parquet"),
            sqlite_path: data_root.join("state.sqlite3"),
            data_root,
            duckdb_memory_limit_mb: DEFAULT_DUCKDB_MEMORY_LIMIT_MB,
            duckdb_threads: None,
            profile,
            protected_roots,
            production_located: !local_dirs.is_empty(),
        }
    }
}

/// The fail-closed fallback of the legacy constructor: an invalid `SENTINEL_PROFILE`
/// resolves `Test`, which can never open the production folder.
fn legacy_profile(parsed: Result<StorageProfile, StorageError>) -> StorageProfile {
    parsed.unwrap_or(StorageProfile::Test)
}

fn first_dir(dirs: &[PathBuf]) -> Result<&PathBuf, StorageError> {
    dirs.first().ok_or(StorageError::InvalidInput(
        "cannot locate the platform local data folder",
    ))
}

/// `^[a-z0-9][a-z0-9-]{0,63}$`
pub(crate) fn valid_slot(slot: &str) -> bool {
    let bytes = slot.as_bytes();
    (1..=64).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The per-checkout dev slot `<name>-<hex8>` (SPEC-0027 Amendment A3).
///
/// `name` is the last component of `checkout`, lowercased, with every char outside
/// `[a-z0-9-]` replaced by `-`, leading `-` removed, cut to 40 chars, and `"checkout"` if
/// empty. `hex8` is the first 8 lowercase hex chars of SHA-256 over the UTF-8 of the
/// lowercased path as passed (no canonicalization). The result always matches the slot
/// pattern `^[a-z0-9][a-z0-9-]{0,63}$`.
#[must_use]
pub fn dev_slot_for_checkout(checkout: &Path) -> String {
    let last = checkout
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let replaced: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let mut name: String = replaced.trim_start_matches('-').chars().take(40).collect();
    if name.is_empty() {
        name.push_str("checkout");
    }
    let digest = Sha256::digest(checkout.to_string_lossy().to_lowercase().as_bytes());
    name.push('-');
    for byte in &digest[..4] {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// Paths for analytical consumers. Open the database in read-only mode and
/// access Parquet files only through read handles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlyStoragePaths {
    pub duckdb_path: PathBuf,
    pub parquet_root: PathBuf,
}

pub(crate) fn ensure_parent(path: &Path) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_fallback_maps_a_parse_error_to_test() {
        let invalid = StorageProfile::parse(Some("production"), true);
        assert!(invalid.is_err());
        assert_eq!(legacy_profile(invalid), StorageProfile::Test);
        assert_eq!(
            legacy_profile(StorageProfile::parse(None, false)),
            StorageProfile::Prod
        );
        assert_eq!(
            legacy_profile(StorageProfile::parse(None, true)),
            StorageProfile::Dev
        );
    }

    #[test]
    fn slot_pattern() {
        for good in ["a", "0", "sentinel-58f2d56c", &"a".repeat(64)] {
            assert!(valid_slot(good), "{good}");
        }
        for bad in ["", "-a", "A", "a b", "a_b", &"a".repeat(65), "é"] {
            assert!(!valid_slot(bad), "{bad}");
        }
    }

    #[test]
    fn empty_local_dirs_fail_closed() {
        let config = StorageConfig::layout(StorageProfile::Dev, PathBuf::from("/x"), &[]);
        assert!(matches!(
            config.verify_isolation(),
            Err(StorageError::ProfileRefused(message)) if message.contains("cannot locate")
        ));
        let prod = StorageConfig::layout(StorageProfile::Prod, PathBuf::from("/x"), &[]);
        assert!(prod.verify_isolation().is_ok());
    }
}
