//! Sandboxed Python process spawn shared by pool workers and (milestone M2) notebook kernels.
//!
//! Every sandboxed process:
//! * starts from `env_clear()` plus a closed allowlist (§4.1): `PATH`, `VIRTUAL_ENV`,
//!   `SENTINEL_READONLY_DUCKDB`, `SENTINEL_PARQUET_ROOT`, `SENTINEL_SCRATCH_DIR`,
//!   `SQUANT_EGRESS_POLICY`, `SQUANT_HOOK_PROFILE`, `SQUANT_PROTECTED_ROOTS`,
//!   `SQUANT_WRITABLE_ROOTS`, `SQUANT_READABLE_FILES` (JSON arrays), `PYTHONDONTWRITEBYTECODE=1`,
//!   the `SQUANT_*` runtime descriptors below, explicitly session-authorized `SQUANT_TOKEN_*`
//!   values, caller-supplied `SQUANT_*`/`JUPYTER_*`/`JPY_*` extras (M2 broker channel), temp/home
//!   pointing into scratch, BLAS thread caps, and on Windows `SYSTEMROOT` (required by CPython)
//!   and `__PYVENV_LAUNCHER__`;
//! * gets its whole policy from the Rust caller ([`SandboxSpawn`]): nothing is read from the
//!   project tree and nothing assumes a single shared server;
//! * runs the environment's interpreter in isolated mode (`-I -B -u -X utf8`) so neither the
//!   working directory nor `PYTHON*` variables influence imports;
//! * is told its OS ceilings through `SQUANT_LIMIT_*`; the bootstrap
//!   (`squant._runtime.limits`) applies them BEFORE any user code: a Windows Job Object
//!   (process-tree commit limit, CPU hard cap, kill-on-close of descendants, handle downgraded
//!   to query-only) or `setrlimit` on Unix, plus a parent-death watchdog;
//! * runs in its own process group on Unix so [`kill_tree`] reaches its descendants.
//!
//! Capability nonces and authorized tokens never appear in `Debug` output or logs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::egress::{HookProfile, NetworkPolicy, EGRESS_ENV, HOOK_PROFILE_ENV};
use crate::limits::WorkerResourceLimits;
use crate::redact::SecretString;
use crate::shm_bridge::shm_dir;
use crate::uv_env::InstalledEnv;
use crate::SQuantError;

/// Everything that defines a sandboxed process (and thus whether a warm one can be reused).
#[derive(Debug, Clone)]
pub(crate) struct SandboxSpawn {
    /// Python module run with `-m` (e.g. `squant._runtime.worker`).
    pub(crate) module: String,
    /// Arguments after the module.
    pub(crate) args: Vec<String>,
    pub(crate) env: InstalledEnv,
    pub(crate) limits: WorkerResourceLimits,
    pub(crate) network: NetworkPolicy,
    pub(crate) hook_profile: HookProfile,
    pub(crate) scratch_dir: PathBuf,
    pub(crate) scratch_quota_bytes: u64,
    pub(crate) project_root: Option<PathBuf>,
    pub(crate) project_id: Option<String>,
    pub(crate) readonly_duckdb: Option<PathBuf>,
    pub(crate) parquet_root: Option<PathBuf>,
    /// Roots whose contents sandboxed Python may not write (`<squant_home>`), §4.8.
    pub(crate) protected_roots: Vec<PathBuf>,
    /// Exceptions to `protected_roots` (the process's own scratch dir), §4.8.
    pub(crate) writable_roots: Vec<PathBuf>,
    /// Exact files readable under `<squant_home>/{state,keys,jupyter}`, §4.8.
    pub(crate) readable_files: Vec<PathBuf>,
    /// `(SQUANT_TOKEN_<NAME>, value)` pairs explicitly authorized for this session.
    pub(crate) authorized_tokens: Vec<(String, SecretString)>,
    /// Extra `SQUANT_*` / `JUPYTER_*` / `JPY_*` variables set by the caller (e.g. the M2
    /// kernel broker's host channel and nonce); values are treated as secrets.
    pub(crate) extra_env: Vec<(String, SecretString)>,
}

/// A spawned sandboxed process.
pub(crate) struct SandboxChild {
    pub(crate) child: tokio::process::Child,
    pub(crate) pid: u32,
}

