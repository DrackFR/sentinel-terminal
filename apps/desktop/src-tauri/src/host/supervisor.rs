//! Supervisor of the `sentinel-host` process (SPEC-0006 A4.1.3).
//!
//! - Discovery: only the sibling of the canonical current executable. No environment
//!   variable, config key, flag or command can change the program path.
//! - Spawn: fixed arguments, a fresh endpoint and 32-byte token per session; the token goes
//!   to `stdin` (never argv or the environment), and `stdin` stays open as the liveness pipe.
//! - Recovery: [`RestartPolicy`] (backoff, crash breaker, the exit-3 budget). A connect or
//!   handshake failure against a live host is `host_unreachable`, never a crash.
//! - Exit: `host.shutdown`, at most 2 s, then `stdin` closes and the child is killed.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use sentinel_core::shp1::{ClientRole, ControlOp, EmptyDto, ReadyMsg};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::client::{handshake, Connection, RoleKey, SessionToken};
use super::endpoint::{self, Endpoint};
use super::policy::{random_jitter, Decision, RestartPolicy, SessionEnd};
use super::{scrub, HostHandle, HostStateDto, SupervisorCmd};

/// Connect retry interval after a spawn.
const CONNECT_RETRY: Duration = Duration::from_millis(25);
/// Connect window after a spawn.
const CONNECT_WINDOW: Duration = Duration::from_secs(5);
/// Heartbeat silence counted as a crash.
const HEARTBEAT_SILENCE: Duration = Duration::from_secs(15);
/// Bound of the kill-and-wait before a respawn.
const KILL_WAIT: Duration = Duration::from_secs(5);
/// Bound of the graceful `host.shutdown` at app exit.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);
/// Windows `CREATE_NO_WINDOW`.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What the host receives from the desktop at spawn (SPEC-0006 A4.1.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostLaunch {
    /// `prod`, `dev` or `test` (not a secret; may be logged).
    pub profile: String,
    /// The data root the desktop resolved and opened.
    pub data_root: PathBuf,
}

/// The host program, fixed at construction.
#[derive(Debug)]
pub struct Supervisor {
    program: Result<PathBuf, &'static str>,
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new()
    }
}

fn host_file_name() -> &'static str {
    if cfg!(windows) {
        "sentinel-host.exe"
    } else {
        "sentinel-host"
    }
}

/// The sibling of the canonical executable `exe` (SPEC-0006 A4.1.3 discovery rule).
fn discover_from(exe: &Path) -> Result<PathBuf, &'static str> {
    let exe = std::fs::canonicalize(exe).map_err(|_| "host_binary_missing")?;
    let dir = exe.parent().ok_or("host_binary_missing")?;
    let program = dir.join(host_file_name());
    if !program.is_file() {
        return Err("host_binary_missing");
    }
    let bundled = dir.ends_with("Contents/MacOS")
        && dir
            .ancestors()
            .any(|a| a.extension().is_some_and(|e| e == "app"));
    if cfg!(target_os = "macos") && bundled {
        let real = std::fs::canonicalize(&program).map_err(|_| "host_binary_missing")?;
        if real.parent() != Some(dir) {
            return Err("host_binary_outside_bundle");
        }
    }
    Ok(program)
}

impl Supervisor {
    /// The supervisor of the `current_exe` sibling `sentinel-host`.
    #[must_use]
    pub fn new() -> Self {
        let program = std::env::current_exe()
            .map_err(|_| "host_binary_missing")
            .and_then(|exe| discover_from(&exe));
        Self { program }
    }

    /// Test seam: a supervisor of `program`. Never called by production code.
    #[allow(dead_code)]
    pub(crate) fn with_program(program: PathBuf) -> Self {
        Self {
            program: if program.is_file() {
                Ok(program)
            } else {
                Err("host_binary_missing")
            },
        }
    }

    /// Starts the supervisor task on the current Tokio runtime and wires `handle` to it.
    pub fn start(self, handle: HostHandle, launch: HostLaunch) {
        let (tx, rx) = mpsc::channel(8);
        handle.set_control(tx);
        tokio::spawn(self.run(handle, launch, rx));
    }

