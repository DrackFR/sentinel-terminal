//! One persistent sandboxed Python worker process.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin};
use tokio::sync::{mpsc, OwnedSemaphorePermit};

use crate::egress::NetworkPolicy;
use crate::pool::spawn_sandboxed;
use crate::protocol::{read_frame, write_frame, HostMsg, WorkerMsg};
use crate::redact::MAX_LOG_LINE_BYTES;
use crate::sandbox::{kill_tree, SandboxChild, SandboxInstance, SandboxSpawn};
use crate::uv_env::EnvFingerprint;
use crate::SQuantError;

/// Python module run by every pool worker.
pub(crate) const WORKER_MODULE: &str = "squant._runtime.worker";
/// Maximum time between spawn and the `ready` frame.
pub(crate) const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const STDERR_BUFFER_LINES: usize = 2_048;

/// Everything that must match for a warm worker to be reused by a job.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct WorkerKey {
    pub(crate) env: EnvFingerprint,
    pub(crate) network: NetworkPolicy,
    pub(crate) max_ram_mb: u64,
    pub(crate) max_cpu_percent: u8,
    pub(crate) project_root: Option<PathBuf>,
    pub(crate) allow_subprocess: bool,
}

pub(crate) type Frame = Result<(WorkerMsg, Vec<u8>), SQuantError>;

/// A live worker process.
pub(crate) struct Worker {
    child: Child,
    pub(crate) pid: u32,
    stdin: ChildStdin,
    pub(crate) frames: mpsc::Receiver<Frame>,
    pub(crate) stderr: mpsc::Receiver<String>,
    pub(crate) key: WorkerKey,
    pub(crate) last_used: Instant,
    pub(crate) permit: Option<OwnedSemaphorePermit>,
    ping_seq: u64,
    /// Policy file, private shm scope and (Windows) the Job Object of this process tree.
    instance: SandboxInstance,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker").field("pid", &self.pid).finish()
    }
}

impl Worker {
    /// Spawns a sandboxed worker and waits for its `ready` frame.
    pub(crate) async fn spawn(
        spec: &SandboxSpawn,
        key: WorkerKey,
        permit: Option<OwnedSemaphorePermit>,
    ) -> Result<Self, SQuantError> {
        let started = Instant::now();
        let spawn = spec.clone();
        let SandboxChild {
            mut child,
            pid,
            instance,
        } = tokio::task::spawn_blocking(move || spawn_sandboxed(spawn))
            .await
            .map_err(|e| SQuantError::Spawn(format!("spawn task failed: {e}")))??;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            kill_tree(&mut child);
            return Err(SQuantError::Spawn("worker stdio not captured".into()));
        };
        let (frame_tx, mut frames) = mpsc::channel::<Frame>(256);
        tokio::spawn(async move {
            let mut reader = BufReader::with_capacity(64 * 1024, stdout);
            loop {
                match read_frame(&mut reader).await {
                    Ok(Some(frame)) => {
                        if frame_tx.send(Ok(frame)).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        let _ = frame_tx.send(Err(e)).await;
                        break;
                    }
                }
            }
        });
        let (line_tx, mut stderr_rx) = mpsc::channel::<String>(STDERR_BUFFER_LINES);
        tokio::spawn(read_bounded_lines(stderr, line_tx));