/// The single sandbox implementation (§4.1 "reusable spawn primitive"), re-exported as
/// `pool::spawn_sandboxed` for the pool and the M2 kernel broker.
pub(crate) fn spawn_sandboxed(spawn: SandboxSpawn) -> Result<SandboxChild, SQuantError> {
    let child = SandboxedCommand::new(&spawn)?.spawn()?;
    let pid = child.id().unwrap_or_default();
    Ok(SandboxChild { child, pid })
}

fn json_paths(paths: &[PathBuf]) -> Result<String, SQuantError> {
    let list: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    serde_json::to_string(&list).map_err(|e| SQuantError::Spawn(e.to_string()))
}

fn valid_extra_name(name: &str) -> bool {
    ["SQUANT_", "JUPYTER_", "JPY_"]
        .iter()
        .any(|prefix| name.starts_with(prefix) && name.len() > prefix.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// A prepared, not yet spawned sandboxed command.
pub(crate) struct SandboxedCommand {
    command: tokio::process::Command,
}

fn system_root() -> Option<OsString> {
    std::env::var_os("SYSTEMROOT").or_else(|| std::env::var_os("SystemRoot"))
}

fn valid_token_name(name: &str) -> bool {
    name.strip_prefix("SQUANT_TOKEN_").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    })
}

impl SandboxedCommand {
    /// Builds `python -I -B -u -X utf8 -m <module> <args…>` for `spec`.
    pub(crate) fn new(spec: &SandboxSpawn) -> Result<Self, SQuantError> {
        let env = &spec.env;
        let mut command = tokio::process::Command::new(&env.interpreter);
        command
            .args(["-I", "-B", "-u", "-X", "utf8", "-m", &spec.module])
            .args(&spec.args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .current_dir(spec.project_root.as_deref().unwrap_or(&spec.scratch_dir));

        let bin = env.venv_python.parent().unwrap_or(&env.dir).to_path_buf();
        let mut path = vec![bin];
        if cfg!(windows) {
            if let Some(root) = system_root() {
                let root = PathBuf::from(root);
                path.push(root.join("System32"));
                command.env("SYSTEMROOT", &root);
                path.push(root);
            }
            if env.interpreter != env.venv_python {
                command.env("__PYVENV_LAUNCHER__", &env.venv_python);
            }
        } else {
            path.extend(["/usr/bin", "/bin"].map(PathBuf::from));
        }
        let path = std::env::join_paths(path)
            .map_err(|e| SQuantError::Spawn(format!("invalid PATH entry: {e}")))?;
        command.env("PATH", path).env("VIRTUAL_ENV", &env.dir);

        if let Some(db) = &spec.readonly_duckdb {
            command.env("SENTINEL_READONLY_DUCKDB", db);
        }
        if let Some(root) = &spec.parquet_root {
            command.env("SENTINEL_PARQUET_ROOT", root);
        }
        command
            .env("SENTINEL_SCRATCH_DIR", &spec.scratch_dir)
            .env(EGRESS_ENV, spec.network.to_env_value()?)
            .env(HOOK_PROFILE_ENV, spec.hook_profile.env_value())
            .env("SQUANT_PROTECTED_ROOTS", json_paths(&spec.protected_roots)?)
            .env("SQUANT_WRITABLE_ROOTS", json_paths(&spec.writable_roots)?)
            .env("SQUANT_READABLE_FILES", json_paths(&spec.readable_files)?)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("SQUANT_SHM_DIR", shm_dir()?)
            .env(
                "SQUANT_SCRATCH_QUOTA_BYTES",
                spec.scratch_quota_bytes.to_string(),
            )
            .env(
                "SQUANT_LIMIT_RAM_BYTES",
                spec.limits
                    .max_ram_mb
                    .saturating_mul(1024 * 1024)
                    .to_string(),
            )
            .env(
                "SQUANT_LIMIT_CPU_PERCENT",
                spec.limits.max_cpu_percent.to_string(),
            );
        if let Some(root) = &spec.project_root {
            command.env("SQUANT_PROJECT_ROOT", root);
        }
        if let Some(id) = &spec.project_id {
            command.env("SQUANT_PROJECT_ID", id);
        }
        for (name, value) in &spec.authorized_tokens {
            if !valid_token_name(name) {
                return Err(SQuantError::InvalidIdentifier(name.clone()));
            }
            command.env(name, value.expose());
        }
        for (name, value) in &spec.extra_env {
            if !valid_extra_name(name) || valid_token_name(name) {
                return Err(SQuantError::InvalidIdentifier(name.clone()));
            }
            command.env(name, value.expose());
        }

        let tmp = spec.scratch_dir.join("tmp");
        for var in ["TMP", "TEMP", "TMPDIR"] {
            command.env(var, &tmp);
        }
        if !cfg!(windows) {
            command.env("HOME", &spec.scratch_dir);
        }
        let threads = blas_threads(spec.limits.max_cpu_percent, spec.limits.max_ram_mb).to_string();
        for var in [
            "OMP_NUM_THREADS",
            "OPENBLAS_NUM_THREADS",
            "MKL_NUM_THREADS",
            "NUMEXPR_MAX_THREADS",
        ] {
            command.env(var, &threads);
        }
        platform_setup(&mut command);
        Ok(Self { command })
    }

    /// Spawns the process.
    pub(crate) fn spawn(mut self) -> Result<tokio::process::Child, SQuantError> {
        self.command
            .spawn()
            .map_err(|e| SQuantError::Spawn(format!("cannot start interpreter: {e}")))
    }
}

/// Native BLAS/OpenMP thread pools sized to the CPU ceiling, at most 4 threads and at most one
/// per 128 MB of RAM ceiling: OpenBLAS commits ~32 MB per thread at import, so 16 threads alone
/// would exhaust the 512 MB default.
fn blas_threads(cpu_percent: u8, ram_mb: u64) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let by_cpu = cores * usize::from(cpu_percent.min(100)) / 100;
    let by_ram = usize::try_from(ram_mb / 128).unwrap_or(usize::MAX);
    by_cpu.min(MAX_BLAS_THREADS).min(by_ram).max(1)
}

