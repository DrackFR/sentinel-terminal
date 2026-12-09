//! Storage profiles, keyring names and the platform data folders (SPEC-0027 §4.1).

use std::fmt;
use std::path::PathBuf;

use crate::StorageError;

/// Production data folder name; equals the Tauri `identifier` (drift-tested).
pub const PROD_DIR_NAME: &str = "dev.sentinel.terminal";
/// Parent folder of every dev slot, next to the production folder.
pub const DEV_DIR_NAME: &str = "dev.sentinel.devprofile";

const VAULT_ACCOUNT: &str = "byok-vault-master";

/// Which data a process may touch. Only `Prod` may open the production data folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageProfile {
    Prod,
    Dev,
    Test,
}

/// One exact OS credential-store item. Adapters never enumerate with wildcards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyringEntry {
    pub service: &'static str,
    pub account: &'static str,
}

impl StorageProfile {
    /// Pure parser. `value` is the raw `SENTINEL_PROFILE`; `debug_build` is
    /// `cfg!(debug_assertions)`. ASCII whitespace is trimmed and ASCII case folded; an unset
    /// or empty value is `Dev` in a debug build and `Prod` in a release build.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`] for any other value than `prod`, `dev` or `test`.
    pub fn parse(value: Option<&str>, debug_build: bool) -> Result<Self, StorageError> {
        let value = value.map_or("", |value| value.trim_ascii());
        if value.is_empty() {
            return Ok(if debug_build { Self::Dev } else { Self::Prod });
        }
        match value.to_ascii_lowercase().as_str() {
            "prod" => Ok(Self::Prod),
            "dev" => Ok(Self::Dev),
            "test" => Ok(Self::Test),
            _ => Err(StorageError::InvalidInput(
                "SENTINEL_PROFILE must be prod, dev or test",
            )),
        }
    }

    /// [`Self::parse`] over the process `SENTINEL_PROFILE` and `cfg!(debug_assertions)`.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`] for a non-UTF-8 or unknown value.
    pub fn from_env() -> Result<Self, StorageError> {
        match std::env::var_os("SENTINEL_PROFILE") {
            None => Self::parse(None, cfg!(debug_assertions)),
            Some(value) => {
                let value = value.into_string().map_err(|_| {
                    StorageError::InvalidInput("SENTINEL_PROFILE must be prod, dev or test")
                })?;
                Self::parse(Some(&value), cfg!(debug_assertions))
            }
        }
    }

    /// The OS credential-store service of this profile. No service is a prefix of another.
    #[must_use]
    pub const fn keyring_service(self) -> &'static str {
        match self {
            Self::Prod => "dev.sentinel.terminal",
            Self::Dev => "dev.sentinel.devprofile",
            Self::Test => "dev.sentinel.testprofile",
        }
    }

    /// The exact credential-store item of the vault key material.
    #[must_use]
    pub const fn vault_keyring_entry(self) -> KeyringEntry {
        KeyringEntry {
            service: self.keyring_service(),
            account: VAULT_ACCOUNT,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Prod => "prod",
            Self::Dev => "dev",
            Self::Test => "test",
        }
    }
}

impl fmt::Display for StorageProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The platform local-data folders, from the environment, in order (§4.1). Relative
/// values are ignored and duplicates removed.
pub(crate) fn local_data_dirs() -> Vec<PathBuf> {
    local_data_dirs_from(|name| std::env::var_os(name))
}

fn local_data_dirs_from(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let path = |name: &str| var(name).map(PathBuf::from);
    let mut candidates: Vec<Option<PathBuf>> = Vec::new();
    if cfg!(windows) {
        let profile = path("USERPROFILE");
        candidates.push(path("LOCALAPPDATA"));
        candidates.push(
            profile
                .as_ref()
                .map(|home| home.join("AppData").join("Local")),
        );
        candidates.push(path("APPDATA"));
        candidates.push(profile.map(|home| home.join("AppData").join("Roaming")));
    } else if cfg!(target_os = "macos") {
        candidates.push(path("HOME").map(|home| home.join("Library").join("Application Support")));
    } else {
        let xdg = path("XDG_DATA_HOME").filter(|dir| dir.is_absolute());
        candidates.push(xdg.or_else(|| path("HOME").map(|home| home.join(".local").join("share"))));
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    for candidate in candidates.into_iter().flatten() {
        if !candidate.is_absolute() {
            continue;
        }
        let key = fold(&candidate);
        if !dirs.iter().any(|dir| fold(dir) == key) {
            dirs.push(candidate);
        }
    }
    dirs
}

/// Comparison key for duplicate removal: case-insensitive where the file system is.
fn fold(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(any(windows, target_os = "macos")) {
        text.to_lowercase()
    } else {
        text.into_owned()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    #[test]
    fn relative_and_duplicate_candidates_are_dropped() {
        #[cfg(windows)]
        {
            let env = |name: &str| -> Option<OsString> {
                match name {
                    "LOCALAPPDATA" => Some(r"C:\Users\u\AppData\Local".into()),
                    "USERPROFILE" => Some(r"C:\Users\U".into()),
                    "APPDATA" => Some(r"relative\Roaming".into()),
                    _ => None,
                }
            };
            let dirs = local_data_dirs_from(env);
            assert_eq!(
                dirs,
                vec![
                    PathBuf::from(r"C:\Users\u\AppData\Local"),
                    PathBuf::from(r"C:\Users\U\AppData\Roaming"),
                ]
            );
        }
        #[cfg(not(windows))]
        {
            let env = |name: &str| -> Option<OsString> {
                match name {
                    "HOME" => Some("/home/u".into()),
                    "XDG_DATA_HOME" => Some("relative".into()),
                    _ => None,
                }
            };
            let dirs = local_data_dirs_from(env);
            assert_eq!(dirs.len(), 1);
            assert!(dirs[0].is_absolute());
        }
        assert!(local_data_dirs_from(|_| None).is_empty());
    }
}
