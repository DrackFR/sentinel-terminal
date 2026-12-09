//! `uv` environment provisioner (§4.1, §4.5).
//!
//! Provisioning runs ONLY in the Rust host. Each [`EnvFingerprint`] materializes into
//! `<squant_home>/envs/<profile>-<first 16 hex>/` via `UV_PROJECT_ENVIRONMENT` +
//! `uv sync --frozen --no-dev --extra <layer>…`; environments are immutable once ready and
//! shared by every job naming the same fingerprint. After installation the licence gate
//! (`squant/_runtime/license_audit.py`, stdlib only) must report zero GPL/AGPL/LGPL packages
//! among core and layer packages; overlay packages only produce warnings.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::shm_bridge::hex;
use crate::SQuantError;

/// The squant `pyproject.toml`, embedded so layer names are validated without I/O.
const SQUANT_PYPROJECT: &str = include_str!("../../../python/squant/pyproject.toml");
/// Marker written last into a ready environment.
const MARKER: &str = "squant-env.json";
/// Name of the base (no extra) layer.
pub const CORE_LAYER: &str = "core";

/// Layered virtual-environment profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum VenvProfile {
    /// `venv-numpy2`: modern Arrow/DuckDB stack.
    Numpy2Default,
    /// `venv-numpy1`: optional legacy quant libraries (each still passes the licence gate).
    Numpy1Legacy,
}

impl VenvProfile {
    /// Directory / fingerprint tag.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Numpy2Default => "numpy2",
            Self::Numpy1Legacy => "numpy1",
        }
    }
}