/// Upper bound of native math threads per worker.
const MAX_BLAS_THREADS: usize = 4;

#[cfg(unix)]
fn platform_setup(command: &mut tokio::process::Command) {
    // Own process group: `kill_tree` signals the whole group.
    command.process_group(0);
}

#[cfg(windows)]
fn platform_setup(command: &mut tokio::process::Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(any(unix, windows)))]
fn platform_setup(_command: &mut tokio::process::Command) {}

/// Kills a sandboxed process and its descendants.
///
/// Unix: `SIGKILL` to the process group. Windows: `TerminateProcess`; the bootstrap's Job
/// Object (kill-on-close) then terminates every descendant when the worker's last handle
/// closes.
pub(crate) fn kill_tree(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id().and_then(|p| i32::try_from(p).ok()) {
        if let Some(pid) = rustix::process::Pid::from_raw(pid) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
    let _ = child.start_kill();
}

/// Validates a path relative to `base`: no absolute paths, no `..`, must exist inside `base`.
pub(crate) fn resolve_inside(base: &Path, relative: &Path) -> Result<PathBuf, SQuantError> {
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(SQuantError::PathOutsideRoot(relative.to_path_buf()));
    }
    let joined = base.join(relative);
    let canonical = dunce::canonicalize(&joined)
        .map_err(|_| SQuantError::PathOutsideRoot(relative.to_path_buf()))?;
    if canonical.starts_with(base) {
        Ok(canonical)
    } else {
        Err(SQuantError::PathOutsideRoot(relative.to_path_buf()))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn extra_env_names_are_restricted() {
        assert!(valid_extra_name("SQUANT_HOST_CHANNEL"));
        assert!(valid_extra_name("JPY_PARENT_PID"));
        assert!(!valid_extra_name("PATH"));
        assert!(!valid_extra_name("SQUANT_"));
        assert!(!valid_extra_name("AWS_SECRET_ACCESS_KEY"));
    }

    #[test]
    fn token_names_are_restricted() {
        assert!(valid_token_name("SQUANT_TOKEN_SESSION_1"));
        assert!(!valid_token_name("AWS_SECRET_ACCESS_KEY"));
        assert!(!valid_token_name("SQUANT_TOKEN_"));
        assert!(!valid_token_name("SQUANT_TOKEN_lower"));
    }

    #[test]
    fn relative_paths_cannot_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(base.join("main.py"), "").unwrap();
        assert!(resolve_inside(&base, Path::new("main.py")).is_ok());
        assert!(resolve_inside(&base, Path::new("../main.py")).is_err());
        assert!(resolve_inside(&base, &base.join("main.py")).is_err());
        assert!(resolve_inside(&base, Path::new("missing.py")).is_err());
    }

    #[test]
    fn blas_threads_are_bounded() {
        assert!(blas_threads(1, 512) >= 1);
        assert!(blas_threads(100, 512) <= MAX_BLAS_THREADS);
        assert_eq!(blas_threads(100, 128), 1);
        assert!(blas_threads(100, 64_000) <= MAX_BLAS_THREADS);
    }
}
