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

use crate::integrity::RecordType;
use crate::shm_bridge::hex;
use crate::SQuantError;

/// The squant `pyproject.toml`, embedded so layer names are validated without I/O.
const SQUANT_PYPROJECT: &str = include_str!("../../../python/squant/pyproject.toml");
/// Marker written last into a ready environment.
const MARKER: &str = "squant-env.json";
/// The runtime `uv` pin (version + per-target SHA-256), A2-r2 R2-18.
const UV_RUNTIME: &str = include_str!("../../../python/squant/uv-runtime.toml");
/// Version of the env bootstrap model (top-level `sitecustomize` from the `squant` wheel,
/// managed base interpreter); part of every fingerprint.
const BOOTSTRAP_VERSION: &str = "squant-sitecustomize-v5";
/// Host proxy variables passed to `uv` for online provisioning only (§4.5 A2-r3 MF-4).
const UV_PROXY_VARS: [&str; 4] = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY", "NO_PROXY"];
/// Contents of the host-owned `<squant_home>/uv/uv.toml` (used in place of every user- and
/// system-level uv configuration file).
const HOST_UV_TOML: &str =
    "# Written by Sentinel. Used in place of every user/system uv.toml (SPEC-0009 §4.5).\n";
/// Flags of every interpreter the host itself runs (licence audit, `sys.path` probe,
/// `compileall`): `-I` (no `PYTHON*` variables, no script dir on `sys.path`), `-S` (no `site`,
/// so no env code runs) and `-B` (no bytecode written: `-I` makes CPython ignore
/// `PYTHONDONTWRITEBYTECODE`; §4.5 A2.1 review fix, B2).
pub const HOST_PYTHON_FLAGS: [&str; 3] = ["-I", "-S", "-B"];

/// The first-sorting `.pth` the `squant` wheel installs: it imports the guard before any other
/// `.pth` line runs (§4.8 A2.1 TL-3).
pub const SANDBOX_PTH: &str = crate::startup::SANDBOX_PTH;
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

/// The runtime `uv` pin of the running target: `(version, sha256)`; the hash is `None` on a
/// target without a pinned build.
pub fn runtime_uv_pin() -> Result<(String, Option<[u8; 32]>), SQuantError> {
    let table: toml::Table = UV_RUNTIME
        .parse()
        .map_err(|e| SQuantError::Provision(format!("invalid uv-runtime.toml: {e}")))?;
    let version = table
        .get("version")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| SQuantError::Provision("uv-runtime.toml has no version".into()))?
        .to_owned();
    let target = if cfg!(all(windows, target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else {
        ""
    };
    let hash = table
        .get("sha256")
        .and_then(|t| t.get(target))
        .and_then(toml::Value::as_str)
        .map(parse_sha256)
        .transpose()?;
    Ok((version, hash))
}

fn parse_sha256(text: &str) -> Result<[u8; 32], SQuantError> {
    EnvFingerprint::from_hex(text)
        .map(|f| f.0)
        .map_err(|_| SQuantError::Provision(format!("malformed SHA-256 `{text}`")))
}

fn sha256_file(path: &Path) -> Option<[u8; 32]> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(chunk.get(..n)?);
    }
    Some(hasher.finalize().into())
}

fn uv_version_of(path: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(path);
    cmd.env_clear();
    if let Some(root) = std::env::var_os("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", root);
    }
    let out = cmd
        .args(["--no-config", "--version"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace().nth(1).map(str::to_owned)
}

/// A located, verified `uv` executable (SPEC-0009 §4.5 A2-r2).
#[derive(Debug, Clone)]
pub struct UvBinary {
    path: PathBuf,
    version: String,
    /// `None` only for the debug-build `PATH` fallback, accepted by exact version.
    sha256: Option<[u8; 32]>,
}

impl UvBinary {
    /// Accepts the first candidate whose SHA-256 equals the pin of the running target.
    ///
    /// Candidates come from the host, in order: the installer's `uv` sidecar, then
    /// `<squant_home>/tools/uv/<version>/uv[.exe]`. Debug builds (and tests) also accept a `uv`
    /// on `PATH` whose `--version` is exactly the pin.
    pub fn locate(candidates: &[PathBuf]) -> Result<Self, SQuantError> {
        let (version, hash) = runtime_uv_pin()?;
        Self::locate_with_pin(candidates, &version, hash)
    }

    /// [`UvBinary::locate`] against an explicit pin (tests).
    pub fn locate_with_pin(
        candidates: &[PathBuf],
        version: &str,
        sha256: Option<[u8; 32]>,
    ) -> Result<Self, SQuantError> {
        if let Some(expected) = sha256 {
            for candidate in candidates {
                if candidate.is_file() && sha256_file(candidate) == Some(expected) {
                    return Ok(Self {
                        path: candidate.clone(),
                        version: version.to_owned(),
                        sha256: Some(expected),
                    });
                }
            }
        }
        #[cfg(debug_assertions)]
        if let Ok(on_path) = find_uv() {
            if uv_version_of(&on_path).as_deref() == Some(version) {
                return Ok(Self {
                    path: on_path,
                    version: version.to_owned(),
                    sha256: None,
                });
            }
        }
        Err(Self::not_found(version, candidates))
    }

    fn not_found(version: &str, checked: &[PathBuf]) -> SQuantError {
        let checked: Vec<String> = checked.iter().map(|p| p.display().to_string()).collect();
        SQuantError::Provision(format!(
            "no usable uv {version}: checked [{}]; reinstall Sentinel or place the pinned uv \
             at <squant_home>/tools/uv/{version}/",
            checked.join(", ")
        ))
    }

    /// Path of the executable.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Re-hashes the binary and checks `uv --version` against the pin (before every run).
    async fn verify(&self) -> Result<(), SQuantError> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Some(expected) = this.sha256 {
                if sha256_file(&this.path) != Some(expected) {
                    return Err(Self::not_found(
                        &this.version,
                        std::slice::from_ref(&this.path),
                    ));
                }
            }
            let found = uv_version_of(&this.path).unwrap_or_default();
            check_uv_version(&format!("uv {found}"), &this.version)
        })
        .await
        .map_err(|e| SQuantError::Provision(format!("uv verification task failed: {e}")))?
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