fn valid_ident(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// Names an optional-dependency group of a project's `pyproject.toml`; `core` = base deps.
///
/// Validated against `^[a-z][a-z0-9_]{0,31}$` on construction and against the project's group
/// list when provisioning.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnvLayer(String);

impl EnvLayer {
    /// Validates the name pattern.
    pub fn new(name: impl Into<String>) -> Result<Self, SQuantError> {
        let name = name.into();
        if valid_ident(&name) {
            Ok(Self(name))
        } else {
            Err(SQuantError::InvalidEnvLayer(name))
        }
    }

    /// Validates the name pattern AND membership in the embedded squant group list.
    pub fn squant(name: impl Into<String>) -> Result<Self, SQuantError> {
        let layer = Self::new(name)?;
        let groups = optional_groups(SQUANT_PYPROJECT)?;
        if layer.0 == CORE_LAYER || groups.contains(&layer.0) {
            Ok(layer)
        } else {
            Err(SQuantError::InvalidEnvLayer(layer.0))
        }
    }

    /// The `core` layer.
    #[must_use]
    pub fn core() -> Self {
        Self(CORE_LAYER.to_owned())
    }

    /// Layer name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The exact `uv` version pinned by `python/squant/pyproject.toml`
/// (`[tool.uv] required-version = "==X.Y.Z"`).
pub fn required_uv_version() -> Result<String, SQuantError> {
    let table: toml::Table = SQUANT_PYPROJECT
        .parse()
        .map_err(|e| SQuantError::Provision(format!("invalid pyproject.toml: {e}")))?;
    let spec = table
        .get("tool")
        .and_then(|t| t.get("uv"))
        .and_then(|u| u.get("required-version"))
        .and_then(toml::Value::as_str)
        .ok_or_else(|| SQuantError::Provision("pyproject.toml does not pin uv".into()))?;
    spec.strip_prefix("==")
        .filter(|v| !v.is_empty() && !v.contains([',', '*', ' ']))
        .map(str::to_owned)
        .ok_or_else(|| SQuantError::Provision(format!("uv pin `{spec}` is not an exact `==` pin")))
}

/// Checks `uv --version` output (`uv 0.13.13 (…)`) against the pin.
pub fn check_uv_version(version_output: &str, required: &str) -> Result<(), SQuantError> {
    let found = version_output.split_whitespace().nth(1).unwrap_or_default();
    if found == required {
        Ok(())
    } else {
        Err(SQuantError::Provision(format!(
            "uv {found} does not match the pinned uv =={required} (python/squant/pyproject.toml)"
        )))
    }
}

/// Optional-dependency groups declared by the embedded squant `pyproject.toml`.
pub fn squant_layers() -> Result<BTreeSet<String>, SQuantError> {
    optional_groups(SQUANT_PYPROJECT)
}

fn optional_groups(pyproject: &str) -> Result<BTreeSet<String>, SQuantError> {
    let table: toml::Table = pyproject
        .parse()
        .map_err(|e| SQuantError::Provision(format!("invalid pyproject.toml: {e}")))?;
    Ok(table
        .get("project")
        .and_then(|p| p.get("optional-dependencies"))
        .and_then(toml::Value::as_table)
        .map(|t| t.keys().cloned().collect())
        .unwrap_or_default())
}

/// Which uv project to provision (SPEC-0013 R1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PythonProject {
    /// `python/squant`.
    Squant,
    /// An external uv project that depends on `squant` by path; own licence allowlist.
    External {
        /// `^[a-z][a-z0-9_]{0,31}$`.
        id: String,
        /// Project directory (contains `pyproject.toml` and `uv.lock`).
        dir: PathBuf,
        /// Licence allowlist TOML.
        allowlist: PathBuf,
    },
}

/// One provisioning request.
#[derive(Debug, Clone)]
pub struct ProvisionRequest {
    /// Project to provision.
    pub project: PythonProject,
    /// Profile.
    pub profile: VenvProfile,
    /// Optional-dependency groups to install on top of core.
    pub layers: BTreeSet<EnvLayer>,
    /// Hash-pinned project overlay (`requirements.lock` from `uv pip compile --generate-hashes`).
    pub overlay_lock: Option<PathBuf>,
    /// `true` => `uv --offline` (local cache / wheelhouse only).
    pub offline: bool,
}

/// SHA-256 over: project id ‖ uv.lock bytes ‖ profile ‖ sorted layers ‖ overlay lock bytes ‖
/// Python version (each field length-prefixed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EnvFingerprint(pub [u8; 32]);

impl EnvFingerprint {
    /// Full lowercase hex.
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    /// First 16 hex characters (directory suffix).
    #[must_use]
    pub fn short(&self) -> String {
        hex(&self.0[..8])
    }

    /// Parses 64 hex characters.
    pub fn from_hex(s: &str) -> Result<Self, SQuantError> {
        let bytes = s.as_bytes();
        if bytes.len() != 64 {
            return Err(SQuantError::InvalidIdentifier(s.to_owned()));
        }
        let mut out = [0u8; 32];
        for (i, pair) in bytes.chunks(2).enumerate() {
            let text = std::str::from_utf8(pair)
                .map_err(|_| SQuantError::InvalidIdentifier(s.to_owned()))?;
            out[i] = u8::from_str_radix(text, 16)
                .map_err(|_| SQuantError::InvalidIdentifier(s.to_owned()))?;
        }
        Ok(Self(out))
    }
}

impl fmt::Display for EnvFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Provisioning progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisionEvent {
    /// Resolving the lock.
    Resolving,
    /// Downloading packages.
    Downloading {
        /// Bytes or packages done (uv reports packages).
        done_bytes: u64,
        /// Total if known.
        total_bytes: Option<u64>,
    },
    /// Installing into the environment.
    Installing,
    /// A user-chosen overlay package carries a copyleft licence (recorded by SPEC-0016).
    LicenseWarning {
        /// Distribution name.
        package: String,
        /// Licence.
        license: String,
    },
    /// The environment is ready.
    Ready(EnvFingerprint),
}

/// Marker persisted in a ready environment.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct EnvMarker {
    fingerprint: String,
    profile: VenvProfile,
    project: String,
    layers: Vec<String>,
    ready: bool,
}

/// A ready, installed environment.
#[derive(Debug, Clone)]
pub struct InstalledEnv {
    /// Fingerprint.
    pub fingerprint: EnvFingerprint,
    /// Profile.
    pub profile: VenvProfile,
    /// Environment directory (`VIRTUAL_ENV`).
    pub dir: PathBuf,
    /// Interpreter to execute directly (so the spawned PID is the interpreter itself).
    pub interpreter: PathBuf,
    /// The venv's own `python` entry point (used as `__PYVENV_LAUNCHER__` on Windows).
    pub venv_python: PathBuf,
}

