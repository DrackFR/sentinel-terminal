//! The MCP bridge (parity batch X; PersonalBB `mcp.py`): the host side of `sentinel-mcp`.
//!
//! * `mcp.manage` (Desktop only) turns the bridge on or off. While it is on and the host
//!   serves `SHP1`, the host keeps a ticket at `<data_root>/mcp/bridge.json` with its
//!   endpoint and `K_squant` (the Squant role key, never the session token; owner-only
//!   file mode on Unix, the user's profile ACL on Windows). Off removes the ticket; the
//!   ticket also goes with the host session. The on/off choice survives restarts through
//!   the `mcp/enabled` marker. Off by default.
//! * `mcp.read` runs one tool of `sentinel_core::mcp_wire::MCP_TOOLS`, each a read-only
//!   op answered exactly as the desktop would get it. A Squant caller is refused while
//!   the bridge is off. Calls are capped per minute and per day so a runaway agent cannot
//!   burn provider quotas, and logged without argument values (they can be personal).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use jiff::Timestamp;
use sentinel_core::mcp_wire::{
    McpLogRow, McpStatusResp, McpTicket, McpToolDto, MCP_CALLS_PER_DAY, MCP_CALLS_PER_MIN,
    MCP_ENABLED_MARKER, MCP_LOG_SIZE, MCP_TICKET_PATH, MCP_TICKET_VERSION, MCP_TOOLS,
};
use zeroize::Zeroizing;

use crate::clock::{rfc3339, HostClock};

struct Armed {
    endpoint: String,
    key: Zeroizing<[u8; 32]>,
}

#[derive(Default)]
struct State {
    enabled: bool,
    calls: VecDeque<Timestamp>,
    log: VecDeque<McpLogRow>,
}

/// The bridge state of one host.
pub struct McpBridge {
    clock: Arc<dyn HostClock>,
    data_root: PathBuf,
    armed: Mutex<Option<Armed>>,
    state: Mutex<State>,
}

