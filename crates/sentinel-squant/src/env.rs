//! `uv` provisioning of Python environments.
//!
//! An env is built from a pinned uv project (`pyproject.toml` + committed `uv.lock`) with
//! `uv sync --frozen` into `<envs_root>/<env name>`, where the env name is the profile for the
//! SQuant project (`core`, `notebook`) and `<project id>-<profile>` for an external project
//! (e.g. a document-extraction project depending on `squant` by path). A marker file records
//! the lock hash, so an env is `Ready` only while it matches the committed lock. Provisioning
//! first tries `--offline` (everything cached → no network) and falls back to an online sync.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncBufReadExt;

use crate::SQuantError;

/// Python version every env is built with.
pub const PYTHON_VERSION: &str = "3.12";
/// Marker written into a provisioned env.
pub const MARKER: &str = "squant-env.json";

/// A uv project to provision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PythonProject {
    /// `python/squant` (the SDK itself).
    Squant {
        /// Project directory (holds `pyproject.toml` and `uv.lock`).
        dir: PathBuf,
    },
    /// Another uv project (e.g. `python/sentinel_extract`, depending on `squant` by path).
    External {
        /// `^[a-z][a-z0-9_-]{0,31}$`; prefixes its env names.
        id: String,
        /// Project directory.
        dir: PathBuf,
    },
}

impl PythonProject {
    /// Project directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        match self {
            Self::Squant { dir } | Self::External { dir, .. } => dir,
        }
    }

    /// Stable id (`squant` or the external id).
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Squant { .. } => "squant",
            Self::External { id, .. } => id,
        }
    }
}

/// A named set of extras of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// `^[a-z][a-z0-9_]{0,15}$`.
    pub name: String,
    /// `[project.optional-dependencies]` groups to install.
    pub extras: Vec<String>,
}

impl Profile {
    /// SQuant `core`: numpy, pandas, polars, pyarrow, duckdb, scipy, statsmodels,
    /// scikit-learn, plotly.
    #[must_use]
    pub fn core() -> Self {
        Self {
            name: "core".into(),
            extras: Vec::new(),
        }
    }

    /// SQuant `notebook`: core + Jupyter server/lab, kernel, widgets, voila, jupytext.
    #[must_use]
    pub fn notebook() -> Self {
        Self {
            name: "notebook".into(),
            extras: vec!["notebook".into()],
        }
    }

    /// A SQuant profile by name.
    #[must_use]
    pub fn by_name(name: &str) -> Option<Self> {
        match name {
            "core" => Some(Self::core()),
            "notebook" => Some(Self::notebook()),
            _ => None,
        }
    }
}

fn valid_name(s: &str, max: usize) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= max
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// What [`UvProvisioner::status`] reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum EnvState {
    /// No env yet.
    Missing,
    /// An env exists but was built from another lock.
    Stale,
    /// Ready to run.
    Ready {
        /// Interpreter.
        python: PathBuf,
        /// When it was built (RFC 3339).
        installed_at: String,
    },
}

/// The marker of a provisioned env.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvMarker {
    /// Project id.
    pub project: String,
    /// Profile.
    pub profile: Profile,
    /// SHA-256 (hex) of the `uv.lock` the env was synced from.
    pub lock_sha256: String,
    /// RFC 3339.
    pub installed_at: String,
    /// `uv --version`.
    pub uv_version: String,
    /// Whether the last sync ran fully offline.
    pub offline: bool,
}

/// A ready env.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledEnv {
    /// Env directory.
    pub dir: PathBuf,
    /// Interpreter.
    pub python: PathBuf,
    /// Marker.
    pub marker: EnvMarker,
}

/// Progress of a provisioning run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProvisionEvent {
    /// `offline`, `online`, `resolve`, `download`, `install`, `done`.
    pub phase: String,
    /// Estimated percent (0..=100).
    pub pct: u8,
    /// Last uv line (trimmed, ≤ 200 chars).
    pub message: String,
}

/// Runs `uv` to build envs under one root.
#[derive(Debug, Clone)]
pub struct UvProvisioner {
    uv: Option<PathBuf>,
    envs_root: PathBuf,
    cache_dir: Option<PathBuf>,
}

/// Locates `uv`: `SENTINEL_UV`, then `PATH`.
#[must_use]
pub fn find_uv() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SENTINEL_UV").map(PathBuf::from) {
        if p.is_file() {
            return Some(p);
        }
    }
    let exe = if cfg!(windows) { "uv.exe" } else { "uv" };
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join(exe))
            .find(|p| p.is_file())
    })
}