    async fn run(
        self,
        handle: HostHandle,
        launch: HostLaunch,
        mut cmds: mpsc::Receiver<SupervisorCmd>,
    ) {
        let program = match self.program {
            Ok(p) => p,
            Err(reason) => {
                handle.set_state(HostStateDto::Disabled, Some(reason));
                idle_until_shutdown(&mut cmds).await;
                return;
            }
        };
        tracing::info!(target: "sentinel::host", profile = %launch.profile, "host supervisor started");
        let mut policy = RestartPolicy::new();
        handle.set_state(HostStateDto::Starting, None);
        loop {
            let outcome = session(&program, &launch, &handle, &mut policy, &mut cmds).await;
            handle.detach();
            let decision = match outcome {
                Outcome::Shutdown => return,
                Outcome::Restart => {
                    // A requested restart (e.g. SET's personal-use switch) is never a crash.
                    policy.reset();
                    handle.set_state(HostStateDto::Starting, Some("restart_requested"));
                    continue;
                }
                Outcome::Ended(end) => policy.on_end(end, Instant::now(), random_jitter()),
                Outcome::Fault(reason) => Decision::Fault { reason },
            };
            match decision {
                Decision::Respawn { delay, reason } => {
                    tracing::warn!(target: "sentinel::host", reason, "host session ended; respawning");
                    handle.set_state(HostStateDto::Restarting, Some(reason));
                    match wait_or_cmd(delay, &mut cmds).await {
                        Some(SupervisorCmd::Shutdown(done)) => {
                            let _ = done.send(());
                            return;
                        }
                        Some(SupervisorCmd::Restart) => policy.reset(),
                        None => {}
                    }
                }
                Decision::Fault { reason } => {
                    tracing::warn!(target: "sentinel::host", reason, "host faulted");
                    handle.set_state(HostStateDto::Faulted, Some(reason));
                    match cmds.recv().await {
                        Some(SupervisorCmd::Restart) => {
                            policy.reset();
                            handle.set_state(HostStateDto::Starting, None);
                        }
                        Some(SupervisorCmd::Shutdown(done)) => {
                            let _ = done.send(());
                            return;
                        }
                        None => return,
                    }
                }
            }
        }
    }
}

enum Outcome {
    Ended(SessionEnd),
    Fault(&'static str),
    Shutdown,
    /// `host_restart()` on a running host: it was stopped gracefully; spawn again now.
    Restart,
}

async fn idle_until_shutdown(cmds: &mut mpsc::Receiver<SupervisorCmd>) {
    while let Some(cmd) = cmds.recv().await {
        if let SupervisorCmd::Shutdown(done) = cmd {
            let _ = done.send(());
            return;
        }
    }
}

/// Sleeps `delay`; returns early with a `Shutdown`, or a `Restart` (`None` otherwise).
async fn wait_or_cmd(
    delay: Duration,
    cmds: &mut mpsc::Receiver<SupervisorCmd>,
) -> Option<SupervisorCmd> {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            () = &mut sleep => return None,
            cmd = cmds.recv() => match cmd {
                Some(SupervisorCmd::Restart) => {}
                Some(cmd) => return Some(cmd),
                None => return None,
            },
        }
    }
}

fn exit_end(status: std::io::Result<std::process::ExitStatus>) -> SessionEnd {
    SessionEnd::from_exit_code(status.ok().and_then(|s| s.code()))
}

/// Kills `child` if alive and waits at most [`KILL_WAIT`]; `false` if it is stuck.
async fn kill_and_wait(child: &mut Child) -> bool {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return true;
    }
    let _ = child.start_kill();
    tokio::time::timeout(KILL_WAIT, child.wait()).await.is_ok()
}

fn spawn(program: &Path, launch: &HostLaunch, endpoint: &Endpoint) -> std::io::Result<Child> {
    let mut cmd = Command::new(program);
    cmd.arg("serve")
        .args(["--mode", "supervised"])
        .arg("--ipc-endpoint")
        .arg(&endpoint.address)
        .arg("--auth-token-stdin")
        .arg("--data-root")
        .arg(&launch.data_root)
        .arg("--profile")
        .arg(&launch.profile)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn()
}

enum Connect {
    Ready(Connection, ReadyMsg),
    Exited(SessionEnd),
    Unreachable,
    Shutdown(tokio::sync::oneshot::Sender<()>),
}

