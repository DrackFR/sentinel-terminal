//! Lean sandbox spawn primitive (SQuant common brief §3), shared by pool workers and, later,
//! `jupyter_server` and kernels.
//!
//! Every user-code process gets: a cleared environment plus a short allowlist (no secret, key
//! or token variable can reach it), a per-process scratch dir as `TEMP`/`HOME`, a working dir
//! the caller picks (inside the project or the scratch dir), and — on Windows — a host-owned
//! Job Object with a memory ceiling, a CPU hard cap and a process-count limit, killed when the
//! host drops it. Network egress is refused by the Python audit hook
//! (`squant._runtime.guard`) unless `network` is on. Deliberately skipped (owner, personal
//! use): AppContainer, restrictive DACLs, signed policy records, interpreter manifests.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;

use crate::SQuantError;

/// Resource ceilings of one sandboxed process tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxLimits {
    /// Job-wide memory ceiling in MB (`0` = none).
    pub max_ram_mb: u64,
    /// CPU hard cap in percent of the machine (`0` or `>= 100` = none).
    pub cpu_percent: u8,
    /// Active processes in the tree. A Windows venv `python.exe` is a launcher that starts the
    /// real interpreter as a child, so a worker needs 2; anything above lets user code spawn.
    pub max_processes: u32,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            max_ram_mb: 2_048,
            cpu_percent: 0,
            max_processes: 2,
        }
    }
}

/// What to start.
#[derive(Debug, Clone)]
pub struct SandboxSpec {
    /// Executable (absolute).
    pub program: PathBuf,
    /// Arguments.
    pub args: Vec<OsString>,
    /// Working directory.
    pub cwd: PathBuf,
    /// Per-process scratch dir: `TEMP`, `TMP`, `HOME` and the app-data dirs point inside it.
    pub scratch_dir: PathBuf,
    /// Directories put first on `PATH` (e.g. the env's `Scripts`).
    pub path_prepend: Vec<PathBuf>,
    /// Extra variables chosen by the caller (never secrets).
    pub env: Vec<(String, String)>,
    /// Ceilings.
    pub limits: SandboxLimits,
    /// Whether outbound network is allowed (`SQUANT_NETWORK=1`).
    pub network: bool,
}

/// Host variables a process may inherit (system plumbing only).
#[cfg(windows)]
const INHERITED: [&str; 8] = [
    "SYSTEMROOT",
    "WINDIR",
    "SYSTEMDRIVE",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_IDENTIFIER",
    "OS",
    "PATHEXT",
];
#[cfg(not(windows))]
const INHERITED: [&str; 2] = ["LANG", "TZ"];

/// The environment a sandboxed process starts with (exposed for tests).
#[must_use]
pub fn sandbox_env(spec: &SandboxSpec) -> Vec<(String, OsString)> {
    let mut env: Vec<(String, OsString)> = INHERITED
        .iter()
        .filter_map(|k| std::env::var_os(k).map(|v| ((*k).to_owned(), v)))
        .collect();
    let mut path: Vec<PathBuf> = spec.path_prepend.clone();
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SYSTEMROOT") {
        path.push(PathBuf::from(root).join("System32"));
    }
    #[cfg(not(windows))]
    path.extend([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
    if let Ok(joined) = std::env::join_paths(path) {
        env.push(("PATH".into(), joined));
    }
    let scratch = spec.scratch_dir.as_os_str().to_owned();
    for key in ["TEMP", "TMP", "TMPDIR", "HOME", "USERPROFILE"] {
        env.push((key.into(), scratch.clone()));
    }
    for (key, sub) in [
        ("APPDATA", "appdata"),
        ("LOCALAPPDATA", "localappdata"),
        ("MPLCONFIGDIR", "mpl"),
        ("XDG_CACHE_HOME", "cache"),
    ] {
        env.push((key.into(), spec.scratch_dir.join(sub).into_os_string()));
    }
    for (key, value) in [
        ("PYTHONNOUSERSITE", "1"),
        ("PYTHONUTF8", "1"),
        ("PYTHONIOENCODING", "utf-8"),
        ("PYTHONUNBUFFERED", "1"),
        ("SQUANT_NETWORK", if spec.network { "1" } else { "0" }),
    ] {
        env.push((key.into(), value.into()));
    }
    for (key, value) in &spec.env {
        env.push((key.clone(), value.into()));
    }
    env
}

/// A running sandboxed process. Dropping it kills the whole tree (Job Object close on
/// Windows, `kill_on_drop` elsewhere).
#[derive(Debug)]
pub struct SandboxedChild {
    /// The child (stdin, stdout and stderr are piped).
    pub child: tokio::process::Child,
    #[cfg(windows)]
    job: crate::sys::windows::JobObject,
}

impl SandboxedChild {
    /// OS process id (of the launcher on Windows).
    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Kills the whole tree (by its own handle / PID, never by image name).
    pub fn kill(&mut self) {
        #[cfg(windows)]
        self.job.terminate();
        let _ = self.child.start_kill();
    }
}

/// Starts a sandboxed process with piped stdio.
///
/// # Errors
///
/// [`SQuantError::Spawn`] when the program cannot start or cannot be confined (the child is
/// killed before this returns).
pub fn spawn(spec: &SandboxSpec) -> Result<SandboxedChild, SQuantError> {
    for dir in ["", "appdata", "localappdata", "mpl", "cache"] {
        std::fs::create_dir_all(spec.scratch_dir.join(dir))
            .map_err(|e| SQuantError::io("create scratch dir", e))?;
    }
    let mut cmd = tokio::process::Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&spec.cwd)
        .env_clear()
        .envs(sandbox_env(spec))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(windows)]
    let job = crate::sys::windows::JobObject::new(
        spec.limits.max_ram_mb.saturating_mul(1024 * 1024),
        spec.limits.cpu_percent,
        spec.limits.max_processes,
    )?;
    let mut child = cmd
        .spawn()
        .map_err(|e| SQuantError::Spawn(format!("{}: {e}", spec.program.display())))?;
    #[cfg(windows)]
    if let Err(e) = job.assign(&child) {
        let _ = child.start_kill();
        return Err(e);
    }
    Ok(SandboxedChild {
        child,
        #[cfg(windows)]
        job,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_environment_is_an_allowlist() {
        let spec = SandboxSpec {
            program: PathBuf::from("python"),
            args: vec![],
            cwd: PathBuf::from("."),
            scratch_dir: PathBuf::from("scratch"),
            path_prepend: vec![PathBuf::from("envbin")],
            env: vec![("SQUANT_PROFILE".into(), "core".into())],
            limits: SandboxLimits::default(),
            network: false,
        };
        let env = sandbox_env(&spec);
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        for banned in [
            "SENTINEL_HOST_TOKEN",
            "OPENAI_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
        ] {
            assert!(!keys.contains(&banned));
        }
        let get = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
        assert_eq!(get("SQUANT_NETWORK").unwrap(), "0");
        assert_eq!(get("TEMP").unwrap(), "scratch");
        assert_eq!(get("SQUANT_PROFILE").unwrap(), "core");
        assert!(get("PATH").unwrap().to_string_lossy().starts_with("envbin"));
    }
}
