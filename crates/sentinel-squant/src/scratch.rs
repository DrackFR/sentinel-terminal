//! Per-project scratch store with quota (§4.10).
//!
//! Layout: `<squant_scratch>/<project_id | _session>/scratch.duckdb` + `artifacts/` (+ `tmp/`,
//! the worker's temporary directory). The Python side (`squant._scratch`, exported as `sq.scratch`) opens the scratch
//! DuckDB read-write with production attached `READ_ONLY` and refuses writes past the quota
//! with `ScratchQuotaExceeded` (an `OSError`); the host refuses to dispatch jobs of a project
//! whose scratch is already over quota.

use std::path::{Path, PathBuf};

use crate::SQuantError;

/// Scratch directory name used when a job has no project.
pub const SESSION_SCRATCH: &str = "_session";

/// Scratch store rooted at `squant_scratch`.
#[derive(Debug, Clone)]
pub struct ScratchStore {
    root: PathBuf,
    quota_bytes: u64,
}

/// Derives a stable project id (`^[a-z][a-z0-9_]{0,31}$`) from a project directory name.
#[must_use]
pub fn project_id_for(project_root: &Path) -> String {
    let name = project_root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let mut id: String = name
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !id.starts_with(|c: char| c.is_ascii_lowercase()) {
        id.insert(0, 'p');
    }
    id.truncate(32);
    id
}

fn valid_project_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

impl ScratchStore {
    /// Creates a store; `quota_bytes` applies to each project directory.
    #[must_use]
    pub const fn new(root: PathBuf, quota_bytes: u64) -> Self {
        Self { root, quota_bytes }
    }

    /// Quota per project in bytes.
    #[must_use]
    pub const fn quota_bytes(&self) -> u64 {
        self.quota_bytes
    }

    /// Creates (if needed) and returns the scratch directory of `project_id`.
    pub fn project_dir(&self, project_id: Option<&str>) -> Result<PathBuf, SQuantError> {
        let name = match project_id {
            Some(id) if valid_project_id(id) => id,
            Some(id) => return Err(SQuantError::InvalidIdentifier(id.to_owned())),
            None => SESSION_SCRATCH,
        };
        let dir = self.root.join(name);
        for sub in ["artifacts", "tmp"] {
            std::fs::create_dir_all(dir.join(sub))
                .map_err(|e| SQuantError::io("create scratch directory", e))?;
        }
        Ok(dir)
    }

    /// Bytes used by a project's scratch directory (recursive).
    #[must_use]
    pub fn usage_bytes(dir: &Path) -> u64 {
        let mut total = 0u64;
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                continue;
            };
            for entry in entries.flatten() {
                match entry.metadata() {
                    Ok(m) if m.is_dir() => stack.push(entry.path()),
                    Ok(m) => total = total.saturating_add(m.len()),
                    Err(_) => {}
                }
            }
        }
        total
    }

    /// Fails with [`SQuantError::ScratchQuotaExceeded`] when the project is over quota.
    pub fn check_quota(&self, project_id: Option<&str>) -> Result<u64, SQuantError> {
        let dir = self.project_dir(project_id)?;
        let used = Self::usage_bytes(&dir);
        if used > self.quota_bytes {
            return Err(SQuantError::ScratchQuotaExceeded {
                project: project_id.unwrap_or(SESSION_SCRATCH).to_owned(),
                used_bytes: used,
                quota_bytes: self.quota_bytes,
            });
        }
        Ok(used)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn project_ids_are_sanitized() {
        assert_eq!(project_id_for(Path::new("/p/My Project-1")), "my_project_1");
        assert_eq!(project_id_for(Path::new("/p/9lives")), "p9lives");
        assert!(project_id_for(Path::new(&"x".repeat(50))).len() <= 32);
    }

    #[test]
    fn quota_is_enforced() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ScratchStore::new(tmp.path().to_path_buf(), 1024);
        let dir = store.project_dir(Some("alpha")).unwrap();
        assert!(dir.join("artifacts").is_dir());
        assert_eq!(store.check_quota(Some("alpha")).unwrap(), 0);
        std::fs::write(dir.join("artifacts").join("blob"), vec![0u8; 2048]).unwrap();
        assert!(matches!(
            store.check_quota(Some("alpha")),
            Err(SQuantError::ScratchQuotaExceeded {
                used_bytes: 2048,
                ..
            })
        ));
        assert!(store.project_dir(Some("../etc")).is_err());
        assert!(store.project_dir(None).unwrap().ends_with(SESSION_SCRATCH));
    }
}
