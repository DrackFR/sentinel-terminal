//! The desktop's authenticated `SHP1` client (SPEC-0006 A4.1.1, SPEC-0026 §4.3).
//!
//! Framing and DTOs come only from `sentinel_core::shp1`. The client authenticates as
//! `ClientRole::Desktop` with the four-message handshake, then runs one reader task and
//! one writer task. Binary-secret frames ([`Shp1SecretBuf`]) are moved to the writer and
//! written straight to the pipe, then wiped on drop; they never pass through `serde_json`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use sentinel_core::shp1::{
    client_mac_message, encode_frame, encode_hex, role_key_label, server_mac_message, AuthMsg,
    ChallengeMsg, ClientRole, ControlOp, DataHubEnvelopeDto, ControlRequest, ControlResponse, ErrorPayload, FrameKind,
    HeartbeatPayload, HelloMsg, HostEvent, ReadyMsg, Shp1Header, Shp1SecretBuf,
    SHP1_HANDSHAKE_TIMEOUT, SHP1_NONCE_LEN, SHP1_PROTOCOL_VERSION,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};
use zeroize::Zeroizing;

use super::endpoint::BoxStream;

type HmacSha256 = Hmac<Sha256>;

/// The 32-byte session token (never logged; `Debug` prints `[REDACTED]`).
pub struct SessionToken(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl SessionToken {
    /// 32 bytes from the OS random source.
    ///
    /// # Errors
    ///
    /// `"randomness"` when the source fails.
    pub fn random() -> Result<Self, &'static str> {
        let mut bytes = Zeroizing::new([0_u8; 32]);
        getrandom::fill(bytes.as_mut()).map_err(|_| "randomness")?;
        Ok(Self(bytes))
    }

    /// A token from fixed bytes (tests).
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The stdin line: 64 lowercase hex characters and `\n`.
    #[must_use]
    pub fn stdin_line(&self) -> Zeroizing<Vec<u8>> {
        // Hex is written straight into the zeroizing buffer: no intermediate `String` copy.
        let mut line = Zeroizing::new(vec![0_u8; 65]);
        let (hex_part, newline) = line.split_at_mut(64);
        // 32 bytes always fit 64 hex chars, so this never fails.
        let _ = hex::encode_to_slice(self.0.as_ref(), hex_part);
        newline.fill(b'\n');
        line
    }

    /// `K_role = HMAC-SHA256(session_token, "sentinel-host-v1:role:" || role)`.
    #[must_use]
    pub fn role_key(&self, role: ClientRole) -> RoleKey {
        RoleKey(Zeroizing::new(hmac32(
            self.0.as_ref(),
            &role_key_label(role),
        )))
    }
}

/// A derived role key (`K_desktop`). `Debug` prints `[REDACTED]`.
pub struct RoleKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for RoleKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl RoleKey {
    /// HMAC-SHA256 of `message` under this key.
    #[must_use]
    pub fn mac(&self, message: &[u8]) -> [u8; 32] {
        hmac32(self.0.as_ref(), message)
    }
}

fn hmac32(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut out = [0_u8; 32];
    // HMAC accepts keys of any length, so this never fails.
    if let Ok(mut mac) = <HmacSha256 as KeyInit>::new_from_slice(key) {
        mac.update(message);
        out.copy_from_slice(&mac.finalize().into_bytes());
    }
    out
}

/// Failure of a call to the host. Mapped to `IpcError::Host` codes by the caller; never
/// carries a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// No connection, or it closed before the reply.
    Unavailable,
    /// The reply did not decode.
    Protocol,
    /// No reply in time.
    Timeout,
    /// The host answered with an `Error` frame carrying this code.
    Code(String),
    /// The host refused a credential (`INVALID_CREDENTIAL`) and said why. The reason is a
    /// static, input-free phrase from the host; it never carries the credential.
    Rejected(String),
}

/// Handshake failure. Never a crash (SPEC-0006 A4.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandshakeError {
    /// I/O or framing error, or an `Error` frame.
    Io,
    /// The host MAC did not verify.
    BadHostMac,
    /// 5 s passed.
    Timeout,
}

/// Unsolicited pushes from the host.
pub trait PushSink: Send + Sync + 'static {
    fn heartbeat(&self, heartbeat: HeartbeatPayload);
    fn host_event(&self, event: HostEvent);
    /// One live DataHub envelope pushed by the host (SPEC-0006 A4.5). Must not block.
    fn datahub_envelope(&self, _envelope: DataHubEnvelopeDto) {}
}