impl InstalledEnv {
    /// Looks up a ready environment by fingerprint under `<squant_home>/envs`.
    pub fn find(squant_home: &Path, fingerprint: &EnvFingerprint) -> Result<Self, SQuantError> {
        let envs = squant_home.join("envs");
        for tag in [VenvProfile::Numpy2Default, VenvProfile::Numpy1Legacy] {
            let dir = envs.join(format!("{}-{}", tag.tag(), fingerprint.short()));
            if let Some(env) = Self::load(&dir)? {
                if env.fingerprint == *fingerprint {
                    return Ok(env);
                }
            }
        }
        Err(SQuantError::EnvNotFound(fingerprint.to_hex()))
    }

    fn load(dir: &Path) -> Result<Option<Self>, SQuantError> {
        let Ok(text) = std::fs::read_to_string(dir.join(MARKER)) else {
            return Ok(None);
        };
        let marker: EnvMarker = serde_json::from_str(&text)
            .map_err(|e| SQuantError::Provision(format!("corrupt env marker: {e}")))?;
        if !marker.ready {
            return Ok(None);
        }
        let fingerprint = EnvFingerprint::from_hex(&marker.fingerprint)?;
        // Canonical, separator-consistent path: CPython compares it with `sys.prefix`.
        let dir = &dunce::canonicalize(dir)
            .map_err(|e| SQuantError::io("canonicalize environment directory", e))?;
        let venv_python = venv_python(dir);
        let interpreter = base_interpreter(dir).unwrap_or_else(|| venv_python.clone());
        Ok(Some(Self {
            fingerprint,
            profile: marker.profile,
            dir: dir.to_path_buf(),
            interpreter,
            venv_python,
        }))
    }
}

fn venv_python(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join("Scripts").join("python.exe")
    } else {
        dir.join("bin").join("python")
    }
}

/// On Windows the venv `python.exe` is a redirector that re-spawns the base interpreter (a
/// different PID, outside the worker's limits). Returns the base interpreter from
/// `pyvenv.cfg` so the sandbox can execute it directly with `__PYVENV_LAUNCHER__`.
fn base_interpreter(dir: &Path) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let cfg = std::fs::read_to_string(dir.join("pyvenv.cfg")).ok()?;
    let home = cfg.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "home").then(|| PathBuf::from(value.trim()))
    })?;
    let exe = home.join("python.exe");
    exe.is_file().then_some(exe)
}

/// Provisioner configuration.
#[derive(Debug, Clone)]
pub struct UvProvisionerConfig {
    /// Root for `envs/`.
    pub squant_home: PathBuf,
    /// The `python/squant` project directory (bundled resource in the desktop app).
    pub squant_project: PathBuf,
    /// Explicit `uv` executable; otherwise `SQUANT_UV`, then `PATH`.
    pub uv: Option<PathBuf>,
}

/// The `python/squant` directory of this source tree (dev, tests and CI).
#[must_use]
pub fn source_tree_squant_project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("python")
        .join("squant")
}

/// Locates `uv`: `SQUANT_UV`, then `PATH`.
pub fn find_uv() -> Result<PathBuf, SQuantError> {
    if let Some(explicit) = std::env::var_os("SQUANT_UV") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Ok(path);
        }
    }
    let exe = if cfg!(windows) { "uv.exe" } else { "uv" };
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join(exe))
        .find(|candidate| candidate.is_file())
        .ok_or(SQuantError::UvNotFound)
}

/// `uv`-backed provisioner of layered environments.
#[derive(Debug)]
pub struct UvProvisioner {
    home: PathBuf,
    squant_project: PathBuf,
    uv: PathBuf,
    serial: tokio::sync::Mutex<()>,
}

struct ResolvedProject {
    id: String,
    dir: PathBuf,
    allowlist: PathBuf,
    groups: BTreeSet<String>,
}

impl UvProvisioner {
    /// Creates a provisioner; fails with [`SQuantError::UvNotFound`] when `uv` is missing.
    pub fn new(config: UvProvisionerConfig) -> Result<Self, SQuantError> {
        let uv = match config.uv {
            Some(path) if path.is_file() => path,
            Some(_) => return Err(SQuantError::UvNotFound),
            None => find_uv()?,
        };
        Ok(Self {
            home: config.squant_home,
            squant_project: config.squant_project,
            uv,
            serial: tokio::sync::Mutex::new(()),
        })
    }

