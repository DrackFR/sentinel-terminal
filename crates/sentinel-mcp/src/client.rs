//! The `SHP1` client of the bridge: reads the host's ticket, connects to its local
//! endpoint, authenticates as `Squant` and sends one `mcp.read`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use sentinel_core::mcp_wire::{McpReadReq, McpReadResp, McpTicket, MCP_TICKET_PATH};
use sentinel_core::shp1::{
    client_mac_message, encode_frame, encode_hex, server_mac_message, ClientRole, ErrorPayload,
    FrameKind, Shp1Header, SHP1_NONCE_LEN, SHP1_PROTOCOL_VERSION,
};
use sha2::Sha256;

/// Why a call failed; the text is what the model sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeError {
    /// No ticket, or the host is not reachable.
    NotRunning,
    /// The host answered with an error.
    Host { code: String, message: String },
    /// A malformed answer.
    Protocol,
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => f.write_str(
                "Sentinel is not running or its MCP bridge is off: open Sentinel, run MCP and turn the bridge on",
            ),
            Self::Host { code, message } => write!(f, "Sentinel refused the call ({code}): {message}"),
            Self::Protocol => f.write_str("unexpected answer from Sentinel"),
        }
    }
}

/// What the RPC layer needs: one tool call.
pub trait Bridge {
    /// Runs `tool` with `args_json` (a JSON object).
    ///
    /// # Errors
    /// [`BridgeError`].
    fn call(&mut self, tool: &str, args_json: &str) -> Result<McpReadResp, BridgeError>;
}

/// The real bridge: the host named by the ticket under `data_root`.
#[derive(Debug, Clone)]
pub struct HostBridge {
    data_root: PathBuf,
    timeout: Duration,
}

impl HostBridge {
    /// A bridge over `data_root` (the ticket is re-read on every call, so a host restart
    /// is picked up).
    #[must_use]
    pub fn new(data_root: &Path) -> Self {
        Self {
            data_root: data_root.to_path_buf(),
            timeout: Duration::from_secs(60),
        }
    }

    fn ticket(&self) -> Result<(McpTicket, [u8; 32]), BridgeError> {
        let text = std::fs::read_to_string(self.data_root.join(MCP_TICKET_PATH))
            .map_err(|_| BridgeError::NotRunning)?;
        let ticket: McpTicket = serde_json::from_str(&text).map_err(|_| BridgeError::NotRunning)?;
        let key = ticket.key().map_err(|_| BridgeError::NotRunning)?;
        Ok((ticket, key))
    }
}

#[cfg(windows)]
type Stream = std::fs::File;
#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;

#[cfg(windows)]
fn connect(endpoint: &str, _timeout: Duration) -> Result<Stream, BridgeError> {
    // A pipe whose instances are all busy answers ERROR_PIPE_BUSY (231): retry briefly.
    if !endpoint.starts_with(r"\\.\pipe\") {
        return Err(BridgeError::NotRunning);
    }
    for _ in 0..40 {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(endpoint)
        {
            Ok(f) => return Ok(f),
            Err(e) if e.raw_os_error() == Some(231) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return Err(BridgeError::NotRunning),
        }
    }
    Err(BridgeError::NotRunning)
}

#[cfg(unix)]
fn connect(endpoint: &str, timeout: Duration) -> Result<Stream, BridgeError> {
    let s =
        std::os::unix::net::UnixStream::connect(endpoint).map_err(|_| BridgeError::NotRunning)?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    Ok(s)
}

type HmacSha256 = Hmac<Sha256>;

fn mac(key: &[u8; 32], message: &[u8]) -> Result<Vec<u8>, BridgeError> {
    let mut m = <HmacSha256 as KeyInit>::new_from_slice(key).map_err(|_| BridgeError::Protocol)?;
    m.update(message);
    Ok(m.finalize().into_bytes().to_vec())
}

fn verify(key: &[u8; 32], message: &[u8], tag: &[u8]) -> bool {
    let Ok(mut m) = <HmacSha256 as KeyInit>::new_from_slice(key) else {
        return false;
    };
    m.update(message);
    m.verify_slice(tag).is_ok()
}

fn send<S: Write>(s: &mut S, id: u64, json: &str) -> Result<(), BridgeError> {
    let bytes = encode_frame(FrameKind::ControlReq, id, json).map_err(|_| BridgeError::Protocol)?;
    s.write_all(&bytes).map_err(|_| BridgeError::NotRunning)?;
    s.flush().map_err(|_| BridgeError::NotRunning)
}