impl InstalledEnv {
    /// The base interpreter installation this environment was created from (`pyvenv.cfg`
    /// `home`, i.e. its `bin`/install directory). Write-protected for sandboxed code.
    #[must_use]
    pub fn base_home(&self) -> Option<PathBuf> {
        pyvenv_home(&self.dir)
    }

    /// The environment's `site-packages` directory.
    #[must_use]
    pub fn site_packages(&self) -> Option<PathBuf> {
        site_packages(&self.dir)
    }
}

fn pyvenv_home(dir: &Path) -> Option<PathBuf> {
    let cfg = std::fs::read_to_string(dir.join("pyvenv.cfg")).ok()?;
    cfg.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "home").then(|| PathBuf::from(value.trim()))
    })
}

fn site_packages(dir: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        let p = dir.join("Lib").join("site-packages");
        return p.is_dir().then_some(p);
    }
    std::fs::read_dir(dir.join("lib"))
        .ok()?
        .flatten()
        .map(|e| e.path().join("site-packages"))
        .find(|p| p.is_dir())
}

fn venv_python(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join("Scripts").join("python.exe")
    } else {
        dir.join("bin").join("python")
    }
}

/// The base interpreter executable of an environment (`pyvenv.cfg` `home`).
fn base_python(dir: &Path) -> Option<PathBuf> {
    let home = pyvenv_home(dir)?;
    let exe = if cfg!(windows) {
        home.join("python.exe")
    } else {
        home.join("python3")
    };
    exe.is_file().then_some(exe)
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
    uv: UvBinary,
    serial: tokio::sync::Mutex<()>,
}

struct ResolvedProject {
    id: String,
    dir: PathBuf,
    allowlist: PathBuf,
    groups: BTreeSet<String>,
}

impl UvProvisioner {
    /// Creates a provisioner over a located `uv` (SPEC-0009 §4.5 A2-r2). The squant project
    /// defaults to this source tree; the desktop app passes its bundled copy with
    /// [`UvProvisioner::with_squant_project`].
    #[must_use]
    pub fn new(uv: UvBinary, squant_home: PathBuf) -> Self {
        Self {
            home: squant_home,
            squant_project: source_tree_squant_project(),
            uv,
            serial: tokio::sync::Mutex::new(()),
        }
    }

    /// Uses another `python/squant` project directory (bundled resource in the desktop app).
    #[must_use]
    pub fn with_squant_project(mut self, dir: PathBuf) -> Self {
        self.squant_project = dir;
        self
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
        self.fingerprint_of(&project, req)
    }