        let ready = tokio::time::timeout(STARTUP_TIMEOUT, async {
            loop {
                match frames.recv().await {
                    Some(Ok((
                        WorkerMsg::Ready {
                            pid,
                            python,
                            limits,
                        },
                        _,
                    ))) => {
                        return Ok((pid, python, limits));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(e),
                    None => return Err(SQuantError::Spawn("worker exited during start-up".into())),
                }
            }
        })
        .await;
        let (reported_pid, python, limits) = match ready {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                instance.terminate_tree();
                kill_tree(&mut child);
                let mut tail = Vec::new();
                while let Ok(line) = stderr_rx.try_recv() {
                    tail.push(line);
                }
                tracing::warn!(stderr_tail = %tail.join(" | "), "SQuant worker failed to start");
                return Err(match e {
                    SQuantError::Spawn(m) => {
                        SQuantError::Spawn(format!("{m}: {}", tail.join(" | ")))
                    }
                    other => other,
                });
            }
            Err(_) => {
                instance.terminate_tree();
                kill_tree(&mut child);
                return Err(SQuantError::Spawn("worker start-up timed out".into()));
            }
        };
        // MF-2: no secret (the job nonce) goes to a worker that is still dumpable or traced.
        #[cfg(target_os = "linux")]
        if let Err(e) = crate::unix_proc::verify_non_dumpable(pid) {
            instance.terminate_tree();
            kill_tree(&mut child);
            return Err(e);
        }
        if reported_pid != pid {
            tracing::warn!(
                pid,
                reported_pid,
                "worker interpreter PID differs from spawned PID"
            );
        }
        tracing::debug!(
            pid,
            python = %python,
            limits = %limits,
            startup_ms = started.elapsed().as_millis() as u64,
            "SQuant worker ready"
        );
        Ok(Self {
            child,
            pid,
            stdin,
            frames,
            stderr: stderr_rx,
            key,
            last_used: Instant::now(),
            permit,
            ping_seq: 0,
            instance,
        })
    }

    /// Sends one frame to the worker.
    pub(crate) async fn send(&mut self, msg: &HostMsg<'_>, blob: &[u8]) -> Result<(), SQuantError> {
        write_frame(&mut self.stdin, msg, blob).await
    }

    /// Whether the process is still running.
    pub(crate) fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Round-trips a ping (warm-dispatch latency probe).
    pub(crate) async fn ping(&mut self) -> Result<Duration, SQuantError> {
        self.ping_seq += 1;
        let seq = self.ping_seq;
        let start = Instant::now();
        self.send(&HostMsg::Ping { seq }, b"").await?;
        loop {
            match self.frames.recv().await {
                Some(Ok((WorkerMsg::Pong { seq: got }, _))) if got == seq => {
                    return Ok(start.elapsed())
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(e),
                None => return Err(SQuantError::Protocol("worker exited".into())),
            }
        }
    }

    /// This worker's private shared-memory scope (`w<16 hex>`).
    pub(crate) fn shm_scope(&self) -> &str {
        &self.instance.shm_scope
    }

    /// Kills the whole process tree (job object / process sweep) and reaps the worker.
    pub(crate) async fn kill(mut self) {
        self.instance.terminate_tree();
        kill_tree(&mut self.child);
        let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
    }

    /// Exit status if the process has exited.
    pub(crate) fn exit_code(&mut self) -> Option<i32> {
        self.child.try_wait().ok().flatten().and_then(|s| s.code())
    }

    /// Resident set size in MB (Linux only; `None` elsewhere).
    pub(crate) fn rss_mb(&self) -> Option<u64> {
        #[cfg(target_os = "linux")]
        {
            let status = std::fs::read_to_string(format!("/proc/{}/status", self.pid)).ok()?;
            let kb: u64 = status
                .lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))?
                .split_whitespace()
                .next()?
                .parse()
                .ok()?;
            Some(kb / 1024)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // `instance` drops next: terminates the tree and deletes the policy and shm scope.
        kill_tree(&mut self.child);
    }
}

/// Forwards stderr lines with a hard per-line bound (review finding I2): bytes past
/// [`MAX_LOG_LINE_BYTES`] are discarded until the next newline, and lines are dropped when the
/// consumer lags, so a worker can never grow host memory through stderr.
async fn read_bounded_lines(mut stderr: ChildStderr, tx: mpsc::Sender<String>) {
    let mut chunk = vec![0u8; 16 * 1024];
    let mut line: Vec<u8> = Vec::with_capacity(256);
    let emit = |line: &mut Vec<u8>| {
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let text = String::from_utf8_lossy(line).into_owned();
        line.clear();
        tx.try_send(text).is_err() && tx.is_closed()
    };
    loop {
        let n = match stderr.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for &byte in chunk.get(..n).unwrap_or(&[]) {
            if byte == b'\n' {
                if emit(&mut line) {
                    return;
                }
            } else if line.len() < MAX_LOG_LINE_BYTES {
                line.push(byte);
            }
        }
    }
    if !line.is_empty() {
        let _ = emit(&mut line);
    }
}