    /// `<squant_home>`.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    fn resolve(&self, project: &PythonProject) -> Result<ResolvedProject, SQuantError> {
        match project {
            PythonProject::Squant => Ok(ResolvedProject {
                id: "squant".into(),
                dir: self.squant_project.clone(),
                allowlist: self.squant_project.join("license-allowlist.toml"),
                groups: optional_groups(SQUANT_PYPROJECT)?,
            }),
            PythonProject::External { id, dir, allowlist } => {
                if !valid_ident(id) || id == "squant" {
                    return Err(SQuantError::InvalidIdentifier(id.clone()));
                }
                let text = std::fs::read_to_string(dir.join("pyproject.toml"))
                    .map_err(|e| SQuantError::io("read external pyproject.toml", e))?;
                if !allowlist.is_file() {
                    return Err(SQuantError::Provision(
                        "external project licence allowlist not found".into(),
                    ));
                }
                Ok(ResolvedProject {
                    id: id.clone(),
                    dir: dir.clone(),
                    allowlist: allowlist.clone(),
                    groups: optional_groups(&text)?,
                })
            }
        }
    }

    /// Computes the fingerprint of a request without installing anything.
    pub fn fingerprint(&self, req: &ProvisionRequest) -> Result<EnvFingerprint, SQuantError> {
        let project = self.resolve(&req.project)?;
        Self::fingerprint_of(&project, req)
    }

    fn fingerprint_of(
        project: &ResolvedProject,
        req: &ProvisionRequest,
    ) -> Result<EnvFingerprint, SQuantError> {
        for layer in &req.layers {
            if layer.as_str() != CORE_LAYER && !project.groups.contains(layer.as_str()) {
                return Err(SQuantError::InvalidEnvLayer(layer.as_str().to_owned()));
            }
        }
        let lock = std::fs::read(project.dir.join("uv.lock"))
            .map_err(|e| SQuantError::io("read uv.lock", e))?;
        let overlay = match &req.overlay_lock {
            Some(path) => {
                Some(std::fs::read(path).map_err(|e| SQuantError::io("read overlay lock", e))?)
            }
            None => None,
        };
        let python = std::fs::read_to_string(project.dir.join(".python-version"))
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();
        let mut h = Sha256::new();
        let mut field = |bytes: &[u8]| {
            h.update((bytes.len() as u64).to_le_bytes());
            h.update(bytes);
        };
        field(b"squant-env-v1");
        field(project.id.as_bytes());
        field(&lock);
        field(req.profile.tag().as_bytes());
        let layers: Vec<&str> = req
            .layers
            .iter()
            .map(EnvLayer::as_str)
            .filter(|l| *l != CORE_LAYER)
            .collect();
        field(&(layers.len() as u64).to_le_bytes());
        for layer in &layers {
            field(layer.as_bytes());
        }
        match &overlay {
            Some(bytes) => {
                field(b"overlay");
                field(bytes);
            }
            None => field(b"no-overlay"),
        }
        field(python.as_bytes());
        Ok(EnvFingerprint(h.finalize().into()))
    }

    /// Environment directory for a fingerprint.
    #[must_use]
    pub fn env_dir(&self, profile: VenvProfile, fingerprint: &EnvFingerprint) -> PathBuf {
        self.home
            .join("envs")
            .join(format!("{}-{}", profile.tag(), fingerprint.short()))
    }

    /// Provisions (or reuses) the environment of `req`.
    pub async fn provision(
        &self,
        req: ProvisionRequest,
        progress: mpsc::Sender<ProvisionEvent>,
    ) -> Result<EnvFingerprint, SQuantError> {
        let project = self.resolve(&req.project)?;
        if req.profile == VenvProfile::Numpy1Legacy && req.project == PythonProject::Squant {
            return Err(SQuantError::Unsupported(
                "the numpy1 legacy profile needs its own lock (later spec)".into(),
            ));
        }
        let fingerprint = Self::fingerprint_of(&project, &req)?;
        let dir = self.env_dir(req.profile, &fingerprint);
        let _serial = self.serial.lock().await;
        if let Some(env) = InstalledEnv::load(&dir)? {
            if env.fingerprint == fingerprint {
                let _ = progress.send(ProvisionEvent::Ready(fingerprint)).await;
                return Ok(fingerprint);
            }
        }
        if dir.exists() {
            remove_dir(&dir).await?;
        }
        tracing::info!(project = %project.id, fingerprint = %fingerprint.short(), "provisioning SQuant environment");
        if let Err(e) = self.install(&project, &req, &dir, &progress).await {
            let _ = remove_dir(&dir).await;
            return Err(e);
        }
        let marker = EnvMarker {
            fingerprint: fingerprint.to_hex(),
            profile: req.profile,
            project: project.id.clone(),
            layers: req.layers.iter().map(|l| l.as_str().to_owned()).collect(),
            ready: true,
        };
        let text = serde_json::to_string_pretty(&marker)
            .map_err(|e| SQuantError::Provision(e.to_string()))?;
        tokio::fs::write(dir.join(MARKER), text)
            .await
            .map_err(|e| SQuantError::io("write env marker", e))?;
        let _ = progress.send(ProvisionEvent::Ready(fingerprint)).await;
        Ok(fingerprint)
    }

    async fn install(
        &self,
        project: &ResolvedProject,
        req: &ProvisionRequest,
        dir: &Path,
        progress: &mpsc::Sender<ProvisionEvent>,
    ) -> Result<(), SQuantError> {
        let _ = progress.send(ProvisionEvent::Resolving).await;
        self.verify_uv_version().await?;
        let mut sync = self.uv_command(req.offline);
        sync.arg("sync")
            .arg("--project")
            .arg(&project.dir)
            .args(["--frozen", "--no-dev", "--color", "never"])
            .env("UV_PROJECT_ENVIRONMENT", dir);
        for layer in &req.layers {
            if layer.as_str() != CORE_LAYER {
                sync.args(["--extra", layer.as_str()]);
            }
        }
        run_uv(sync, progress).await?;

        let mut overlay_packages = HashSet::new();
        if let Some(lock) = &req.overlay_lock {
            let text = tokio::fs::read_to_string(lock)
                .await
                .map_err(|e| SQuantError::io("read overlay lock", e))?;
            overlay_packages = requirement_names(&text);
            let mut pip = self.uv_command(req.offline);
            pip.args([
                "pip",
                "install",
                "--require-hashes",
                "--no-deps",
                "--color",
                "never",
            ])
            .arg("--python")
            .arg(venv_python(dir))
            .arg("-r")
            .arg(lock);
            run_uv(pip, progress).await?;
        }

        let violations = self.audit(dir, &project.allowlist).await?;
        let mut fatal = None;
        for v in violations {
            if overlay_packages.contains(&normalize(&v.package)) {
                let _ = progress
                    .send(ProvisionEvent::LicenseWarning {
                        package: v.package,
                        license: v.license,
                    })
                    .await;
            } else if fatal.is_none() {
                fatal = Some(v);
            }
        }
        if let Some(v) = fatal {
            return Err(SQuantError::LicenseViolation {
                package: v.package,
                license: v.license,
            });
        }
        Ok(())
    }

    async fn verify_uv_version(&self) -> Result<(), SQuantError> {
        let required = required_uv_version()?;
        let output = tokio::process::Command::new(&self.uv)
            .arg("--version")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| SQuantError::io("run uv --version", e))?;
        check_uv_version(&String::from_utf8_lossy(&output.stdout), &required)
    }

    fn uv_command(&self, offline: bool) -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new(&self.uv);
        cmd.env_remove("VIRTUAL_ENV")
            .env("UV_NO_PROGRESS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if offline {
            cmd.arg("--offline").env("UV_PYTHON_DOWNLOADS", "never");
        }
        cmd
    }

    async fn audit(&self, env: &Path, allowlist: &Path) -> Result<Vec<Violation>, SQuantError> {
        let script = self
            .squant_project
            .join("src")
            .join("squant")
            .join("_runtime")
            .join("license_audit.py");
        let output = tokio::process::Command::new(venv_python(env))
            .arg("-I")
            .arg("-B")
            .arg(&script)
            .arg("--env")
            .arg(env)
            .arg("--allowlist")
            .arg(allowlist)
            .arg("--json")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| SQuantError::io("run licence audit", e))?;
        match output.status.code() {
            Some(0 | 1) => {}
            _ => {
                return Err(SQuantError::Provision(format!(
                    "licence audit failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )))
            }
        }
        let report: AuditReport = serde_json::from_slice(&output.stdout)
            .map_err(|e| SQuantError::Provision(format!("unreadable licence report: {e}")))?;
        Ok(report.violations)
    }

    /// Ready environments under `<squant_home>/envs`.
    pub fn installed(&self) -> Result<Vec<(VenvProfile, EnvFingerprint)>, SQuantError> {
        let envs = self.home.join("envs");
        let Ok(entries) = std::fs::read_dir(&envs) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            if let Some(env) = InstalledEnv::load(&entry.path())? {
                out.push((env.profile, env.fingerprint));
            }
        }
        out.sort_by_key(|(p, f)| (*p, f.0));
        Ok(out)
    }
}

