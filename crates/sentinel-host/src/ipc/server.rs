//! The `SHP1` server: OS-local endpoint, handshake, per-connection loop (SPEC-0026
//! §4.3.1, §4.3.2, §4.6.1 item 3). Never TCP.
//!
//! Windows: a Named Pipe with `first_pipe_instance(true)` on the first instance and
//! `reject_remote_clients(true)` on every instance (default DACL; the handshake is the
//! gate, ADR-0001 §4.1). Unix: a Unix Domain Socket, `0600`, whose peer uid must match
//! the socket owner.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use sentinel_core::shp1::{
    ClientRole, ErrorPayload, FrameKind, HeartbeatPayload, ProviderHealthState, PROTOCOL_ERROR,
    SHP1_HANDSHAKE_TIMEOUT,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, Semaphore};

use super::auth::{server_handshake, Key32};
use super::dispatch::{dispatch_json_on, dispatch_secret, event_json, Reply};
use super::frame::{encode_json, read_frame, write_bytes, Frame, ReadError};
use crate::live::LiveConn;
use crate::runtime::HostInner;

const OUTBOX: usize = 256;

fn error_frame(request_id: u64, payload: &ErrorPayload) -> Option<Vec<u8>> {
    let json = serde_json::to_string(payload).ok()?;
    encode_json(FrameKind::Error, request_id, &json)
}

fn reply_frame(request_id: u64, reply: &Reply) -> Option<Vec<u8>> {
    match &reply.result {
        Ok(json) => encode_json(FrameKind::ControlResp, request_id, json),
        Err(payload) => error_frame(request_id, payload),
    }
}

/// Serves one accepted connection until it closes or the host stops.
pub(crate) async fn serve_connection<S>(host: Arc<HostInner>, stream: S, token: Arc<Key32>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut stream = stream;
    let ready_host = Arc::clone(&host);
    let handshake = tokio::time::timeout(
        SHP1_HANDSHAKE_TIMEOUT,
        server_handshake(&mut stream, &token, move |role| ready_host.ready(role)),
    )
    .await;
    let role = match handshake {
        Ok(Ok(role)) => role,
        Ok(Err(_)) | Err(_) => {
            tracing::warn!("shp1 handshake failed; connection closed");
            return;
        }
    };
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(OUTBOX);
    let writer_task = tokio::spawn(async move {
        while let Some(bytes) = rx.recv().await {
            if write_bytes(&mut writer, &bytes).await.is_err() {
                break;
            }
        }
    });
    let mut background = Vec::new();
    // Live topics this connection holds (SPEC-0006 A4.5); released when it closes.
    let live = (role == ClientRole::Desktop).then(|| Arc::new(LiveConn::new(Arc::clone(&host.live))));
    if let Some(live) = &live {
        background.push(spawn_pushes(Arc::clone(&host), tx.clone()));
        background.push(spawn_live(Arc::clone(live), tx.clone()));
    }
    let mut shutdown = host.shutdown_rx();
    loop {
        let frame = tokio::select! {
            frame = read_frame(&mut reader, false) => frame,
            _ = shutdown.wait_for(|stop| *stop) => break,
        };
        let frame = match frame {
            Ok(frame) => frame,
            Err(ReadError::Closed) => break,
            Err(ReadError::Protocol) => {
                host.metrics
                    .ipc_protocol_errors
                    .fetch_add(1, Ordering::SeqCst);
                if let Some(bytes) =
                    error_frame(0, &ErrorPayload::new(PROTOCOL_ERROR, "malformed frame"))
                {
                    let _ = tx.send(bytes).await;
                }
                break;
            }
        };
        let request_id = frame.header().request_id();
        if frame.header().frame_kind() != FrameKind::ControlReq {
            host.metrics
                .ipc_protocol_errors
                .fetch_add(1, Ordering::SeqCst);
            if let Some(bytes) = error_frame(
                request_id,
                &ErrorPayload::new(PROTOCOL_ERROR, "unexpected frame kind"),
            ) {
                let _ = tx.send(bytes).await;
            }
            break;
        }
        let reply = match frame {
            Frame::Json(_, text) => dispatch_json_on(&host, role, &text, live.as_deref()).await,
            Frame::Secret(_, buf) => {
                let reply = dispatch_secret(&host, role, &buf).await;
                drop(buf);
                reply
            }
        };
        if reply.close {
            host.metrics
                .ipc_protocol_errors
                .fetch_add(1, Ordering::SeqCst);
        }
        if let Some(bytes) = reply_frame(request_id, &reply) {
            if tx.send(bytes).await.is_err() {
                break;
            }
        }
        if reply.close {
            break;
        }
    }
    for task in background {
        task.abort();
    }
    drop(live);
    drop(tx);
    let _ = tokio::time::timeout(Duration::from_secs(1), writer_task).await;
}