/// The next reply to `id` (pushes are skipped).
fn recv<S: Read>(s: &mut S, id: u64) -> Result<(FrameKind, String), BridgeError> {
    loop {
        let mut head = [0_u8; Shp1Header::HEADER_LEN];
        s.read_exact(&mut head)
            .map_err(|_| BridgeError::NotRunning)?;
        let header = Shp1Header::decode(&head).map_err(|_| BridgeError::Protocol)?;
        let len = usize::try_from(header.payload_len()).map_err(|_| BridgeError::Protocol)?;
        let mut buf = vec![0_u8; len];
        s.read_exact(&mut buf)
            .map_err(|_| BridgeError::NotRunning)?;
        let kind = header.frame_kind();
        if header.request_id() != id || !matches!(kind, FrameKind::ControlResp | FrameKind::Error) {
            continue;
        }
        let text = String::from_utf8(buf).map_err(|_| BridgeError::Protocol)?;
        return Ok((kind, text));
    }
}

fn nonce() -> Result<[u8; SHP1_NONCE_LEN], BridgeError> {
    let mut n = [0_u8; SHP1_NONCE_LEN];
    getrandom::fill(&mut n).map_err(|_| BridgeError::Protocol)?;
    Ok(n)
}

fn unhex32(s: &str) -> Result<[u8; 32], BridgeError> {
    let mut out = [0_u8; 32];
    if s.len() != 64 {
        return Err(BridgeError::Protocol);
    }
    for (i, slot) in out.iter_mut().enumerate() {
        let pair = s.get(2 * i..2 * i + 2).ok_or(BridgeError::Protocol)?;
        *slot = u8::from_str_radix(pair, 16).map_err(|_| BridgeError::Protocol)?;
    }
    Ok(out)
}

/// Runs the `SHP1` handshake as `Squant` with `key` (`K_squant`).
///
/// # Errors
/// [`BridgeError`] (a wrong key is `NotRunning`: a stale ticket of an old session).
pub fn handshake<S: Read + Write>(s: &mut S, key: &[u8; 32]) -> Result<(), BridgeError> {
    let role = ClientRole::Squant;
    let client_nonce = nonce()?;
    let hello = serde_json::json!({
        "protocol_version": SHP1_PROTOCOL_VERSION,
        "client_role": role.as_str(),
        "client_nonce_hex": encode_hex(&client_nonce),
    });
    send(s, 1, &hello.to_string())?;
    let (kind, text) = recv(s, 1)?;
    if kind != FrameKind::ControlResp {
        return Err(BridgeError::NotRunning);
    }
    let challenge: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| BridgeError::Protocol)?;
    let host_nonce = unhex32(challenge["host_nonce_hex"].as_str().unwrap_or_default())?;
    let host_mac = unhex32(challenge["host_mac_hex"].as_str().unwrap_or_default())?;
    if !verify(
        key,
        &server_mac_message(&client_nonce, &host_nonce),
        &host_mac,
    ) {
        return Err(BridgeError::NotRunning);
    }
    let client_mac = mac(key, &client_mac_message(role, &host_nonce, &client_nonce))?;
    let auth = serde_json::json!({ "client_mac_hex": encode_hex(&client_mac) });
    send(s, 2, &auth.to_string())?;
    match recv(s, 2)? {
        (FrameKind::ControlResp, _) => Ok(()),
        _ => Err(BridgeError::NotRunning),
    }
}

/// Sends one `mcp.read` on an authenticated stream.
///
/// # Errors
/// [`BridgeError`].
pub fn mcp_read<S: Read + Write>(
    s: &mut S,
    tool: &str,
    args_json: &str,
) -> Result<McpReadResp, BridgeError> {
    let req = McpReadReq {
        tool: tool.to_owned(),
        args_json: args_json.to_owned(),
    };
    let body = serde_json::json!({ "op": "mcp.read", "payload": req });
    send(s, 3, &body.to_string())?;
    let (kind, text) = recv(s, 3)?;
    if kind == FrameKind::Error {
        let e: ErrorPayload = serde_json::from_str(&text).map_err(|_| BridgeError::Protocol)?;
        return Err(BridgeError::Host {
            code: e.code,
            message: e.message,
        });
    }
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| BridgeError::Protocol)?;
    serde_json::from_value(v.get("payload").cloned().unwrap_or_default())
        .map_err(|_| BridgeError::Protocol)
}

impl Bridge for HostBridge {
    fn call(&mut self, tool: &str, args_json: &str) -> Result<McpReadResp, BridgeError> {
        let (ticket, key) = self.ticket()?;
        let mut stream = connect(&ticket.endpoint, self.timeout)?;
        handshake(&mut stream, &key)?;
        mcp_read(&mut stream, tool, args_json)
    }
}