impl std::fmt::Debug for McpBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpBridge").finish_non_exhaustive()
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// The `sentinel-mcp` binary next to the running host.
fn server_command() -> PathBuf {
    let name = format!("sentinel-mcp{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

impl McpBridge {
    /// A bridge for `data_root`; on when the `mcp/enabled` marker exists.
    #[must_use]
    pub fn new(clock: Arc<dyn HostClock>, data_root: &Path) -> Self {
        let enabled = data_root.join(MCP_ENABLED_MARKER).is_file();
        Self {
            clock,
            data_root: data_root.to_path_buf(),
            armed: Mutex::new(None),
            state: Mutex::new(State {
                enabled,
                ..State::default()
            }),
        }
    }

    fn ticket_path(&self) -> PathBuf {
        self.data_root.join(MCP_TICKET_PATH)
    }

    /// `true` while the bridge is on.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.state.lock().map(|s| s.enabled).unwrap_or(false)
    }

    /// Called by `Host::serve` once the endpoint exists: keeps the endpoint and
    /// `K_squant`, and writes the ticket when the bridge is on.
    pub async fn arm(&self, endpoint: &str, squant_key: &[u8; 32]) {
        if let Ok(mut armed) = self.armed.lock() {
            *armed = Some(Armed {
                endpoint: endpoint.to_owned(),
                key: Zeroizing::new(*squant_key),
            });
        }
        if self.enabled() {
            self.write_ticket().await;
        }
    }

    /// Removes the ticket (host teardown).
    pub async fn disarm(&self) {
        if let Ok(mut armed) = self.armed.lock() {
            *armed = None;
        }
        let _ = tokio::fs::remove_file(self.ticket_path()).await;
    }

    async fn write_ticket(&self) {
        let ticket = {
            let Ok(armed) = self.armed.lock() else { return };
            let Some(armed) = armed.as_ref() else { return };
            McpTicket {
                v: MCP_TICKET_VERSION,
                endpoint: armed.endpoint.clone(),
                role: "squant".to_owned(),
                key_hex: hex(armed.key.as_slice()),
                host_pid: std::process::id(),
                written_at: rfc3339(self.clock.now()),
            }
        };
        let Ok(text) = serde_json::to_string_pretty(&ticket) else {
            return;
        };
        let text = Zeroizing::new(text);
        let path = self.ticket_path();
        let tmp = path.with_extension("json.tmp");
        if let Some(dir) = path.parent() {
            let _ = tokio::fs::create_dir_all(dir).await;
        }
        if tokio::fs::write(&tmp, text.as_bytes()).await.is_err() {
            tracing::warn!("mcp: the bridge ticket could not be written");
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).await;
        }
        if tokio::fs::rename(&tmp, &path).await.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
            tracing::warn!("mcp: the bridge ticket could not be written");
        }
    }

    /// Turns the bridge on or off (marker + ticket).
    pub async fn set_enabled(&self, on: bool) {
        if let Ok(mut s) = self.state.lock() {
            s.enabled = on;
        }
        let marker = self.data_root.join(MCP_ENABLED_MARKER);
        if on {
            if let Some(dir) = marker.parent() {
                let _ = tokio::fs::create_dir_all(dir).await;
            }
            let _ = tokio::fs::write(&marker, b"on\n").await;
            self.write_ticket().await;
        } else {
            let _ = tokio::fs::remove_file(&marker).await;
            let _ = tokio::fs::remove_file(self.ticket_path()).await;
        }
    }

    fn prune(calls: &mut VecDeque<Timestamp>, now: Timestamp) {
        let day = jiff::SignedDuration::from_hours(24);
        while calls.front().is_some_and(|t| now.duration_since(*t) >= day) {
            calls.pop_front();
        }
    }

    fn counts(calls: &VecDeque<Timestamp>, now: Timestamp) -> (u32, u32) {
        let minute = jiff::SignedDuration::from_secs(60);
        let last_min = calls
            .iter()
            .filter(|t| now.duration_since(**t) < minute)
            .count();
        (
            u32::try_from(last_min).unwrap_or(u32::MAX),
            u32::try_from(calls.len()).unwrap_or(u32::MAX),
        )
    }

    /// Counts a call against the caps; `Err(retry_after_secs)` when one is reached.
    ///
    /// # Errors
    /// The seconds to wait when the minute or day cap is reached.
    pub fn admit(&self) -> Result<(), u64> {
        let now = self.clock.now();
        let Ok(mut s) = self.state.lock() else {
            return Err(60);
        };
        Self::prune(&mut s.calls, now);
        let (min, day) = Self::counts(&s.calls, now);
        if min >= MCP_CALLS_PER_MIN {
            return Err(60);
        }
        if day >= MCP_CALLS_PER_DAY {
            return Err(3_600);
        }
        s.calls.push_back(now);
        Ok(())
    }

    /// Logs a finished call (no argument values).
    pub fn record(&self, tool: &str, outcome: &str, ms: u64, bytes: u64) {
        let at = rfc3339(self.clock.now());
        if let Ok(mut s) = self.state.lock() {
            s.log.push_front(McpLogRow {
                at,
                tool: tool.to_owned(),
                outcome: outcome.to_owned(),
                ms,
                bytes,
            });
            s.log.truncate(MCP_LOG_SIZE);
        }
    }

    /// The status answer of `mcp.manage`.
    #[must_use]
    pub fn status(&self) -> McpStatusResp {
        let now = self.clock.now();
        let (enabled, calls_min, calls_day, log) = match self.state.lock() {
            Ok(mut s) => {
                Self::prune(&mut s.calls, now);
                let (m, d) = Self::counts(&s.calls, now);
                (s.enabled, m, d, s.log.iter().cloned().collect())
            }
            Err(_) => (false, 0, 0, Vec::new()),
        };
        let cmd = server_command();
        McpStatusResp {
            enabled,
            ticket_written: self.ticket_path().is_file(),
            ticket_path: self.ticket_path().display().to_string(),
            data_root: self.data_root.display().to_string(),
            server_found: cmd.is_file(),
            server_command: cmd.display().to_string(),
            calls_last_minute: calls_min,
            calls_last_day: calls_day,
            per_minute: MCP_CALLS_PER_MIN,
            per_day: MCP_CALLS_PER_DAY,
            tools: MCP_TOOLS
                .iter()
                .map(|t| McpToolDto {
                    name: t.name.to_owned(),
                    title: t.title.to_owned(),
                    description: t.description.to_owned(),
                })
                .collect(),
            log,
        }
    }

    /// The host's clock (the `as_of = now` default and `served_at`).
    #[must_use]
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }
}