/// Connects every 25 ms for up to 5 s, then runs the handshake; watches the child.
async fn connect(
    address: &str,
    key: &RoleKey,
    child: &mut Child,
    handle: &HostHandle,
    cmds: &mut mpsc::Receiver<SupervisorCmd>,
) -> Connect {
    let deadline = Instant::now() + CONNECT_WINDOW;
    let stream = loop {
        tokio::select! {
            status = child.wait() => return Connect::Exited(exit_end(status)),
            cmd = cmds.recv() => {
                if let Some(SupervisorCmd::Shutdown(done)) = cmd {
                    return Connect::Shutdown(done);
                }
            }
            result = endpoint::connect(address) => {
                if let Ok(stream) = result {
                    break stream;
                }
                if Instant::now() >= deadline {
                    return Connect::Unreachable;
                }
                tokio::time::sleep(CONNECT_RETRY).await;
            }
        }
    };
    let mut stream = stream;
    let shaken = tokio::select! {
        status = child.wait() => return Connect::Exited(exit_end(status)),
        r = handshake(&mut stream, key) => r,
    };
    match shaken {
        Ok(ready) => Connect::Ready(Connection::start(stream, handle.push_sink()), ready),
        Err(error) => {
            tracing::warn!(target: "sentinel::host", ?error, "host handshake failed");
            Connect::Unreachable
        }
    }
}

/// One spawned host: spawn, token, connect (and reconnect while it lives), monitor.
async fn session(
    program: &Path,
    launch: &HostLaunch,
    handle: &HostHandle,
    policy: &mut RestartPolicy,
    cmds: &mut mpsc::Receiver<SupervisorCmd>,
) -> Outcome {
    let endpoint = match endpoint::choose(&launch.data_root) {
        Ok(e) => e,
        Err(reason) => return Outcome::Fault(reason),
    };
    let outcome = session_at(program, launch, &endpoint, handle, policy, cmds).await;
    if let Some(dir) = &endpoint.private_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    outcome
}

async fn session_at(
    program: &Path,
    launch: &HostLaunch,
    endpoint: &Endpoint,
    handle: &HostHandle,
    policy: &mut RestartPolicy,
    cmds: &mut mpsc::Receiver<SupervisorCmd>,
) -> Outcome {
    let Ok(token) = SessionToken::random() else {
        return Outcome::Fault("randomness");
    };
    let mut child = match spawn(program, launch, endpoint) {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Outcome::Fault("host_binary_missing");
        }
        Err(_) => return Outcome::Ended(SessionEnd::Crash),
    };
    let Some(mut stdin) = child.stdin.take() else {
        return finish(&mut child, SessionEnd::Crash).await;
    };
    let line = token.stdin_line();
    if stdin.write_all(&line).await.is_err() || stdin.flush().await.is_err() {
        return finish_with_status(&mut child).await;
    }
    drop(line);
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(scrub::forward_stderr(BufReader::new(stderr)));
    }
    let key = token.role_key(ClientRole::Desktop);
    // The token is zeroized here; only `K_desktop` stays.
    drop(token);
    run_child(child, stdin, key, endpoint, handle, policy, cmds).await
}

async fn finish(child: &mut Child, end: SessionEnd) -> Outcome {
    if kill_and_wait(child).await {
        Outcome::Ended(end)
    } else {
        Outcome::Fault("host_stuck")
    }
}

async fn finish_with_status(child: &mut Child) -> Outcome {
    match tokio::time::timeout(Duration::from_millis(500), child.wait()).await {
        Ok(status) => Outcome::Ended(exit_end(status)),
        Err(_) => finish(child, SessionEnd::Crash).await,
    }
}