    fn fingerprint_of(
        &self,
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
        let python = self.python_version()?;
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
        // The non-editable `squant` copy and the sandbox bootstrap are part of the env
        // (review finding I3): any change to them is a new environment.
        field(BOOTSTRAP_VERSION.as_bytes());
        field(&source_digest(
            &self.squant_project,
            &[self.squant_project.join("src")],
        )?);
        if project.id != "squant" {
            field(&source_digest(
                &project.dir,
                std::slice::from_ref(&project.dir),
            )?);
        }
        field(self.home.to_string_lossy().as_bytes());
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
        crate::integrity::require_tags()?;
        let fingerprint = self.fingerprint_of(&project, &req)?;
        let dir = self.env_dir(req.profile, &fingerprint);
        let _serial = self.serial.lock().await;
        self.uv.verify().await?;
        self.ensure_python(req.offline, &progress).await?;
        if let Some(env) = InstalledEnv::load(&dir)? {
            if env.fingerprint == fingerprint {
                // Reused only while its start-up files still match the tagged record (§4.8.1);
                // a mismatch deletes it and it is rebuilt below (offline-capable).
                match verify_env_startup(&self.home, &env) {
                    Ok(()) => {
                        let _ = progress.send(ProvisionEvent::Ready(fingerprint)).await;
                        return Ok(fingerprint);
                    }
                    Err(SQuantError::PolicyTampered { .. }) => {}
                    Err(e) => return Err(e),
                }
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
        // §4.8.1: the tagged record of the env's pre-hook start-up files, before `Ready`. The
        // guard package is byte-compiled first, so an interpreter started without `-B` (a child
        // run with `-I` ignores PYTHONDONTWRITEBYTECODE) finds valid bytecode and writes none.
        precompile_guard(&dir).await?;
        // The marker lives in the env root, a watched directory: it is written first so the
        // record lists it; without a valid record the env is never used (spawn refuses it).
        tokio::fs::write(dir.join(MARKER), text)
            .await
            .map_err(|e| SQuantError::io("write env marker", e))?;
        let recorded = env_startup_body(&dir).and_then(|startup| {
            crate::integrity::write_record(
                &crate::integrity::env_startup_path(&self.home, &dir),
                RecordType::EnvStartup,
                &env_scope(&dir),
                startup.as_bytes(),
            )
        });
        if let Err(e) = recorded {
            let _ = tokio::fs::remove_file(dir.join(MARKER)).await;
            return Err(e);
        }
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
        let (registry, local) = lock_packages(&project.dir.join("uv.lock"))?;
        // First-party (non-registry) packages are always rebuilt from their current source:
        // uv's cache keys a local build on `pyproject.toml` only, which would install stale code
        // under a new source digest (MF-3g). Purging them from the host-owned cache works offline
        // (`--refresh-package` does not).
        if !local.is_empty() {
            let mut clean = self.uv_command(req.offline)?;
            clean
                .args(["cache", "clean", "--color", "never"])
                .args(&local);
            run_uv(clean, progress).await?;
        }
        let mut sync = self.uv_command(req.offline)?;
        sync.arg("sync")
            .arg("--project")
            .arg(&project.dir)
            .arg("--python")
            .arg(self.python_version()?)
            .args(["--frozen", "--no-dev", "--no-editable", "--color", "never"])
            .env("UV_PROJECT_ENVIRONMENT", dir);
        // Registry packages are installed from wheels only: no third-party build script runs
        // on the host. Only the locked local projects (squant, uv_build backend) are built.
        for name in registry {
            sync.arg("--no-build-package").arg(name);
        }
        for layer in &req.layers {
            if layer.as_str() != CORE_LAYER {
                sync.args(["--extra", layer.as_str()]);
            }
        }
        run_uv(sync, progress).await?;

        let site = site_packages(dir)
            .ok_or_else(|| SQuantError::Provision("environment has no site-packages".into()))?;
        let mut overlay_packages = HashSet::new();
        if let Some(lock) = &req.overlay_lock {
            let text = tokio::fs::read_to_string(lock)
                .await
                .map_err(|e| SQuantError::io("read overlay lock", e))?;
            overlay_packages = requirement_names(&text);
            let mut pip = self.uv_command(req.offline)?;
            pip.args([
                "pip",
                "install",
                "--require-hashes",
                "--no-deps",
                "--no-build",
                "--color",
                "never",
            ])
            .arg("--python")
            .arg(venv_python(dir))
            .arg("-r")
            .arg(lock);
            run_uv(pip, progress).await?;
        }

        // pyvenv.cfg selects the interpreter every later step runs: check it first (rule item 1).
        self.check_pyvenv_cfg(dir, project)?;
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
        // No package may run code at interpreter start: `site` runs `.pth` lines before the
        // env's `sitecustomize` installs the guard (review finding I4, §4.8 MF-3c). The audit
        // above ran with `-S`, so none of them has executed.
        let what = if req.overlay_lock.is_some() {
            "overlay or environment package"
        } else {
            "environment package"
        };
        check_startup_code(dir, &site, what)?;
        self.check_guard(&site)
    }

    /// The env's top-level `sitecustomize` package must be exactly the shipped one, and no
    /// other start-up module may exist (§4.8 A2-r3 MF-3c); its files are listed with these
    /// hashes in the `squant` wheel's RECORD and in no other distribution's; no bytecode
    /// exists for them yet (§4.8 rule item 4, A2.1 review fix).
    fn check_guard(&self, site: &Path) -> Result<(), SQuantError> {
        if site.join("squant").exists() || site.join("sitecustomize").exists() {
            self.check_start_up_records(site)?;
        }
        for rel in [
            ["sitecustomize", "__init__.py"].as_slice(),
            ["sitecustomize", "_guard.py"].as_slice(),
        ] {
            let shipped_path = rel
                .iter()
                .fold(self.squant_project.join("src"), |p, c| p.join(c));
            let shipped = std::fs::read(&shipped_path)
                .map_err(|e| SQuantError::io("read shipped sandbox guard", e))?;
            let installed_path = rel.iter().fold(site.to_path_buf(), |p, c| p.join(c));
            if !site.join("squant").exists() && !site.join("sitecustomize").exists() {
                // An env without the SQuant runtime (e.g. a dependency-only External project)
                // cannot start a worker or kernel; the guard is required wherever squant is.
                continue;
            }
            let installed = std::fs::read(installed_path).unwrap_or_default();
            if installed != shipped {
                return Err(SQuantError::Provision(format!(
                    "the environment's {} is missing or not the shipped one",
                    rel.join("/")
                )));
            }
        }
        let extra = std::fs::read_dir(site)
            .map_err(|e| SQuantError::io("read site-packages", e))?
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .find(|n| {
                let n = n.to_ascii_lowercase();
                (n.starts_with("sitecustomize") && n != "sitecustomize")
                    || n.starts_with("usercustomize")
            });
        if let Some(name) = extra {
            return Err(SQuantError::Provision(format!(
                "a package ships a start-up module ({name})"
            )));
        }
        Ok(())
    }

    /// Rule item 1 (A2.1 review fix, nit 2): `pyvenv.cfg` is byte-for-byte what the pinned uv
    /// writes for this env, with `home` pinned to the managed install; the recorded search path
    /// before the site directories lies under that install.
    fn check_pyvenv_cfg(
        &self,
        env_dir: &Path,
        project: &ResolvedProject,
    ) -> Result<(), SQuantError> {
        let actual = std::fs::read_to_string(env_dir.join("pyvenv.cfg")).unwrap_or_default();
        let installs = self.uv_home().join("python");
        let install = managed_install_dir(&installs, &self.python_version()?)
            .ok_or_else(|| SQuantError::Provision("managed interpreter missing".into()))?;
        let prompt = project_name(&project.dir).unwrap_or_else(|| project.id.clone());
        let expected = crate::startup::expected_pyvenv_cfg(
            &actual,
            &install,
            &self.uv.version,
            &self.python_version()?,
            &prompt,
        );
        if expected.as_deref() != Some(actual.as_str()) {
            return Err(SQuantError::Provision(format!(
                "{} is not the file uv wrote for this environment",
                env_dir.join("pyvenv.cfg").display()
            )));
        }
        Ok(())
    }

    fn check_start_up_records(&self, site: &Path) -> Result<(), SQuantError> {
        let mut owners: Vec<(String, String, String)> = Vec::new(); // (dist, path, sha256-b64)
        for entry in std::fs::read_dir(site)
            .map_err(|e| SQuantError::io("read site-packages", e))?
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".dist-info") {
                continue;
            }
            let record = std::fs::read_to_string(entry.path().join("RECORD")).unwrap_or_default();
            for line in record.lines() {
                let mut fields = line.split(',');
                let (Some(path), Some(hash)) = (fields.next(), fields.next()) else {
                    continue;
                };
                owners.push((name.clone(), path.replace('\\', "/"), hash.to_owned()));
            }
        }
        for rel in STARTUP_MODULE_FILES {
            let rel_path = rel.join("/");
            let shipped = rel
                .iter()
                .fold(self.squant_project.join("src"), |p, c| p.join(c));
            let expected = sha256_file(&shipped)
                .map(|d| format!("sha256={}", urlsafe_b64(&d)))
                .ok_or_else(|| SQuantError::Provision(format!("cannot hash shipped {rel_path}")))?;
            let listed: Vec<&(String, String, String)> =
                owners.iter().filter(|(_, p, _)| *p == rel_path).collect();
            let ok =
                listed.len() == 1 && listed[0].0.starts_with("squant-") && listed[0].2 == expected;
            if !ok {
                return Err(SQuantError::Provision(format!(
                    "{rel_path} is not owned by the squant wheel alone with the shipped bytes"
                )));
            }
            let dir = rel[..rel.len() - 1]
                .iter()
                .fold(site.to_path_buf(), |p, c| p.join(c));
            let stem = rel[rel.len() - 1].trim_end_matches(".py");
            let cached =
                dir.join("__pycache__").is_dir() || dir.join(format!("{stem}.pyc")).exists();
            if cached {
                return Err(SQuantError::Provision(format!(
                    "{rel_path}: bytecode present before provisioning compiled it"
                )));
            }
        }
        Ok(())
    }