#[derive(Debug, Deserialize)]
struct AuditReport {
    violations: Vec<Violation>,
}

#[derive(Debug, Deserialize)]
struct Violation {
    package: String,
    license: String,
}

async fn remove_dir(dir: &Path) -> Result<(), SQuantError> {
    match tokio::fs::remove_dir_all(dir).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(SQuantError::io("remove environment directory", e)),
    }
}

async fn run_uv(
    mut cmd: tokio::process::Command,
    progress: &mpsc::Sender<ProvisionEvent>,
) -> Result<(), SQuantError> {
    let mut child = cmd.spawn().map_err(|e| SQuantError::io("spawn uv", e))?;
    let mut tail: Vec<String> = Vec::new();
    if let Some(stderr) = child.stderr.take() {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim_start();
            let event = if trimmed.starts_with("Download") || trimmed.starts_with("Prepared") {
                Some(ProvisionEvent::Downloading {
                    done_bytes: leading_number(trimmed),
                    total_bytes: None,
                })
            } else if trimmed.starts_with("Install") || trimmed.starts_with("Uninstall") {
                Some(ProvisionEvent::Installing)
            } else {
                None
            };
            if let Some(event) = event {
                let _ = progress.send(event).await;
            }
            tail.push(line);
            if tail.len() > 20 {
                tail.remove(0);
            }
        }
    }
    let status = child
        .wait()
        .await
        .map_err(|e| SQuantError::io("wait for uv", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(SQuantError::Provision(format!(
            "uv exited with {status}: {}",
            tail.join(" | ")
        )))
    }
}

