//! The bridge's `SHP1` client against an in-memory fake host (a thread on a channel
//! duplex) that runs the host side of the handshake with real HMACs: the right
//! `K_squant` authenticates and gets the `mcp.read` answer; a stale key is refused.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read, Write};
use std::sync::mpsc::{channel, Receiver, Sender};

use hmac::{Hmac, KeyInit, Mac};
use sentinel_core::shp1::{
    client_mac_message, encode_frame, encode_hex, server_mac_message, ClientRole, FrameKind,
    Shp1Header,
};
use sentinel_mcp::client::{handshake, mcp_read, BridgeError};
use serde_json::{json, Value};
use sha2::Sha256;

struct End {
    tx: Sender<Vec<u8>>,
    rx: Receiver<Vec<u8>>,
    buf: Vec<u8>,
}

impl Read for End {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.buf.is_empty() {
            match self.rx.recv() {
                Ok(chunk) => self.buf = chunk,
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len());
        out[..n].copy_from_slice(&self.buf[..n]);
        self.buf.drain(..n);
        Ok(n)
    }
}

impl Write for End {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.tx
            .send(data.to_vec())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn duplex() -> (End, End) {
    let (a_tx, b_rx) = channel();
    let (b_tx, a_rx) = channel();
    (
        End {
            tx: a_tx,
            rx: a_rx,
            buf: Vec::new(),
        },
        End {
            tx: b_tx,
            rx: b_rx,
            buf: Vec::new(),
        },
    )
}

fn read_json(s: &mut End) -> Option<(u64, Value)> {
    let mut head = [0_u8; Shp1Header::HEADER_LEN];
    s.read_exact(&mut head).ok()?;
    let h = Shp1Header::decode(&head).ok()?;
    let mut body = vec![0_u8; usize::try_from(h.payload_len()).ok()?];
    s.read_exact(&mut body).ok()?;
    Some((h.request_id(), serde_json::from_slice(&body).ok()?))
}

fn write_json(s: &mut End, kind: FrameKind, id: u64, v: &Value) {
    let _ = s.write_all(&encode_frame(kind, id, &v.to_string()).unwrap());
}

fn hmac(key: &[u8; 32], msg: &[u8]) -> Vec<u8> {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
    m.update(msg);
    m.finalize().into_bytes().to_vec()
}

fn unhex(s: &str) -> [u8; 32] {
    let mut out = [0_u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

/// The host side: handshake with `host_key`, then answer one `mcp.read`.
fn fake_host(mut s: End, host_key: [u8; 32]) {
    let Some((id, hello)) = read_json(&mut s) else {
        return;
    };
    assert_eq!(hello["client_role"], "squant");
    let client_nonce = unhex(hello["client_nonce_hex"].as_str().unwrap());
    let host_nonce = [7_u8; 32];
    let host_mac = hmac(&host_key, &server_mac_message(&client_nonce, &host_nonce));
    // A heartbeat push before the challenge must be skipped by the client.
    write_json(&mut s, FrameKind::Heartbeat, 0, &json!({}));
    write_json(
        &mut s,
        FrameKind::ControlResp,
        id,
        &json!({"host_pid": 1, "host_nonce_hex": encode_hex(&host_nonce), "host_mac_hex": encode_hex(&host_mac)}),
    );
    let Some((id, auth)) = read_json(&mut s) else {
        return;
    };
    let want = hmac(
        &host_key,
        &client_mac_message(ClientRole::Squant, &host_nonce, &client_nonce),
    );
    if auth["client_mac_hex"] != encode_hex(&want) {
        return;
    }
    write_json(
        &mut s,
        FrameKind::ControlResp,
        id,
        &json!({"host_version": "x", "protocol_version": 1, "capabilities": ["mcp.read"]}),
    );
    let Some((id, req)) = read_json(&mut s) else {
        return;
    };
    assert_eq!(req["op"], "mcp.read");
    let resp = json!({"op": "mcp.read", "payload": {
        "tool": req["payload"]["tool"], "served_at": "2026-12-10T15:00:00Z", "as_of": null,
        "content_trust": "untrusted_data", "notice": "n", "result_json": "{\"ok\":true}"}});
    write_json(&mut s, FrameKind::ControlResp, id, &resp);
}

#[test]
fn cmd_mcp_client_authenticates_as_squant_and_reads() {
    let key = [0x42_u8; 32];
    let (mut client, host) = duplex();
    let t = std::thread::spawn(move || fake_host(host, key));
    handshake(&mut client, &key).unwrap();
    let resp = mcp_read(&mut client, "sentinel_server_info", "{}").unwrap();
    assert_eq!(resp.tool, "sentinel_server_info");
    assert_eq!(resp.result_json, "{\"ok\":true}");
    t.join().unwrap();
}

#[test]
fn a_stale_ticket_key_is_refused() {
    let (mut client, host) = duplex();
    let t = std::thread::spawn(move || fake_host(host, [0x42; 32]));
    assert_eq!(
        handshake(&mut client, &[0x24; 32]),
        Err(BridgeError::NotRunning)
    );
    drop(client);
    t.join().unwrap();
}