    /// `<squant_home>/uv`.
    fn uv_home(&self) -> PathBuf {
        self.home.join("uv")
    }

    /// The pinned interpreter version (`python/squant/.python-version`).
    fn python_version(&self) -> Result<String, SQuantError> {
        let text = std::fs::read_to_string(self.squant_project.join(".python-version"))
            .map_err(|e| SQuantError::io("read .python-version", e))?;
        let version = text.trim().to_owned();
        if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return Err(SQuantError::Provision(format!(
                "invalid .python-version {version:?}"
            )));
        }
        Ok(version)
    }

    /// Installs (once) the managed base interpreter under `<squant_home>/uv/python` and checks
    /// it against its manifest `<squant_home>/state/python/<dir>.sha256` (§4.5 A2-r3 MF-4).
    async fn ensure_python(
        &self,
        offline: bool,
        progress: &mpsc::Sender<ProvisionEvent>,
    ) -> Result<(), SQuantError> {
        let version = self.python_version()?;
        let installs = self.uv_home().join("python");
        let existing = managed_install_dir(&installs, &version);
        let reinstall = existing
            .as_ref()
            .is_some_and(|dir| !manifest_path(&self.home, dir).is_file());
        if existing.is_none() || reinstall {
            let mut cmd = self.uv_command(offline)?;
            cmd.args(["python", "install", "--color", "never"]);
            if reinstall {
                // An installation without a manifest is not trusted: replace it from scratch
                // (a reinstall over it could keep planted files, which the new manifest would
                // then record as legitimate).
                if let Some(old) = &existing {
                    let _ = tokio::fs::remove_dir_all(old).await;
                }
                cmd.arg("--reinstall");
            }
            cmd.arg(&version);
            run_uv(cmd, progress).await?;
            let dir = managed_install_dir(&installs, &version).ok_or_else(|| {
                SQuantError::Provision(format!(
                    "uv installed no Python {version} under {}",
                    installs.display()
                ))
            })?;
            precompile_stdlib(&dir).await?;
            let home = self.home.clone();
            tokio::task::spawn_blocking(move || write_manifest(&home, &dir))
                .await
                .map_err(|e| SQuantError::Provision(format!("manifest task failed: {e}")))??;
        }
        let dir = managed_install_dir(&installs, &version)
            .ok_or_else(|| SQuantError::Provision(format!("Python {version} is not installed")))?;
        let (home, check_dir) = (self.home.clone(), dir.clone());
        let verified = tokio::task::spawn_blocking(move || verify_full_manifest(&home, &check_dir))
            .await
            .map_err(|e| SQuantError::Provision(format!("manifest task failed: {e}")))?;
        match verified {
            Ok(_) => Ok(()),
            Err(SQuantError::PolicyTampered { .. }) => {
                // One rule (§4.5 A2.1 TL-2): reinstall the interpreter from the host uv cache,
                // write a new manifest, discard every env built on it; then continue.
                let _ = discard_interpreter(&self.home, &dir);
                let _ = tokio::fs::remove_dir_all(&dir).await;
                let mut cmd = self.uv_command(offline)?;
                cmd.args(["python", "install", "--color", "never", "--reinstall"])
                    .arg(&version);
                run_uv(cmd, progress).await?;
                precompile_stdlib(&dir).await?;
                let home = self.home.clone();
                tokio::task::spawn_blocking(move || write_manifest(&home, &dir))
                    .await
                    .map_err(|e| SQuantError::Provision(format!("manifest task failed: {e}")))?
            }
            Err(e) => Err(e),
        }
    }

    /// A host `uv` process isolated from every user-writable uv location (§4.5 A2-r3 MF-4):
    /// cleared environment, host-owned config file, cache, interpreter, tool and credential
    /// dirs under `<squant_home>/uv`, managed interpreters only, copy link mode, no editable
    /// installs and no third-party source builds.
    fn uv_command(&self, offline: bool) -> Result<tokio::process::Command, SQuantError> {
        let uv = self.uv_home();
        for sub in [
            "cache",
            "python",
            "python-cache",
            "python-bin",
            "tools",
            "tools-bin",
            "credentials",
            "tmp",
            "home",
        ] {
            std::fs::create_dir_all(uv.join(sub))
                .map_err(|e| SQuantError::io("create uv dir", e))?;
        }
        let config = uv.join("uv.toml");
        if std::fs::read_to_string(&config).ok().as_deref() != Some(HOST_UV_TOML) {
            std::fs::write(&config, HOST_UV_TOML)
                .map_err(|e| SQuantError::io("write uv.toml", e))?;
        }
        let mut cmd = tokio::process::Command::new(self.uv.path());
        cmd.env_clear();
        cmd.envs(uv_isolated_env(&self.home));
        if offline {
            cmd.arg("--offline");
        } else {
            for var in UV_PROXY_VARS {
                for name in [var.to_owned(), var.to_ascii_lowercase()] {
                    if let Some(value) = std::env::var_os(&name) {
                        cmd.env(&name, value);
                    }
                }
            }
        }
        cmd.arg("--config-file")
            .arg(&config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        Ok(cmd)
    }

    async fn audit(&self, env: &Path, allowlist: &Path) -> Result<Vec<Violation>, SQuantError> {
        let script = self
            .squant_project
            .join("src")
            .join("squant")
            .join("_runtime")
            .join("license_audit.py");
        // The **base** interpreter with `-I -S`: no `site`, so no `.pth` file and no
        // `sitecustomize` of the new env runs (§4.5 A2-r3 MF-3h); cleared environment.
        let python = base_python(env)
            .ok_or_else(|| SQuantError::Provision("environment has no base interpreter".into()))?;
        let mut audit = tokio::process::Command::new(python);
        audit.env_clear();
        if let Some(root) = std::env::var_os("SYSTEMROOT") {
            audit.env("SYSTEMROOT", root);
        }
        let output = audit
            .args(HOST_PYTHON_FLAGS)
            .args(["-X", "utf8"])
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

    /// Test hook (§7 A2.1 review fix, B2): runs the licence audit and the `sys.path` probe
    /// exactly as provisioning runs them, against an installed env.
    #[doc(hidden)]
    pub async fn run_host_interpreters_for_tests(
        &self,
        env: &InstalledEnv,
    ) -> Result<(), SQuantError> {
        let allowlist = self.squant_project.join("license-allowlist.toml");
        self.audit(&env.dir, &allowlist).await?;
        let site = site_packages(&env.dir)
            .ok_or_else(|| SQuantError::Provision("environment has no site-packages".into()))?;
        let (python, dir) = (venv_python(&env.dir), env.dir.clone());
        tokio::task::spawn_blocking(move || crate::startup::probe_search_path(&python, &dir, &site))
            .await
            .map_err(|e| SQuantError::Provision(format!("probe task failed: {e}")))?
            .map(|_| ())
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

/// `(registry, local)` package names of a `uv.lock`: registry packages are installed
/// wheel-only; local (path, directory, editable or project) packages are rebuilt every run.
fn lock_packages(lock: &Path) -> Result<(Vec<String>, Vec<String>), SQuantError> {
    let text = std::fs::read_to_string(lock).map_err(|e| SQuantError::io("read uv.lock", e))?;
    let table: toml::Table = text
        .parse()
        .map_err(|e| SQuantError::Provision(format!("invalid uv.lock: {e}")))?;
    let mut registry = Vec::new();
    let mut local = Vec::new();
    for package in table
        .get("package")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(name), Some(source)) = (
            package.get("name").and_then(toml::Value::as_str),
            package.get("source"),
        ) else {
            continue;
        };
        if source.get("registry").is_some() {
            registry.push(name.to_owned());
        } else if ["editable", "path", "directory"]
            .iter()
            .any(|kind| source.get(*kind).is_some())
        {
            local.push(name.to_owned());
        }
    }
    for names in [&mut registry, &mut local] {
        names.sort();
        names.dedup();
    }
    Ok((registry, local))
}

/// Directories never part of a source digest.
const DIGEST_SKIP_DIRS: [&str; 6] = [
    "__pycache__",
    ".venv",
    ".git",
    "target",
    "node_modules",
    ".pytest_cache",
];

/// Source digest (§4.5 A2-r3 MF-3g): SHA-256 over the sorted list of (relative path, SHA-256)
/// of `<project>/pyproject.toml`, `<project>/.python-version` and every file under `trees`.
fn source_digest(project: &Path, trees: &[PathBuf]) -> Result<[u8; 32], SQuantError> {
    let mut files = vec![
        project.join("pyproject.toml"),
        project.join(".python-version"),
    ];
    let mut stack: Vec<PathBuf> = trees.to_vec();
    while let Some(dir) = stack.pop() {
        let entries =
            std::fs::read_dir(&dir).map_err(|e| SQuantError::io("read project sources", e))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !DIGEST_SKIP_DIRS
                    .iter()
                    .any(|skip| entry.file_name() == *skip)
                {
                    stack.push(path);
                }
            } else if kind.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    files.dedup();
    let mut listing = Vec::with_capacity(files.len());
    for file in files {
        let rel = file
            .strip_prefix(project)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let digest = sha256_file(&file)
            .map(|d| hex(&d))
            .unwrap_or_else(|| "missing".into());
        listing.push((rel, digest));
    }
    listing.sort();
    let mut h = Sha256::new();
    for (rel, digest) in listing {
        h.update((rel.len() as u64).to_le_bytes());
        h.update(rel.as_bytes());
        h.update(digest.as_bytes());
    }
    Ok(h.finalize().into())
}

/// The §4.8 start-up rule (A2.1 review fix, B1): a violation fails provisioning naming the file.
fn check_startup_code(env_dir: &Path, site: &Path, what: &str) -> Result<(), SQuantError> {
    match crate::startup::rule_violation(env_dir, site) {
        Some(violation) => Err(SQuantError::Provision(format!("{what}: {violation}"))),
        None => Ok(()),
    }
}

/// The managed CPython installation for `version` under `installs`, if any.
fn managed_install_dir(installs: &Path, version: &str) -> Option<PathBuf> {
    let prefix = format!("cpython-{version}.");
    let mut found: Vec<PathBuf> = std::fs::read_dir(installs)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .map(|e| e.path())
        .collect();
    found.sort();
    found.pop()
}

/// The interpreter executable of a managed installation.
fn install_python(install: &Path) -> PathBuf {
    if cfg!(windows) {
        install.join("python.exe")
    } else {
        install.join("bin").join("python3")
    }
}

/// Makes the installation's stdlib bytecode consistent with its sources before the manifest is
/// written. The release archives ship `.pyc` files whose recorded source mtimes do not match the
/// extracted `.py` files, so any interpreter run without `-B` would rewrite them (and break the
/// manifest); after this, no import rewrites a `.pyc`.
async fn precompile_stdlib(install: &Path) -> Result<(), SQuantError> {
    let stdlib = if cfg!(windows) {
        install.join("Lib")
    } else {
        install.join("lib").join("python3.12")
    };
    run_compileall(
        &install_python(install),
        &[stdlib],
        "the managed interpreter",
    )
    .await?;
    // lib2to3's grammar pickles are written on first import: create them before the manifest.
    let mut cmd = tokio::process::Command::new(install_python(install));
    cmd.env_clear();
    if let Some(root) = std::env::var_os("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", root);
    }
    let output = cmd
        .args(HOST_PYTHON_FLAGS)
        .args(["-c", "import lib2to3.pygram"])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| SQuantError::io("prepare lib2to3 grammar", e))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(SQuantError::Provision(format!(
            "preparing the lib2to3 grammar failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// `<python> -I -S -B -m compileall -q -f -j 1 --invalidation-mode checked-hash <dir>` with a
/// cleared environment (§4.5 A2.1 review fix, B2): every `.pyc` hash-checked, written once,
/// deterministically (single job), before the record that lists it.
async fn run_compileall(python: &Path, targets: &[PathBuf], what: &str) -> Result<(), SQuantError> {
    let mut cmd = tokio::process::Command::new(python);
    cmd.env_clear();
    if let Some(root) = std::env::var_os("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", root);
    }
    let output = cmd
        .args(HOST_PYTHON_FLAGS)
        .args(COMPILEALL_ARGS)
        .args(targets)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| SQuantError::io("byte-compile", e))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(SQuantError::Provision(format!(
            "byte-compiling {what} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// The variables of every host `uv` process (§4.5 A2-r3 MF-4, A2.1 review fix B2): host-owned
/// config, cache, interpreter, tool and credential dirs under `<squant_home>/uv`, managed
/// interpreters only, copy link mode, no editable installs, no bytecode written by any Python
/// `uv` starts, and the OS minimum. `UV_COMPILE_BYTECODE` is never set.
fn uv_isolated_env(home: &Path) -> Vec<(String, std::ffi::OsString)> {
    let uv = home.join("uv");
    let tmp = uv.join("tmp").into_os_string();
    let mut vars: Vec<(String, std::ffi::OsString)> = vec![
        ("TEMP".into(), tmp.clone()),
        ("TMP".into(), tmp.clone()),
        ("TMPDIR".into(), tmp),
        ("UV_CONFIG_FILE".into(), uv.join("uv.toml").into_os_string()),
        ("UV_CACHE_DIR".into(), uv.join("cache").into_os_string()),
        (
            "UV_PYTHON_INSTALL_DIR".into(),
            uv.join("python").into_os_string(),
        ),
        (
            "UV_PYTHON_CACHE_DIR".into(),
            uv.join("python-cache").into_os_string(),
        ),
        (
            "UV_PYTHON_BIN_DIR".into(),
            uv.join("python-bin").into_os_string(),
        ),
        ("UV_TOOL_DIR".into(), uv.join("tools").into_os_string()),
        (
            "UV_TOOL_BIN_DIR".into(),
            uv.join("tools-bin").into_os_string(),
        ),
        (
            "UV_CREDENTIALS_DIR".into(),
            uv.join("credentials").into_os_string(),
        ),
        ("UV_PYTHON_PREFERENCE".into(), "only-managed".into()),
        ("UV_PYTHON_DOWNLOADS".into(), "manual".into()),
        ("UV_LINK_MODE".into(), "copy".into()),
        ("UV_NO_EDITABLE".into(), "1".into()),
        ("UV_NO_PROGRESS".into(), "1".into()),
        ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
    ];
    if let Some(root) = std::env::var_os("SYSTEMROOT") {
        vars.push(("SYSTEMROOT".into(), root));
    }
    if cfg!(unix) {
        vars.push(("HOME".into(), uv.join("home").into_os_string()));
    } else {
        vars.push(("USERPROFILE".into(), uv.join("home").into_os_string()));
    }
    vars
}

/// `[project].name` of a `pyproject.toml` (uv's venv prompt).
fn project_name(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("pyproject.toml")).ok()?;
    let table: toml::Table = text.parse().ok()?;
    table
        .get("project")?
        .get("name")?
        .as_str()
        .map(str::to_owned)
}

/// URL-safe base64 without padding (the wheel RECORD hash encoding).
fn urlsafe_b64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

/// `compileall` arguments after [`HOST_PYTHON_FLAGS`].
const COMPILEALL_ARGS: [&str; 14] = [
    "-m",
    "compileall",
    "-q",
    "-f",
    "-j",
    "1",
    "-o",
    "0",
    "-o",
    "1",
    "-o",
    "2",
    "--invalidation-mode",
    "checked-hash",
];

/// Byte-compiles the env's `sitecustomize` package with the base interpreter (`-I -S`, cleared
/// environment; nothing of the env runs).
async fn precompile_guard(env_dir: &Path) -> Result<(), SQuantError> {
    let (Some(python), Some(site)) = (base_python(env_dir), site_packages(env_dir)) else {
        return Err(SQuantError::Provision(
            "environment has no base interpreter".into(),
        ));
    };
    // Exactly the env's start-up source files (§4.5 rule part 3), after the start-up rule
    // passed and before the `EnvStartup` record is written.
    let files: Vec<PathBuf> = STARTUP_MODULE_FILES
        .iter()
        .map(|rel| rel.iter().fold(site.clone(), |p, c| p.join(c)))
        .filter(|p| p.is_file())
        .collect();
    if files.is_empty() {
        return Ok(());
    }
    run_compileall(&python, &files, "the sandbox guard").await
}

/// The env's start-up modules (relative to `site-packages`): what `sitecustomize` runs before
/// the hook is armed.
const STARTUP_MODULE_FILES: [&[&str]; 2] = [
    &["sitecustomize", "__init__.py"],
    &["sitecustomize", "_guard.py"],
];

/// `<squant_home>/state/python/<install dir name>.sha256`.
fn manifest_path(home: &Path, install: &Path) -> PathBuf {
    let name = install
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    home.join("state")
        .join("python")
        .join(format!("{name}.sha256"))
}

/// SHA-256 of a file as lowercase hex (start-up check and manifests).
pub(crate) fn sha256_file_hex(path: &Path) -> Option<String> {
    sha256_file(path).map(|d| hex(&d))
}

fn install_scope(install: &Path) -> String {
    format!(
        "python:{}",
        install
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    )
}

fn env_scope(env_dir: &Path) -> String {
    format!(
        "env:{}",
        env_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    )
}

/// Writes the full, tagged `InterpreterManifest` (every file with its hash, every directory).
fn write_manifest(home: &Path, install: &Path) -> Result<(), SQuantError> {
    crate::integrity::write_record(
        &manifest_path(home, install),
        RecordType::InterpreterManifest,
        &install_scope(install),
        crate::startup::full_manifest(install)?.as_bytes(),
    )
}

/// Full manifest check: `Ok(())` or `PolicyTampered { scope: "python:<install>" }` (also for a
/// record whose tag fails); `PolicyKeyUnavailable` passes through.
fn verify_full_manifest(home: &Path, install: &Path) -> Result<Vec<u8>, SQuantError> {
    let scope = install_scope(install);
    let recorded = crate::integrity::read_record(
        &manifest_path(home, install),
        RecordType::InterpreterManifest,
        &scope,
    )?;
    if crate::startup::full_manifest(install)?.into_bytes() == recorded {
        Ok(recorded)
    } else {
        tracing::warn!(scope = %scope, "SQuant managed interpreter does not match its manifest");
        Err(SQuantError::PolicyTampered { scope })
    }
}

/// The managed installation an env was created from (must lie under `<squant_home>/uv/python`).
fn env_install(home: &Path, env: &InstalledEnv) -> Option<PathBuf> {
    let installs = dunce::canonicalize(home.join("uv").join("python")).ok()?;
    let base = env.base_home().and_then(|h| dunce::canonicalize(h).ok())?;
    let first = base.strip_prefix(&installs).ok()?.components().next()?;
    Some(installs.join(first))
}

/// Envs of `home` built on `install` (their dirs), for the interpreter recovery rule.
fn envs_on_install(home: &Path, install: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(home.join("envs")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| InstalledEnv::load(&e.path()).ok().flatten())
        .filter(|env| env_install(home, env).as_deref() == Some(install))
        .map(|env| env.dir)
        .collect()
}

fn discard_env(env_dir: &Path) {
    let _ = std::fs::remove_file(env_dir.join(MARKER));
    let _ = std::fs::remove_dir_all(env_dir);
}

/// One rule for an interpreter mismatch (§4.5 A2.1 TL-2): nothing is spawned; the manifest is
/// dropped (the next provisioning run reinstalls the interpreter) and every env built on it is
/// discarded (rebuilt by the next provisioning of its request).
fn discard_interpreter(home: &Path, install: &Path) -> SQuantError {
    let scope = install_scope(install);
    tracing::warn!(scope = %scope, "SQuant managed interpreter changed; it is reinstalled and its envs rebuilt");
    crate::startup::forget_fully_verified(install);
    let _ = std::fs::remove_file(manifest_path(home, install));
    for env in envs_on_install(home, install) {
        discard_env(&env);
    }
    SQuantError::PolicyTampered { scope }
}

/// The recorded search path (`path NNN <entry>` lines) of an `EnvStartup` body.
fn recorded_search_path(body: &[u8]) -> Vec<PathBuf> {
    let text = String::from_utf8_lossy(body);
    let mut entries: Vec<(String, PathBuf)> = text
        .lines()
        .filter_map(|l| l.strip_prefix("path "))
        .filter_map(|rest| {
            rest.split_once(' ')
                .map(|(i, p)| (i.to_owned(), PathBuf::from(p)))
        })
        .collect();
    entries.sort();
    entries.into_iter().map(|(_, p)| p).collect()
}

/// Computes the `EnvStartup` body of a freshly provisioned env.
fn env_startup_body(env_dir: &Path) -> Result<String, SQuantError> {
    let env_dir = &crate::startup::canonical(env_dir);
    let site = site_packages(env_dir)
        .ok_or_else(|| SQuantError::Provision("environment has no site-packages".into()))?;
    let python = venv_python(env_dir);
    let executable = base_interpreter(env_dir).unwrap_or_else(|| python.clone());
    let search_path = crate::startup::probe_search_path(&python, env_dir, &site)?;
    Ok(crate::startup::env_snapshot(
        env_dir,
        &site,
        &search_path,
        &executable,
    ))
}

/// Test hook (§7 A2.1 review fix, B2): the complete listing (every file with its SHA-256,
/// every directory) of the managed interpreter `env` was built on.
#[doc(hidden)]
pub fn interpreter_tree(home: &Path, env: &InstalledEnv) -> Result<String, SQuantError> {
    let install = env_install(home, env).ok_or_else(|| {
        SQuantError::Provision("environment is not built on the managed interpreter".into())
    })?;
    crate::startup::full_manifest(&install)
}

/// Test hook (§7 A2.1 review fix, B2): the paths of the `InterpreterManifest` record of the
/// managed interpreter `env` was built on, and of its install directory.
#[doc(hidden)]
pub fn interpreter_paths(home: &Path, env: &InstalledEnv) -> Option<(PathBuf, PathBuf)> {
    let install = env_install(home, env)?;
    Some((manifest_path(home, &install), install))
}

/// Test hook (§7 A2.1): the start-up search path recorded for `env` and every file the
/// per-spawn check hashes (env and interpreter start-up sets).
#[doc(hidden)]
pub fn startup_coverage(
    home: &Path,
    env: &InstalledEnv,
) -> Result<(Vec<PathBuf>, BTreeSet<PathBuf>), SQuantError> {
    let recorded = crate::integrity::read_record(
        &crate::integrity::env_startup_path(home, &env.dir),
        RecordType::EnvStartup,
        &env_scope(&env.dir),
    )?;
    let search_path = recorded_search_path(&recorded);
    let mut files: BTreeSet<PathBuf> = String::from_utf8_lossy(&recorded)
        .lines()
        .filter_map(|l| l.strip_prefix("hash "))
        .filter_map(|rest| rest.rsplit_once(' ').map(|(rel, _)| env.dir.join(rel)))
        .collect();
    if let Some(install) = env_install(home, env) {
        files.extend(
            crate::startup::interpreter_startup_set(&install, &search_path, &env.interpreter).1,
        );
    }
    Ok((search_path, files))
}

/// Test hook (§7 A2.1 criterion (i)): re-records `env`'s `EnvStartup` from its current files,
/// so a fixture planted in the env is part of the provisioned record.
#[doc(hidden)]
pub fn rerecord_env_startup(home: &Path, env: &InstalledEnv) -> Result<(), SQuantError> {
    let body = env_startup_body(&env.dir)?;
    crate::integrity::write_record(
        &crate::integrity::env_startup_path(home, &env.dir),
        RecordType::EnvStartup,
        &env_scope(&env.dir),
        body.as_bytes(),
    )
}

/// Before every spawn (§4.8.1 A2.1): the env's start-up listings and files equal its tagged
/// `EnvStartup` record, and the managed interpreter's start-up subset (its full manifest at the
/// first spawn after start) equals its tagged manifest. An env difference refuses the spawn
/// with `PolicyTampered { scope: "env:<dir>" }` and discards the env; an interpreter difference
/// with `PolicyTampered { scope: "python:<install>" }` and the one recovery rule.
pub(crate) fn verify_env_startup(home: &Path, env: &InstalledEnv) -> Result<(), SQuantError> {
    let scope = env_scope(&env.dir);
    let recorded = match crate::integrity::read_record(
        &crate::integrity::env_startup_path(home, &env.dir),
        RecordType::EnvStartup,
        &scope,
    ) {
        Ok(body) => body,
        Err(SQuantError::PolicyKeyUnavailable) => return Err(SQuantError::PolicyKeyUnavailable),
        Err(_) => {
            discard_env(&env.dir);
            return Err(SQuantError::PolicyTampered { scope });
        }
    };
    let search_path = recorded_search_path(&recorded);
    let Some(site) = site_packages(&env.dir) else {
        discard_env(&env.dir);
        return Err(SQuantError::PolicyTampered { scope });
    };
    let site_rel = site
        .strip_prefix(&env.dir)
        .unwrap_or(&site)
        .to_string_lossy()
        .replace('\\', "/");
    if let Some(violation) =
        crate::startup::recorded_rule_violation(&String::from_utf8_lossy(&recorded), &site_rel)
            .or_else(|| crate::startup::rule_violation(&env.dir, &site))
    {
        tracing::warn!(scope = %scope, "SQuant env start-up rule violated; env discarded");
        let _ = violation;
        discard_env(&env.dir);
        return Err(SQuantError::PolicyTampered { scope });
    }
    let live = crate::startup::env_snapshot(&env.dir, &site, &search_path, &env.interpreter);
    if live.as_bytes() != recorded.as_slice() {
        tracing::warn!(scope = %scope, "SQuant env start-up files changed; env discarded");
        discard_env(&env.dir);
        return Err(SQuantError::PolicyTampered { scope });
    }
    let Some(install) = env_install(home, env) else {
        discard_env(&env.dir);
        return Err(SQuantError::PolicyTampered { scope });
    };
    let manifest = if crate::startup::needs_full_check(&install) {
        match verify_full_manifest(home, &install) {
            Ok(body) => {
                crate::startup::mark_fully_verified(&install);
                body
            }
            Err(SQuantError::PolicyKeyUnavailable) => {
                return Err(SQuantError::PolicyKeyUnavailable)
            }
            Err(_) => return Err(discard_interpreter(home, &install)),
        }
    } else {
        match crate::integrity::read_record(
            &manifest_path(home, &install),
            RecordType::InterpreterManifest,
            &install_scope(&install),
        ) {
            Ok(body) => body,
            Err(SQuantError::PolicyKeyUnavailable) => {
                return Err(SQuantError::PolicyKeyUnavailable)
            }
            Err(_) => return Err(discard_interpreter(home, &install)),
        }
    };
    if !crate::startup::interpreter_subset_matches(
        &install,
        &manifest,
        &search_path,
        &env.interpreter,
    ) {
        return Err(discard_interpreter(home, &install));
    }
    Ok(())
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
        for g in ["data", "viz", "analytics", "studio", "notebook", "ai"] {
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

    /// §4.5 A2.1 review fix, B2: every interpreter the host runs carries `-B`; every host `uv`
    /// gets PYTHONDONTWRITEBYTECODE=1 and never UV_COMPILE_BYTECODE; compileall is
    /// single-job and checked-hash.
    #[test]
    fn host_interpreters_and_uv_write_no_bytecode() {
        assert!(HOST_PYTHON_FLAGS.contains(&"-B") && HOST_PYTHON_FLAGS.contains(&"-I"));
        assert!(crate::sandbox::WORKER_PYTHON_FLAGS.contains(&"-B"));
        let vars = uv_isolated_env(Path::new("/home"));
        assert!(vars
            .iter()
            .any(|(k, v)| k == "PYTHONDONTWRITEBYTECODE" && v == "1"));
        assert!(!vars
            .iter()
            .any(|(k, _)| k.starts_with("UV_COMPILE_BYTECODE")));
        assert!(COMPILEALL_ARGS.windows(2).any(|w| w == ["-j", "1"]));
        assert!(COMPILEALL_ARGS
            .windows(2)
            .any(|w| w == ["--invalidation-mode", "checked-hash"]));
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