/// Heartbeats and host events for a `Desktop` connection.
fn spawn_pushes(host: Arc<HostInner>, tx: mpsc::Sender<Vec<u8>>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut events = host.events.subscribe();
        // A new desktop sees every non-healthy provider state once.
        for (provider, state) in host.events.health_map() {
            if state != ProviderHealthState::Healthy {
                let event = sentinel_core::shp1::HostEvent::ProviderHealthChanged {
                    provider_id: provider,
                    state,
                    detail: None,
                    observed_at: crate::clock::rfc3339(host.clock.now()),
                };
                if let Some(bytes) =
                    event_json(&event).and_then(|j| encode_json(FrameKind::HostEvent, 0, &j))
                {
                    let _ = tx.send(bytes).await;
                }
            }
        }
        let period = Duration::from_millis(u64::from(host.config.heartbeat_interval_ms));
        let mut ticker = tokio::time::interval(period);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let beat: HeartbeatPayload = host.heartbeat();
                    let Ok(json) = serde_json::to_string(&beat) else { continue };
                    if let Some(bytes) = encode_json(FrameKind::Heartbeat, 0, &json) {
                        if tx.send(bytes).await.is_err() { break; }
                    }
                }
                event = events.recv() => {
                    match event {
                        Ok(event) => {
                            if let Some(bytes) = event_json(&event).and_then(|j| encode_json(FrameKind::HostEvent, 0, &j)) {
                                if tx.send(bytes).await.is_err() { break; }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    })
}

/// DataHub envelopes of the topics `live` holds (SPEC-0006 A4.5). A full outbox drops
/// the envelope (the next one replaces it); a lagging receiver skips the oldest frames.
fn spawn_live(live: Arc<LiveConn>, tx: mpsc::Sender<Vec<u8>>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut frames = live.hub().frames();
        loop {
            match frames.recv().await {
                Ok(frame) => {
                    if !live.holds(&frame.topic) {
                        continue;
                    }
                    match tx.try_send(frame.bytes.as_ref().clone()) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Full(_)) => {
                            live.hub()
                                .counters
                                .dropped_backpressure
                                .fetch_add(1, Ordering::Relaxed);
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => break,
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    live.hub()
                        .counters
                        .dropped_backpressure
                        .fetch_add(skipped, Ordering::Relaxed);
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

/// Listens on `endpoint` until shutdown.
///
/// # Errors
/// I/O errors creating the endpoint (`first_pipe_instance(true)` fails when the name is
/// already taken).
#[cfg(windows)]
pub(crate) async fn listen(
    host: Arc<HostInner>,
    endpoint: &str,
    token: Arc<Key32>,
) -> std::io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let max = usize::from(host.config.max_concurrent_connections);
    let limit = Arc::new(Semaphore::new(max));
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .max_instances(max)
        .create(endpoint)?;
    tracing::info!("shp1 listening on a named pipe");
    let mut shutdown = host.shutdown_rx();
    loop {
        tokio::select! {
            result = server.connect() => {
                result?;
                let connected = server;
                server = ServerOptions::new()
                    .reject_remote_clients(true)
                    .max_instances(max)
                    .create(endpoint)?;
                let Ok(permit) = Arc::clone(&limit).try_acquire_owned() else {
                    drop(connected);
                    continue;
                };
                let (host, token) = (Arc::clone(&host), Arc::clone(&token));
                tokio::spawn(async move {
                    serve_connection(host, connected, token).await;
                    drop(permit);
                });
            }
            _ = shutdown.wait_for(|stop| *stop) => break,
        }
    }
    Ok(())
}

/// Listens on `endpoint` (a socket path) until shutdown, then removes the socket file.
///
/// # Errors
/// I/O errors binding or securing the socket.
#[cfg(unix)]
pub(crate) async fn listen(
    host: Arc<HostInner>,
    endpoint: &str,
    token: Arc<Key32>,
) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use tokio::net::UnixListener;
    let path = std::path::PathBuf::from(endpoint);
    if path.as_os_str().len() > 100 {
        return Err(std::io::Error::other("socket path longer than 100 bytes"));
    }
    let listener = UnixListener::bind(&path)?;
    tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).await?;
    let owner = tokio::fs::metadata(&path).await?.uid();
    let max = usize::from(host.config.max_concurrent_connections);
    let limit = Arc::new(Semaphore::new(max));
    tracing::info!("shp1 listening on a unix socket");
    let mut shutdown = host.shutdown_rx();
    loop {
        tokio::select! {
            result = listener.accept() => {
                let (stream, _) = result?;
                let same_user = stream.peer_cred().map(|c| c.uid() == owner).unwrap_or(false);
                if !same_user {
                    tracing::warn!("shp1 peer of another user refused");
                    continue;
                }
                let Ok(permit) = Arc::clone(&limit).try_acquire_owned() else { continue };
                let (host, token) = (Arc::clone(&host), Arc::clone(&token));
                tokio::spawn(async move {
                    serve_connection(host, stream, token).await;
                    drop(permit);
                });
            }
            _ = shutdown.wait_for(|stop| *stop) => break,
        }
    }
    let _ = tokio::fs::remove_file(&path).await;
    Ok(())
}