enum Outgoing {
    Json(Vec<u8>),
    Secret(Shp1SecretBuf),
}

enum Reply {
    Ok(String),
    Err(String),
    /// `INVALID_CREDENTIAL` with the host's reason.
    Rejected(String),
}

struct ConnInner {
    writer: mpsc::Sender<Outgoing>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    next_id: AtomicU64,
    closed: watch::Receiver<bool>,
}

/// One authenticated connection. Cheap to clone.
#[derive(Clone)]
pub struct Connection {
    inner: Arc<ConnInner>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Connection")
    }
}

async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, bytes: &[u8]) -> std::io::Result<()> {
    w.write_all(bytes).await?;
    w.flush().await
}

/// Reads one frame. `handshake` applies the pre-auth ceiling.
async fn read_frame<R: AsyncRead + Unpin>(
    r: &mut R,
    handshake: bool,
) -> Result<(Shp1Header, Vec<u8>), ()> {
    let mut head = [0_u8; Shp1Header::HEADER_LEN];
    r.read_exact(&mut head).await.map_err(|_| ())?;
    let header = Shp1Header::decode(&head).map_err(|_| ())?;
    if handshake {
        header.check_handshake().map_err(|_| ())?;
    }
    if header.is_binary_secret() {
        // The host never sends a secret to the desktop.
        return Err(());
    }
    let len = usize::try_from(header.payload_len()).map_err(|_| ())?;
    let mut payload = vec![0_u8; len];
    r.read_exact(&mut payload).await.map_err(|_| ())?;
    Ok((header, payload))
}

fn random_nonce() -> Result<[u8; SHP1_NONCE_LEN], HandshakeError> {
    let mut nonce = [0_u8; SHP1_NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| HandshakeError::Io)?;
    Ok(nonce)
}

async fn expect_resp<S: AsyncRead + Unpin, T: DeserializeOwned>(
    stream: &mut S,
    request_id: u64,
    handshake: bool,
) -> Result<T, HandshakeError> {
    let (header, payload) = read_frame(stream, handshake)
        .await
        .map_err(|()| HandshakeError::Io)?;
    if header.frame_kind() != FrameKind::ControlResp || header.request_id() != request_id {
        return Err(HandshakeError::Io);
    }
    serde_json::from_slice(&payload).map_err(|_| HandshakeError::Io)
}

/// Runs the client side of the four-message handshake as `ClientRole::Desktop`.
///
/// # Errors
///
/// [`HandshakeError`]; a wrong host MAC is refused before the client MAC is sent.
pub async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    key: &RoleKey,
) -> Result<ReadyMsg, HandshakeError> {
    tokio::time::timeout(SHP1_HANDSHAKE_TIMEOUT, handshake_inner(stream, key))
        .await
        .map_err(|_| HandshakeError::Timeout)?
}

async fn handshake_inner<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    key: &RoleKey,
) -> Result<ReadyMsg, HandshakeError> {
    let role = ClientRole::Desktop;
    let client_nonce = random_nonce()?;
    let hello = HelloMsg {
        protocol_version: SHP1_PROTOCOL_VERSION,
        client_role: role,
        client_nonce_hex: encode_hex(&client_nonce),
    };
    let json = serde_json::to_string(&hello).map_err(|_| HandshakeError::Io)?;
    let frame = encode_frame(FrameKind::ControlReq, 1, &json).map_err(|_| HandshakeError::Io)?;
    write_frame(stream, &frame)
        .await
        .map_err(|_| HandshakeError::Io)?;
    let challenge: ChallengeMsg = expect_resp(stream, 1, true).await?;
    let (host_nonce, host_mac) = challenge.validate().map_err(|_| HandshakeError::Io)?;
    let expected = key.mac(&server_mac_message(&client_nonce, &host_nonce));
    if !bool::from(expected.ct_eq(&host_mac)) {
        return Err(HandshakeError::BadHostMac);
    }
    let auth = AuthMsg {
        client_mac_hex: encode_hex(&key.mac(&client_mac_message(role, &host_nonce, &client_nonce))),
    };
    let json = serde_json::to_string(&auth).map_err(|_| HandshakeError::Io)?;
    let frame = encode_frame(FrameKind::ControlReq, 2, &json).map_err(|_| HandshakeError::Io)?;
    write_frame(stream, &frame)
        .await
        .map_err(|_| HandshakeError::Io)?;
    let ready: ReadyMsg = expect_resp(stream, 2, false).await?;
    if ready.protocol_version != SHP1_PROTOCOL_VERSION {
        return Err(HandshakeError::Io);
    }
    Ok(ready)
}

