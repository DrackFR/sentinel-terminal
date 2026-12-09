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
//!   project tree and nothing assumes a single shared server. The env's top-level
//!   `sitecustomize` installs the audit hook from these variables in this process and in every
//!   Python child it may start (review finding B3, §4.8 MF-3c);
//! * gets a private shared-memory scope directory (`<squant_home>/shm/w<16 hex>`, finding B4);
//! * on Windows runs in a host-owned Job Object (memory, CPU, `ACTIVE_PROCESS` = 1 unless the
//!   job may create processes, kill-on-close; finding I1). OS-level write confinement (restricted
//!   token / Landlock) is deferred by owner decision (SPEC-0009 §4.9.8, FU-ISO-1);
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
use crate::shm_bridge::{random_hex, shm_dir};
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
    /// Process creation allowed (JobSpec.allow_subprocess, §4.8 A2-r3 MF-3c).
    pub(crate) allow_subprocess: bool,
    /// `<squant_home>` (signed start-up and interpreter records, §4.8.1).
    pub(crate) squant_home: PathBuf,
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
    /// Exact files readable under the read-denied roots, §4.8.
    pub(crate) readable_files: Vec<PathBuf>,
    /// Roots no read may enter (unless allowed below), §4.8 A2-r2.
    pub(crate) read_denied_roots: Vec<PathBuf>,
    /// Exceptions to `read_denied_roots` (own project, own scratch, host region dir).
    pub(crate) read_allowed_roots: Vec<PathBuf>,
    /// Directories whose listing is denied even though named files inside are readable.
    pub(crate) list_denied_dirs: Vec<PathBuf>,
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
    pub(crate) instance: SandboxInstance,
}

/// Per-spawn resources: private shm scope and (Windows) the Job Object. Dropping it
/// terminates the process tree and deletes the scope directory.
#[derive(Debug)]
pub(crate) struct SandboxInstance {
    pub(crate) id: String,
    pub(crate) shm_scope: String,
    pub(crate) shm_dir: PathBuf,
    #[cfg(windows)]
    job: Option<crate::sys::windows::JobObject>,
    /// Session (= process group) id of the sandbox: its leader's PID (Unix).
    #[cfg(unix)]
    leader: i32,
}

