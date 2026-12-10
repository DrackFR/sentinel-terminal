//! An in-process fake `sentinel-host` that speaks `SHP1` through the frozen
//! `sentinel_core::shp1` codec (SPEC-0006 A4 tests). It never links `sentinel-host`.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use hmac::{Hmac, KeyInit, Mac};
use sentinel_core::shp1::{
    client_mac_message, decode_binary_secret_req, encode_frame, encode_hex, role_key_label,
    server_mac_message, AuthMsg, BinarySecretReq, ChallengeMsg, ClientRole, ControlRequest,
    ControlResponse, ErrorPayload, FrameKind, HelloMsg, HostEvent, ReadyMsg, Shp1Header,
};
use sentinel_desktop_lib::host::client::{handshake, Connection, SessionToken};
use sentinel_desktop_lib::host::HostHandle;
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};
use tokio::sync::mpsc;

pub const TOKEN: [u8; 32] = [0x42; 32];

fn hmac32(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
    mac.update(msg);
    let mut out = [0; 32];
    out.copy_from_slice(&mac.finalize().into_bytes());
    out
}

pub fn k_desktop(token: &[u8; 32]) -> [u8; 32] {
    hmac32(token, &role_key_label(ClientRole::Desktop))
}

pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Option<(Shp1Header, Vec<u8>)> {
    let mut head = [0; 20];
    r.read_exact(&mut head).await.ok()?;
    let header = Shp1Header::decode(&head).ok()?;
    let mut payload = vec![0; header.payload_len() as usize];
    r.read_exact(&mut payload).await.ok()?;
    Some((header, payload))
}

pub async fn send<W: AsyncWrite + Unpin>(w: &mut W, kind: FrameKind, id: u64, json: &str) {
    let frame = encode_frame(kind, id, json).unwrap();
    let _ = w.write_all(&frame).await;
    let _ = w.flush().await;
}

/// Host side of the handshake. `wrong_mac` sends a MAC under another key.
pub async fn serve_handshake<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    token: &[u8; 32],
    wrong_mac: bool,
) -> bool {
    let key = k_desktop(token);
    let Some((h, p)) = read_frame(s).await else {
        return false;
    };
    let hello: HelloMsg = serde_json::from_slice(&p).unwrap();
    let client_nonce = hello.validate().unwrap();
    let host_nonce = [0x17; 32];
    let mac_key = if wrong_mac { [0; 32] } else { key };
    let challenge = ChallengeMsg {
        host_pid: 1,
        host_nonce_hex: encode_hex(&host_nonce),
        host_mac_hex: encode_hex(&hmac32(
            &mac_key,
            &server_mac_message(&client_nonce, &host_nonce),
        )),
    };
    send(
        s,
        FrameKind::ControlResp,
        h.request_id(),
        &serde_json::to_string(&challenge).unwrap(),
    )
    .await;
    let Some((h, p)) = read_frame(s).await else {
        return false;
    };
    let auth: AuthMsg = serde_json::from_slice(&p).unwrap();
    let expected = hmac32(
        &key,
        &client_mac_message(ClientRole::Desktop, &host_nonce, &client_nonce),
    );
    if auth.validate().unwrap() != expected {
        return false;
    }
    let ready = ReadyMsg {
        host_version: "fake".into(),
        protocol_version: 1,
        capabilities: vec![],
        vault_unlocked: false,
        active_providers: vec!["brapi".into(), "tiingo".into()],
    };
    send(
        s,
        FrameKind::ControlResp,
        h.request_id(),
        &serde_json::to_string(&ready).unwrap(),
    )
    .await;
    true
}