impl Connection {
    /// Starts the reader and writer tasks over an authenticated `stream`. Pushes go to
    /// `sink`. The connection closes when either side fails or every clone is dropped.
    pub fn start(stream: BoxStream, sink: Arc<dyn PushSink>) -> Self {
        let (read, write) = tokio::io::split(stream);
        let (tx, rx) = mpsc::channel::<Outgoing>(64);
        let (closed_tx, closed_rx) = watch::channel(false);
        let inner = Arc::new(ConnInner {
            writer: tx,
            pending: Mutex::new(HashMap::new()),
            // 1 and 2 were the handshake.
            next_id: AtomicU64::new(3),
            closed: closed_rx,
        });
        let closed_tx = Arc::new(closed_tx);
        tokio::spawn(writer_task(write, rx, Arc::clone(&closed_tx)));
        tokio::spawn(reader_task(read, Arc::downgrade(&inner), sink, closed_tx));
        Self { inner }
    }

    /// `true` once the connection closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        *self.inner.closed.borrow()
    }

    /// Resolves when the connection closes.
    pub async fn closed(&self) {
        let mut rx = self.inner.closed.clone();
        let _ = rx.wait_for(|c| *c).await;
    }

    fn register(&self) -> (u64, oneshot::Receiver<Reply>) {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        if let Ok(mut pending) = self.inner.pending.lock() {
            pending.insert(id, tx);
        }
        (id, rx)
    }

    fn forget(&self, id: u64) {
        if let Ok(mut pending) = self.inner.pending.lock() {
            pending.remove(&id);
        }
    }

    async fn send_and_wait(
        &self,
        id: u64,
        rx: oneshot::Receiver<Reply>,
        out: Outgoing,
        timeout: Duration,
    ) -> Result<String, CallError> {
        if self.is_closed() || self.inner.writer.send(out).await.is_err() {
            self.forget(id);
            return Err(CallError::Unavailable);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Reply::Ok(json))) => Ok(json),
            Ok(Ok(Reply::Err(code))) => Err(CallError::Code(code)),
            Ok(Ok(Reply::Rejected(reason))) => Err(CallError::Rejected(reason)),
            Ok(Err(_)) => Err(CallError::Unavailable),
            Err(_) => {
                self.forget(id);
                Err(CallError::Timeout)
            }
        }
    }

    /// Sends a JSON control request and decodes the response payload.
    ///
    /// # Errors
    ///
    /// [`CallError`].
    pub async fn call<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        op: ControlOp,
        payload: &Req,
        timeout: Duration,
    ) -> Result<Resp, CallError> {
        let json = serde_json::to_string(&ControlRequest::new(op, payload))
            .map_err(|_| CallError::Protocol)?;
        let (id, rx) = self.register();
        let frame = match encode_frame(FrameKind::ControlReq, id, &json) {
            Ok(frame) => frame,
            Err(_) => {
                self.forget(id);
                return Err(CallError::Protocol);
            }
        };
        let reply = self
            .send_and_wait(id, rx, Outgoing::Json(frame), timeout)
            .await?;
        let resp: ControlResponse<Resp> =
            serde_json::from_str(&reply).map_err(|_| CallError::Protocol)?;
        Ok(resp.payload)
    }

    /// Sends a binary-secret frame built by `build(request_id)` and waits for the
    /// acknowledgement. The frame is moved to the writer and wiped after the write.
    ///
    /// # Errors
    ///
    /// [`CallError`]; `Protocol` when `build` fails (no byte is sent).
    pub async fn call_secret<F>(&self, build: F, timeout: Duration) -> Result<(), CallError>
    where
        F: FnOnce(u64) -> Option<Shp1SecretBuf>,
    {
        let (id, rx) = self.register();
        let Some(frame) = build(id) else {
            self.forget(id);
            return Err(CallError::Protocol);
        };
        self.send_and_wait(id, rx, Outgoing::Secret(frame), timeout)
            .await
            .map(|_| ())
    }
}