async fn run_child(
    mut child: Child,
    stdin: ChildStdin,
    key: RoleKey,
    endpoint: &Endpoint,
    handle: &HostHandle,
    policy: &mut RestartPolicy,
    cmds: &mut mpsc::Receiver<SupervisorCmd>,
) -> Outcome {
    loop {
        let (conn, ready) = match connect(&endpoint.address, &key, &mut child, handle, cmds).await {
            Connect::Ready(conn, ready) => (conn, ready),
            Connect::Exited(end) => return Outcome::Ended(end),
            Connect::Shutdown(done) => {
                graceful(None, &mut child, stdin).await;
                let _ = done.send(());
                return Outcome::Shutdown;
            }
            Connect::Unreachable => {
                handle.set_state(HostStateDto::Restarting, Some("host_unreachable"));
                let delay = policy.unreachable_delay(random_jitter());
                tokio::select! {
                    status = child.wait() => return Outcome::Ended(exit_end(status)),
                    cmd = wait_or_cmd(delay, cmds) => {
                        if let Some(SupervisorCmd::Shutdown(done)) = cmd {
                            graceful(None, &mut child, stdin).await;
                            let _ = done.send(());
                            return Outcome::Shutdown;
                        }
                    }
                }
                continue;
            }
        };
        handle.attach(conn.clone(), &ready);
        policy.on_ready(Instant::now());
        tracing::info!(target: "sentinel::host", "host ready");
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                status = child.wait() => return Outcome::Ended(exit_end(status)),
                () = conn.closed() => break,
                _ = tick.tick() => {
                    let silent = handle
                        .last_heartbeat_at()
                        .is_none_or(|t| t.elapsed() > HEARTBEAT_SILENCE);
                    if silent {
                        tracing::warn!(target: "sentinel::host", "host heartbeat silent");
                        handle.detach();
                        return finish(&mut child, SessionEnd::Crash).await;
                    }
                }
                cmd = cmds.recv() => match cmd {
                    Some(SupervisorCmd::Restart) => {
                        tracing::info!(target: "sentinel::host", "host restart requested");
                        handle.detach();
                        handle.set_state(HostStateDto::Restarting, Some("restart_requested"));
                        graceful(Some(&conn), &mut child, stdin).await;
                        return Outcome::Restart;
                    }
                    Some(SupervisorCmd::Shutdown(done)) => {
                        handle.set_state(HostStateDto::Disabled, Some("shutting_down"));
                        graceful(Some(&conn), &mut child, stdin).await;
                        let _ = done.send(());
                        return Outcome::Shutdown;
                    }
                    None => {
                        graceful(Some(&conn), &mut child, stdin).await;
                        return Outcome::Shutdown;
                    }
                },
            }
        }
        // The connection closed while the process lives: reconnect (never a crash).
        handle.detach();
        match tokio::time::timeout(Duration::from_millis(500), child.wait()).await {
            Ok(status) => return Outcome::Ended(exit_end(status)),
            Err(_) => handle.set_state(HostStateDto::Restarting, Some("host_unreachable")),
        }
    }
}

/// `host.shutdown`, at most [`SHUTDOWN_WAIT`] for the exit, then `stdin` closes and the
/// child is killed if still alive.
async fn graceful(conn: Option<&Connection>, child: &mut Child, stdin: ChildStdin) {
    let _ = tokio::time::timeout(SHUTDOWN_WAIT, async {
        if let Some(conn) = conn {
            let _: Result<EmptyDto, _> = conn
                .call(ControlOp::HostShutdown, &EmptyDto {}, SHUTDOWN_WAIT)
                .await;
        }
        let _ = child.wait().await;
    })
    .await;
    drop(stdin);
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.start_kill();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn discovery_finds_only_the_canonical_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir
            .path()
            .join(if cfg!(windows) { "app.exe" } else { "app" });
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(discover_from(&exe), Err("host_binary_missing"));
        let host = dir.path().join(host_file_name());
        std::fs::write(&host, b"").unwrap();
        assert_eq!(
            discover_from(&exe).unwrap(),
            std::fs::canonicalize(&host).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn discovery_through_a_symlink_uses_the_canonical_executable() {
        let real = tempfile::tempdir().unwrap();
        let links = tempfile::tempdir().unwrap();
        let exe = real.path().join("app");
        std::fs::write(&exe, b"").unwrap();
        std::fs::write(real.path().join(host_file_name()), b"").unwrap();
        let link = links.path().join("app");
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        let found = discover_from(&link).unwrap();
        assert_eq!(
            found.parent(),
            Some(std::fs::canonicalize(real.path()).unwrap().as_path())
        );
    }

    #[test]
    fn a_missing_program_is_reported() {
        let s = Supervisor::with_program(PathBuf::from("no/such/sentinel-host"));
        assert_eq!(s.program, Err("host_binary_missing"));
    }
}