/// What the fake answers to one request.
pub enum Answer {
    Ok(serde_json::Value),
    Error(&'static str),
    /// Never answers.
    Silent,
}

/// Everything the fake saw. Secrets are recorded only as "matched the expected bytes".
#[derive(Default, Debug)]
pub struct Seen {
    pub ops: Vec<String>,
    pub unlock_ok: usize,
    pub put_secrets: Vec<(String, String, Vec<u8>)>,
    pub plain_json_secret_ops: usize,
}

pub type Script = Arc<dyn Fn(&str, &serde_json::Value) -> Answer + Send + Sync>;

pub struct FakeHost {
    pub seen: Arc<Mutex<Seen>>,
    /// Pushes a `HostEvent` frame.
    pub events: mpsc::UnboundedSender<HostEvent>,
    /// Pushes a `DataHubEnvelope` frame (its JSON payload).
    pub envelopes: mpsc::UnboundedSender<String>,
}

/// Runs the fake host loop on `server` after a successful handshake.
pub fn spawn_loop(server: DuplexStream, script: Script, passphrase: &'static str) -> FakeHost {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let (etx, mut erx) = mpsc::unbounded_channel::<HostEvent>();
    let (dtx, mut drx) = mpsc::unbounded_channel::<String>();
    let seen2 = Arc::clone(&seen);
    tokio::spawn(async move {
        let (mut r, mut w) = tokio::io::split(server);
        loop {
            tokio::select! {
                ev = erx.recv() => {
                    let Some(ev) = ev else { break };
                    send(&mut w, FrameKind::HostEvent, 0, &serde_json::to_string(&ev).unwrap()).await;
                }
                env = drx.recv() => {
                    let Some(env) = env else { break };
                    send(&mut w, FrameKind::DataHubEnvelope, 0, &env).await;
                }
                frame = read_frame(&mut r) => {
                    let Some((h, p)) = frame else { break };
                    let answer = if h.is_binary_secret() {
                        let req = decode_binary_secret_req(&p).unwrap();
                        let mut s = seen2.lock().unwrap();
                        s.ops.push(req.op().as_str().to_owned());
                        match req {
                            BinarySecretReq::UnlockPassphrase { passphrase: got } => {
                                if got == passphrase {
                                    s.unlock_ok += 1;
                                    Answer::Ok(serde_json::json!({}))
                                } else {
                                    Answer::Error("VAULT_LOCKED")
                                }
                            }
                            BinarySecretReq::PutSecret { provider_id, key_name, secret } => {
                                s.put_secrets.push((provider_id.into(), key_name.into(), secret.to_vec()));
                                Answer::Ok(serde_json::json!({}))
                            }
                            BinarySecretReq::UnlockKeyMaterial { .. } => Answer::Error("INVALID_ARGUMENT"),
                        }
                    } else {
                        let req: ControlRequest<serde_json::Value> = serde_json::from_slice(&p).unwrap();
                        {
                            let mut s = seen2.lock().unwrap();
                            if req.op == "vault.unlock" || req.op == "vault.put_secret" {
                                s.plain_json_secret_ops += 1;
                            }
                            s.ops.push(req.op.clone());
                        }
                        script(&req.op, &req.payload)
                    };
                    match answer {
                        Answer::Ok(v) => {
                            let resp = ControlResponse { op: "x".to_owned(), payload: v };
                            send(&mut w, FrameKind::ControlResp, h.request_id(), &serde_json::to_string(&resp).unwrap()).await;
                        }
                        Answer::Error(code) => {
                            let e = ErrorPayload::new(code, "refused");
                            send(&mut w, FrameKind::Error, h.request_id(), &serde_json::to_string(&e).unwrap()).await;
                        }
                        Answer::Silent => {}
                    }
                }
            }
        }
    });
    FakeHost {
        seen,
        events: etx,
        envelopes: dtx,
    }
}

/// A `HostHandle` connected to a fresh fake host through an in-memory duplex.
pub async fn connected(script: Script, passphrase: &'static str) -> (HostHandle, FakeHost) {
    let handle = HostHandle::disabled();
    let fake = attach_fake(&handle, script, passphrase).await;
    (handle, fake)
}

/// Connects `handle` to a fresh fake host (a new session, as after a host restart).
pub async fn attach_fake(
    handle: &HostHandle,
    script: Script,
    passphrase: &'static str,
) -> FakeHost {
    let (mut client, mut server) = tokio::io::duplex(1 << 16);
    let token = SessionToken::from_bytes(TOKEN);
    let key = token.role_key(ClientRole::Desktop);
    let (ready, ok) = tokio::join!(
        handshake(&mut client, &key),
        serve_handshake(&mut server, &TOKEN, false)
    );
    assert!(ok);
    let ready = ready.unwrap();
    let fake = spawn_loop(server, script, passphrase);
    handle.attach(
        Connection::start(Box::new(client), handle.push_sink()),
        &ready,
    );
    fake
}

pub const JOB: &str = "0123456789abcdef0123456789abcdef";

pub fn data_ready(job: &str, rows: u64) -> HostEvent {
    HostEvent::DataReady {
        job_id: job.into(),
        provider_id: "brapi".into(),
        dataset: "ohlcv_daily".into(),
        partition_paths: vec![],
        row_count: rows,
        completed_at: "2026-12-09T12:00:00Z".into(),
    }
}

pub fn job_failed(job: &str, code: &str) -> HostEvent {
    HostEvent::JobFailed {
        job_id: job.into(),
        provider_id: Some("brapi".into()),
        dataset: "ohlcv_daily".into(),
        code: code.into(),
        observed_at: "2026-12-09T12:00:00Z".into(),
    }
}