async fn writer_task<W: AsyncWrite + Unpin>(
    mut write: W,
    mut rx: mpsc::Receiver<Outgoing>,
    closed: Arc<watch::Sender<bool>>,
) {
    let mut closed_rx = closed.subscribe();
    loop {
        let next = tokio::select! {
            next = rx.recv() => next,
            _ = closed_rx.wait_for(|c| *c) => None,
        };
        let Some(out) = next else { break };
        let ok = match &out {
            Outgoing::Json(bytes) => write_frame(&mut write, bytes).await.is_ok(),
            Outgoing::Secret(buf) => write_frame(&mut write, buf.as_bytes()).await.is_ok(),
        };
        // `out` (and a secret buffer's wipe) drops here.
        drop(out);
        if !ok {
            break;
        }
    }
    let _ = write.shutdown().await;
    let _ = closed.send(true);
}

async fn reader_task<R: AsyncRead + Unpin>(
    mut read: R,
    inner: std::sync::Weak<ConnInner>,
    sink: Arc<dyn PushSink>,
    closed: Arc<watch::Sender<bool>>,
) {
    let mut closed_rx = closed.subscribe();
    loop {
        let frame = tokio::select! {
            frame = read_frame(&mut read, false) => frame,
            _ = closed_rx.wait_for(|c| *c) => Err(()),
        };
        let Ok((header, payload)) = frame else { break };
        let Ok(text) = String::from_utf8(payload) else {
            break;
        };
        match header.frame_kind() {
            FrameKind::ControlResp | FrameKind::Error => {
                let reply = if header.frame_kind() == FrameKind::Error {
                    match serde_json::from_str::<ErrorPayload>(&text) {
                        Ok(err) if err.code == sentinel_core::shp1::INVALID_CREDENTIAL => {
                            Reply::Rejected(err.message)
                        }
                        Ok(err) => Reply::Err(err.code),
                        Err(_) => break,
                    }
                } else {
                    Reply::Ok(text)
                };
                if header.request_id() == 0 {
                    // Connection-level error: the host closes the connection.
                    break;
                }
                let Some(inner) = inner.upgrade() else { break };
                let waiter = inner
                    .pending
                    .lock()
                    .ok()
                    .and_then(|mut p| p.remove(&header.request_id()));
                if let Some(waiter) = waiter {
                    let _ = waiter.send(reply);
                }
            }
            FrameKind::Heartbeat => match serde_json::from_str::<HeartbeatPayload>(&text) {
                Ok(hb) => sink.heartbeat(hb),
                Err(_) => break,
            },
            FrameKind::HostEvent => match serde_json::from_str::<HostEvent>(&text) {
                Ok(event) if event.validate().is_ok() => sink.host_event(event),
                // An event outside the closed sets is dropped, never trusted.
                Ok(_) => tracing::warn!(target: "sentinel::host", "invalid host event dropped"),
                Err(_) => break,
            },
            // Live envelopes (SPEC-0006 A4.5). A malformed one is dropped, never trusted.
            FrameKind::DataHubEnvelope => match serde_json::from_str::<DataHubEnvelopeDto>(&text) {
                Ok(envelope) => sink.datahub_envelope(envelope),
                Err(_) => {
                    tracing::warn!(target: "sentinel::host", "malformed datahub envelope dropped");
                }
            },
            // No LLM stream over this client (SPEC-0006 A4.2.2): ignored.
            FrameKind::LlmStreamEvent => {}
            FrameKind::ControlReq => break,
        }
    }
    let _ = closed.send(true);
    if let Some(inner) = inner.upgrade() {
        if let Ok(mut pending) = inner.pending.lock() {
            // Dropping the senders wakes every waiter with `Unavailable`.
            pending.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_and_keys_never_print() {
        let token = SessionToken::from_bytes([7; 32]);
        assert_eq!(format!("{token:?}"), "[REDACTED]");
        let key = token.role_key(ClientRole::Desktop);
        assert_eq!(format!("{key:?}"), "[REDACTED]");
        let line = token.stdin_line();
        assert_eq!(line.len(), 65);
        assert_eq!(line.last(), Some(&b'\n'));
        assert_eq!(&line[..64], hex::encode([7_u8; 32]).as_bytes());
        assert!(line[..64]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b)));
    }

    #[test]
    fn role_key_matches_the_spec_derivation() {
        let token = SessionToken::from_bytes([1; 32]);
        let k = token.role_key(ClientRole::Desktop);
        let expected = hmac32(&[1; 32], b"sentinel-host-v1:role:desktop");
        assert_eq!(k.mac(b"x"), hmac32(&expected, b"x"));
    }
}