fn leading_number(line: &str) -> u64 {
    line.split_whitespace()
        .find_map(|w| w.parse::<u64>().ok())
        .unwrap_or(0)
}

/// PEP 503 normalized distribution name.
fn normalize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut sep = false;
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            sep = true;
        } else {
            if sep && !out.is_empty() {
                out.push('-');
            }
            sep = false;
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// Distribution names listed by a `requirements.lock`.
fn requirement_names(text: &str) -> HashSet<String> {
    text.lines()
        .map(str::trim_start)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('-'))
        .filter_map(|l| {
            let end = l
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
                .unwrap_or(l.len());
            let name = &l[..end];
            (!name.is_empty()).then(|| normalize(name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn layers_validate_against_embedded_groups() {
        let groups = squant_layers().unwrap();
        for g in ["data", "viz", "analytics", "studio", "jupyter", "ai"] {
            assert!(groups.contains(g), "{g}");
            EnvLayer::squant(g).unwrap();
        }
        EnvLayer::squant("core").unwrap();
        assert!(EnvLayer::squant("marimo").is_err());
        assert!(EnvLayer::new("Bad").is_err());
        assert!(EnvLayer::new("a".repeat(33)).is_err());
    }

    #[test]
    fn uv_is_pinned_exactly() {
        assert_eq!(required_uv_version().unwrap(), "0.13.13");
        check_uv_version(
            "uv 0.13.13 (f213d1e48 2026-12-04 x86_64-pc-windows-msvc)",
            "0.13.13",
        )
        .unwrap();
        let err = check_uv_version("uv 0.13.12", "0.13.13")
            .unwrap_err()
            .to_string();
        assert!(err.contains("0.13.12") && err.contains("0.13.13"), "{err}");
        assert!(check_uv_version("", "0.13.13").is_err());
    }

    #[test]
    fn fingerprint_hex_round_trip() {
        let fp = EnvFingerprint([7; 32]);
        assert_eq!(EnvFingerprint::from_hex(&fp.to_hex()).unwrap(), fp);
        assert_eq!(fp.short().len(), 16);
        assert!(EnvFingerprint::from_hex("zz").is_err());
    }

    #[test]
    fn requirement_lock_names() {
        let lock = "# comment\nGPL_Pkg==1.0 \\\n    --hash=sha256:abc\nfoo.bar @ file:///x.whl\n";
        let names = requirement_names(lock);
        assert!(names.contains("gpl-pkg"));
        assert!(names.contains("foo-bar"));
        assert_eq!(names.len(), 2);
    }
}