impl SandboxInstance {
    /// Terminates every process of the tree (Windows: the Job Object; Linux: the process group
    /// and every process of the sandbox's session, re-parented ones included; other Unix: the
    /// process group).
    pub(crate) fn terminate_tree(&self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
        #[cfg(target_os = "linux")]
        crate::sys::unix::sweep_session(self.leader);
        #[cfg(all(unix, not(target_os = "linux")))]
        if let Some(pid) = rustix::process::Pid::from_raw(self.leader) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

impl Drop for SandboxInstance {
    fn drop(&mut self) {
        self.terminate_tree();
        // Unread Output regions stay readable for their consumer until the sweep's age limit.
        crate::shm_bridge::release_scope(&self.shm_scope, &self.shm_dir);
    }
}

/// Interpreter flags of every sandboxed process: `-I`, `-B` (no bytecode written; `-I` makes
/// CPython ignore PYTHONDONTWRITEBYTECODE, §4.1 A2.1 review fix B2), unbuffered, UTF-8 mode.
pub(crate) const WORKER_PYTHON_FLAGS: [&str; 5] = ["-I", "-B", "-u", "-X", "utf8"];

/// Active-process ceiling of a sandbox tree that may create processes (§4.1 A2-r3).
#[cfg(windows)]
pub(crate) const MAX_TREE_PROCESSES: u32 = 16;

/// The single sandbox implementation (§4.1 "reusable spawn primitive"), re-exported as
/// `pool::spawn_sandboxed` for the pool and the M2 kernel broker. Blocking (file and process
/// I/O): call it from `spawn_blocking`.
pub(crate) fn spawn_sandboxed(spawn: SandboxSpawn) -> Result<SandboxChild, SQuantError> {
    // §4.8.1: every spawn re-verifies the env's pre-hook start-up files and the managed
    // interpreter against their tagged records (no key: PolicyKeyUnavailable). Nothing starts
    // otherwise.
    let checked = std::time::Instant::now();
    crate::uv_env::verify_env_startup(&spawn.squant_home, &spawn.env)?;
    tracing::debug!(
        check_ms = checked.elapsed().as_millis() as u64,
        "SQuant start-up files verified"
    );
    let id = random_hex::<16>()?;
    let shm_scope = format!("w{}", random_hex::<8>()?);
    let shm_dir_path = shm_dir()?.join(&shm_scope);
    crate::shm_bridge::create_private_dir(&shm_dir_path)
        .map_err(|e| SQuantError::io("create shm scope", e))?;
    crate::shm_bridge::register_scope(&shm_scope);
    #[cfg_attr(not(any(windows, unix)), allow(unused_mut))]
    let mut instance = SandboxInstance {
        id,
        shm_scope,
        shm_dir: shm_dir_path,
        #[cfg(windows)]
        job: None,
        #[cfg(unix)]
        leader: 0,
    };
    let child = SandboxedCommand::new(&spawn, &instance)?.spawn()?;
    let pid = child.id().unwrap_or_default();
    #[cfg(unix)]
    {
        instance.leader = i32::try_from(pid).unwrap_or(0);
    }
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut child = child;
    #[cfg(windows)]
    {
        let job = crate::sys::windows::JobObject::new(
            spawn.limits.max_ram_mb.saturating_mul(1024 * 1024),
            spawn.limits.max_cpu_percent,
            if spawn.allow_subprocess {
                MAX_TREE_PROCESSES
            } else {
                1
            },
        )
        .and_then(|job| {
            crate::sys::windows::protect_process(&child)
                .and_then(|()| job.assign(&child))
                // Still suspended: it must already be in its job before its first instruction.
                .and_then(|()| match crate::sys::windows::is_in_job(&child) {
                    Ok(true) => Ok(()),
                    Ok(false) => Err(SQuantError::Spawn("worker is not in its Job Object".into())),
                    Err(e) => Err(e),
                })
                .and_then(|()| crate::sys::windows::resume_process(pid))
                .map(|()| job)
        });
        match job {
            Ok(job) => instance.job = Some(job),
            Err(e) => {
                let _ = child.start_kill();
                return Err(e);
            }
        }
    }
    Ok(SandboxChild {
        child,
        pid,
        instance,
    })
}

fn paths(list: &[PathBuf]) -> Vec<String> {
    list.iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

/// The interpreters a sandboxed process may start (the environment's own entry points).
fn interpreters(env: &InstalledEnv) -> Vec<PathBuf> {
    let bin = env.venv_python.parent().unwrap_or(&env.dir).to_path_buf();
    let mut out = vec![env.venv_python.clone()];
    if let Ok(entries) = std::fs::read_dir(&bin) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let python = if cfg!(windows) {
                name == "python.exe" || name == "pythonw.exe"
            } else {
                name.starts_with("python")
                    && name[6..].bytes().all(|b| b.is_ascii_digit() || b == b'.')
            };
            if python && !out.contains(&entry.path()) {
                out.push(entry.path());
            }
        }
    }
    out
}

fn json_list(list: &[PathBuf]) -> Result<String, SQuantError> {
    serde_json::to_string(&paths(list)).map_err(|e| SQuantError::Spawn(e.to_string()))
}

/// `SQUANT_HOOK_PROFILE` of a spawn (`worker+subprocess` only with the job's opt-in).
fn hook_profile_value(spec: &SandboxSpawn) -> &'static str {
    match spec.hook_profile {
        HookProfile::Worker if spec.allow_subprocess => "worker+subprocess",
        other => other.env_value(),
    }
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
    pub(crate) fn new(
        spec: &SandboxSpawn,
        instance: &SandboxInstance,
    ) -> Result<Self, SQuantError> {
        let env = &spec.env;
        let mut writable = spec.writable_roots.clone();
        writable.push(instance.shm_dir.clone());
        let mut read_allowed = spec.read_allowed_roots.clone();
        read_allowed.push(instance.shm_dir.clone());
        let mut command = tokio::process::Command::new(&env.interpreter);
        command
            .args(WORKER_PYTHON_FLAGS)
            .args(["-m", &spec.module])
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
            .env(HOOK_PROFILE_ENV, hook_profile_value(spec))
            .env("SQUANT_PROTECTED_ROOTS", json_list(&spec.protected_roots)?)
            .env("SQUANT_WRITABLE_ROOTS", json_list(&writable)?)
            .env("SQUANT_READABLE_FILES", json_list(&spec.readable_files)?)
            .env(
                "SQUANT_READ_DENIED_ROOTS",
                json_list(&spec.read_denied_roots)?,
            )
            .env("SQUANT_READ_ALLOWED_ROOTS", json_list(&read_allowed)?)
            .env(
                "SQUANT_LIST_DENIED_DIRS",
                json_list(&spec.list_denied_dirs)?,
            )
            .env("SQUANT_INTERPRETERS", json_list(&interpreters(&spec.env))?)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("SQUANT_SANDBOX_ID", &instance.id)
            .env("SQUANT_SHM_ROOT", shm_dir()?)
            .env("SQUANT_SHM_DIR", &instance.shm_dir)
            .env("SQUANT_SHM_SCOPE", &instance.shm_scope)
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
            // Pin the locale: with an empty environment CPython's PEP 538 coercion would set
            // LC_CTYPE itself (seen on Linux CI); an explicit UTF-8 LC_CTYPE keeps the worker
            // environment exactly the host-built allowlist.
            command.env(
                "LC_CTYPE",
                if cfg!(target_os = "macos") {
                    "UTF-8"
                } else {
                    "C.UTF-8"
                },
            );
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
    // Own session and process group (§4.1 A2-r3): `kill_tree` signals the group and the
    // session sweep finds every descendant that did not leave the session.
    crate::sys::unix::new_session(command);
}

#[cfg(windows)]
fn platform_setup(command: &mut tokio::process::Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Suspended until the host has set the process DACL and assigned the Job Object, so no
    // instruction of the child runs outside them (§4.1 A2-r3, fallback of the job list).
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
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