/// Interpreter of an env directory.
#[must_use]
pub fn env_python(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join("Scripts").join("python.exe")
    } else {
        dir.join("bin").join("python")
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl UvProvisioner {
    /// A provisioner building envs under `envs_root` with the given `uv` (or none found).
    #[must_use]
    pub fn new(uv: Option<PathBuf>, envs_root: PathBuf) -> Self {
        Self {
            uv,
            envs_root,
            cache_dir: None,
        }
    }

    /// Uses a private uv cache (tests); the default is uv's shared user cache.
    #[must_use]
    pub fn with_cache_dir(mut self, dir: PathBuf) -> Self {
        self.cache_dir = Some(dir);
        self
    }

    /// The `uv` binary, when found.
    #[must_use]
    pub fn uv(&self) -> Option<&Path> {
        self.uv.as_deref()
    }

    /// Env directory of a project/profile.
    ///
    /// # Errors
    ///
    /// [`SQuantError::Invalid`] for a bad project id or profile name.
    pub fn env_dir(
        &self,
        project: &PythonProject,
        profile: &Profile,
    ) -> Result<PathBuf, SQuantError> {
        if !valid_name(&profile.name, 16) || !valid_name(project.id(), 32) {
            return Err(SQuantError::Invalid(
                "bad project id or profile name".into(),
            ));
        }
        Ok(match project {
            PythonProject::Squant { .. } => self.envs_root.join(&profile.name),
            PythonProject::External { id, .. } => {
                self.envs_root.join(format!("{id}-{}", profile.name))
            }
        })
    }

    fn lock_hash(project: &PythonProject) -> Result<String, SQuantError> {
        let lock = std::fs::read(project.dir().join("uv.lock"))
            .map_err(|e| SQuantError::io("read uv.lock", e))?;
        Ok(sha256_hex(&lock))
    }

    /// Cheap status check (reads the marker and the lock; never runs uv). Blocking I/O.
    ///
    /// # Errors
    ///
    /// [`SQuantError::Invalid`] (names) or an I/O error reading `uv.lock`.
    pub fn status(
        &self,
        project: &PythonProject,
        profile: &Profile,
    ) -> Result<EnvState, SQuantError> {
        let dir = self.env_dir(project, profile)?;
        let python = env_python(&dir);
        let Ok(text) = std::fs::read_to_string(dir.join(MARKER)) else {
            return Ok(if python.exists() {
                EnvState::Stale
            } else {
                EnvState::Missing
            });
        };
        let Ok(marker) = serde_json::from_str::<EnvMarker>(&text) else {
            return Ok(EnvState::Stale);
        };
        if marker.lock_sha256 != Self::lock_hash(project)?
            || marker.profile != *profile
            || !python.exists()
        {
            return Ok(EnvState::Stale);
        }
        Ok(EnvState::Ready {
            python,
            installed_at: marker.installed_at,
        })
    }

    /// The ready env, without provisioning.
    ///
    /// # Errors
    ///
    /// [`SQuantError::EnvNotReady`] when missing or stale.
    pub fn ready(
        &self,
        project: &PythonProject,
        profile: &Profile,
    ) -> Result<InstalledEnv, SQuantError> {
        let dir = self.env_dir(project, profile)?;
        match self.status(project, profile)? {
            EnvState::Ready { python, .. } => {
                let text = std::fs::read_to_string(dir.join(MARKER))
                    .map_err(|e| SQuantError::io("read env marker", e))?;
                let marker = serde_json::from_str(&text)
                    .map_err(|e| SQuantError::Provision(e.to_string()))?;
                Ok(InstalledEnv {
                    dir,
                    python,
                    marker,
                })
            }
            _ => Err(SQuantError::EnvNotReady(profile.name.clone())),
        }
    }

    /// Builds (or refreshes) an env: `uv sync --frozen` offline first, then online.
    /// `progress` receives every parsed uv line.
    ///
    /// # Errors
    ///
    /// [`SQuantError::UvMissing`], or [`SQuantError::Provision`] with uv's last lines.
    pub async fn provision(
        &self,
        project: &PythonProject,
        profile: &Profile,
        progress: impl Fn(ProvisionEvent) + Send + Sync,
    ) -> Result<InstalledEnv, SQuantError> {
        let uv = self.uv.clone().ok_or(SQuantError::UvMissing)?;
        let dir = self.env_dir(project, profile)?;
        let project_c = project.clone();
        let lock_sha256 = tokio::task::spawn_blocking(move || Self::lock_hash(&project_c))
            .await
            .map_err(|e| SQuantError::Provision(e.to_string()))??;
        tokio::fs::create_dir_all(&self.envs_root)
            .await
            .map_err(|e| SQuantError::io("create envs root", e))?;
        let uv_version = self.uv_version(&uv).await.unwrap_or_default();
        progress(ProvisionEvent {
            phase: "offline".into(),
            pct: 2,
            message: "trying the local uv cache".into(),
        });
        let offline = match self
            .sync(&uv, project, profile, &dir, true, &progress)
            .await
        {
            Ok(()) => true,
            Err(offline_err) => {
                tracing::debug!(error = %offline_err, "offline sync failed; syncing online");
                progress(ProvisionEvent {
                    phase: "online".into(),
                    pct: 5,
                    message: "downloading packages".into(),
                });
                self.sync(&uv, project, profile, &dir, false, &progress)
                    .await?;
                false
            }
        };
        let python = env_python(&dir);
        if !python.exists() {
            return Err(SQuantError::Provision(
                "uv finished but no interpreter was created".into(),
            ));
        }
        let marker = EnvMarker {
            project: project.id().to_owned(),
            profile: profile.clone(),
            lock_sha256,
            installed_at: jiff::Timestamp::now().to_string(),
            uv_version,
            offline,
        };
        let text = serde_json::to_vec_pretty(&marker)
            .map_err(|e| SQuantError::Provision(e.to_string()))?;
        tokio::fs::write(dir.join(MARKER), text)
            .await
            .map_err(|e| SQuantError::io("write env marker", e))?;
        progress(ProvisionEvent {
            phase: "done".into(),
            pct: 100,
            message: if offline {
                "ready (from the local cache)".into()
            } else {
                "ready".into()
            },
        });
        Ok(InstalledEnv {
            dir,
            python,
            marker,
        })
    }

    async fn uv_version(&self, uv: &Path) -> Option<String> {
        let out = tokio::process::Command::new(uv)
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .await
            .ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    async fn sync(
        &self,
        uv: &Path,
        project: &PythonProject,
        profile: &Profile,
        dir: &Path,
        offline: bool,
        progress: &(impl Fn(ProvisionEvent) + Send + Sync),
    ) -> Result<(), SQuantError> {
        let mut cmd = tokio::process::Command::new(uv);
        cmd.arg("sync").arg("--project").arg(project.dir()).args([
            "--frozen",
            "--no-dev",
            "--compile-bytecode",
            "--color",
            "never",
            "--python",
            PYTHON_VERSION,
        ]);
        for extra in &profile.extras {
            cmd.args(["--extra", extra]);
        }
        if offline {
            cmd.arg("--offline");
        }
        cmd.env("UV_PROJECT_ENVIRONMENT", dir)
            .env_remove("VIRTUAL_ENV")
            .env_remove("UV_SYSTEM_PYTHON")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cache) = &self.cache_dir {
            cmd.env("UV_CACHE_DIR", cache);
        }
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd
            .spawn()
            .map_err(|e| SQuantError::Provision(format!("cannot run uv: {e}")))?;
        let Some(stderr) = child.stderr.take() else {
            return Err(SQuantError::Provision("uv stderr not piped".into()));
        };
        let mut lines = tokio::io::BufReader::new(stderr).lines();
        let mut tail: Vec<String> = Vec::new();
        let mut parser = ProgressParser::default();
        while let Ok(Some(line)) = lines.next_line().await {
            let line = line.trim().to_owned();
            if line.is_empty() {
                continue;
            }
            if let Some(event) = parser.feed(&line) {
                progress(event);
            }
            tail.push(line);
            if tail.len() > 12 {
                tail.remove(0);
            }
        }
        let status = child
            .wait()
            .await
            .map_err(|e| SQuantError::Provision(format!("uv: {e}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(SQuantError::Provision(tail.join(" | ")))
        }
    }
}

/// Turns uv's stderr lines into coarse progress.
#[derive(Debug, Default)]
pub struct ProgressParser {
    total: Option<u64>,
    installed: u64,
    last_pct: u8,
}

fn first_number(line: &str) -> Option<u64> {
    line.split_whitespace().find_map(|w| w.parse::<u64>().ok())
}

impl ProgressParser {
    /// One line → an event (or `None` for noise).
    pub fn feed(&mut self, line: &str) -> Option<ProvisionEvent> {
        let mut message: String = line.chars().take(200).collect();
        let (phase, pct) = if line.starts_with("Resolved") {
            self.total = first_number(line);
            ("resolve", 10)
        } else if line.starts_with("Downloading") || line.starts_with("Downloaded") {
            ("download", 30)
        } else if line.starts_with("Prepared") {
            ("download", 60)
        } else if line.starts_with("Installed") || line.starts_with("Audited") {
            ("install", 95)
        } else if let Some(rest) = line.strip_prefix("+ ") {
            self.installed += 1;
            message = format!("installed {rest}");
            let pct = match self.total {
                Some(t) if t > 0 => 60 + (35 * self.installed.min(t) / t),
                _ => 70,
            };
            ("install", u8::try_from(pct).unwrap_or(95))
        } else if line.starts_with("Using") || line.starts_with("Creating") {
            ("resolve", 5)
        } else {
            return None;
        };
        // uv prints the summary line before the per-package lines: never go backwards.
        self.last_pct = self.last_pct.max(pct);
        Some(ProvisionEvent {
            phase: phase.into(),
            pct: self.last_pct,
            message,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn env_dirs_and_names() {
        let p = UvProvisioner::new(None, PathBuf::from("envs"));
        let sq = PythonProject::Squant {
            dir: "python/squant".into(),
        };
        assert_eq!(
            p.env_dir(&sq, &Profile::core()).unwrap(),
            PathBuf::from("envs").join("core")
        );
        let ext = PythonProject::External {
            id: "extract".into(),
            dir: "python/sentinel_extract".into(),
        };
        let docs = Profile {
            name: "docling".into(),
            extras: vec!["docling".into()],
        };
        assert_eq!(
            p.env_dir(&ext, &docs).unwrap(),
            PathBuf::from("envs").join("extract-docling")
        );
        let bad = PythonProject::External {
            id: "../x".into(),
            dir: ".".into(),
        };
        assert!(p.env_dir(&bad, &Profile::core()).is_err());
        assert_eq!(
            Profile::by_name("notebook").unwrap().extras,
            vec!["notebook"]
        );
    }

    #[test]
    fn status_follows_the_marker_and_the_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let project_dir = tmp.path().join("proj");
        std::fs::create_dir_all(&project_dir).unwrap();
        std::fs::write(project_dir.join("uv.lock"), b"lock-v1").unwrap();
        let project = PythonProject::Squant {
            dir: project_dir.clone(),
        };
        let p = UvProvisioner::new(None, tmp.path().join("envs"));
        assert_eq!(
            p.status(&project, &Profile::core()).unwrap(),
            EnvState::Missing
        );
        let dir = p.env_dir(&project, &Profile::core()).unwrap();
        let py = env_python(&dir);
        std::fs::create_dir_all(py.parent().unwrap()).unwrap();
        std::fs::write(&py, b"").unwrap();
        assert_eq!(
            p.status(&project, &Profile::core()).unwrap(),
            EnvState::Stale
        );
        let marker = EnvMarker {
            project: "squant".into(),
            profile: Profile::core(),
            lock_sha256: sha256_hex(b"lock-v1"),
            installed_at: "2026-12-10T00:00:00Z".into(),
            uv_version: "uv 0.13.13".into(),
            offline: true,
        };
        std::fs::write(dir.join(MARKER), serde_json::to_vec(&marker).unwrap()).unwrap();
        assert!(matches!(
            p.status(&project, &Profile::core()).unwrap(),
            EnvState::Ready { .. }
        ));
        assert!(p.ready(&project, &Profile::core()).is_ok());
        std::fs::write(project_dir.join("uv.lock"), b"lock-v2").unwrap();
        assert_eq!(
            p.status(&project, &Profile::core()).unwrap(),
            EnvState::Stale
        );
    }

    #[test]
    fn uv_lines_become_progress() {
        let mut parser = ProgressParser::default();
        assert_eq!(
            parser.feed("Resolved 40 packages in 12ms").unwrap().phase,
            "resolve"
        );
        assert_eq!(parser.feed("Prepared 40 packages in 3.1s").unwrap().pct, 60);
        let e = parser.feed("+ numpy==2.2.0").unwrap();
        assert_eq!(e.message, "installed numpy==2.2.0");
        assert!(e.pct >= 60);
        assert!(parser.feed("warning: something").is_none());
    }
}
