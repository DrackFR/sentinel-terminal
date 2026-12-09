//! Mutual HMAC-SHA256 handshake (SPEC-0026 §4.3.2).
//!
//! `K_role = HMAC-SHA256(session_token, "sentinel-host-v1:role:" || role)`. Message 1
//! (`Hello`) and 3 (`Auth`) are `ControlReq` frames; 2 (`Challenge`) and 4 (`Ready`) are
//! `ControlResp` frames with the same `request_id`; payloads are the message JSON with no
//! envelope. MACs are compared in constant time (`Mac::verify_slice`). Keys, MACs and
//! the token are never logged. `Admin` is refused in M1 (daemon-only).

use hmac::{Hmac, KeyInit, Mac};
use sentinel_core::shp1::{
    client_mac_message, encode_hex, role_key_label, server_mac_message, AuthMsg, ChallengeMsg,
    ClientRole, FrameKind, HelloMsg, ReadyMsg, SHP1_NONCE_LEN, SHP1_PROTOCOL_VERSION,
};
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

use super::frame::{encode_json, read_frame, write_bytes, Frame};

type HmacSha256 = Hmac<Sha256>;

/// A 32-byte key that is wiped on drop.
pub type Key32 = Zeroizing<[u8; 32]>;

fn mac(key: &[u8], message: &[u8]) -> Option<[u8; 32]> {
    let mut m = <HmacSha256 as KeyInit>::new_from_slice(key).ok()?;
    m.update(message);
    let out = m.finalize().into_bytes();
    let mut tag = [0_u8; 32];
    tag.copy_from_slice(out.as_slice());
    Some(tag)
}

fn verify(key: &[u8], message: &[u8], tag: &[u8]) -> bool {
    let Ok(mut m) = <HmacSha256 as KeyInit>::new_from_slice(key) else {
        return false;
    };
    m.update(message);
    m.verify_slice(tag).is_ok()
}

/// `K_role` from the session token.
#[must_use]
pub fn role_key(session_token: &[u8; 32], role: ClientRole) -> Key32 {
    Zeroizing::new(mac(session_token, &role_key_label(role)).unwrap_or([0_u8; 32]))
}

fn nonce() -> Option<[u8; SHP1_NONCE_LEN]> {
    let mut bytes = [0_u8; SHP1_NONCE_LEN];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

/// Why a handshake failed (never echoes key material).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandshakeError {
    /// A malformed or unexpected frame.
    Protocol,
    /// The peer closed the stream.
    Closed,
    /// A MAC did not verify.
    BadMac,
    /// The role is refused in this build (`Admin`).
    RoleRefused,
}

fn json_frame(frame: Frame, kind: FrameKind) -> Result<(u64, String), HandshakeError> {
    match frame {
        Frame::Json(header, text) if header.frame_kind() == kind => Ok((header.request_id(), text)),
        _ => Err(HandshakeError::Protocol),
    }
}

async fn send<W: AsyncWrite + Unpin, T: serde::Serialize>(
    writer: &mut W,
    kind: FrameKind,
    request_id: u64,
    msg: &T,
) -> Result<(), HandshakeError> {
    let json = serde_json::to_string(msg).map_err(|_| HandshakeError::Protocol)?;
    let bytes = encode_json(kind, request_id, &json).ok_or(HandshakeError::Protocol)?;
    write_bytes(writer, &bytes)
        .await
        .map_err(|_| HandshakeError::Closed)
}

async fn recv<R: AsyncRead + Unpin>(
    reader: &mut R,
    kind: FrameKind,
) -> Result<(u64, String), HandshakeError> {
    let frame = read_frame(reader, true).await.map_err(|e| match e {
        super::frame::ReadError::Closed => HandshakeError::Closed,
        super::frame::ReadError::Protocol => HandshakeError::Protocol,
    })?;
    json_frame(frame, kind)
}

/// Host side. Returns the authenticated role. `ready` builds message 4 for the role.
///
/// # Errors
/// [`HandshakeError`]; the caller closes the connection.
pub async fn server_handshake<S, F>(
    stream: &mut S,
    session_token: &[u8; 32],
    ready: F,
) -> Result<ClientRole, HandshakeError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(ClientRole) -> ReadyMsg,
{
    let (request_id, text) = recv(stream, FrameKind::ControlReq).await?;
    let hello: HelloMsg = serde_json::from_str(&text).map_err(|_| HandshakeError::Protocol)?;
    let client_nonce = hello.validate().map_err(|_| HandshakeError::Protocol)?;
    let role = hello.client_role;
    if role == ClientRole::Admin {
        return Err(HandshakeError::RoleRefused);
    }
    let key = role_key(session_token, role);
    let host_nonce = nonce().ok_or(HandshakeError::Protocol)?;
    let host_mac = mac(
        key.as_slice(),
        &server_mac_message(&client_nonce, &host_nonce),
    )
    .ok_or(HandshakeError::Protocol)?;
    let challenge = ChallengeMsg {
        host_pid: std::process::id(),
        host_nonce_hex: encode_hex(&host_nonce),
        host_mac_hex: encode_hex(&host_mac),
    };
    send(stream, FrameKind::ControlResp, request_id, &challenge).await?;
    let (auth_id, text) = recv(stream, FrameKind::ControlReq).await?;
    let auth: AuthMsg = serde_json::from_str(&text).map_err(|_| HandshakeError::Protocol)?;
    let client_mac = auth.validate().map_err(|_| HandshakeError::Protocol)?;
    if !verify(
        key.as_slice(),
        &client_mac_message(role, &host_nonce, &client_nonce),
        &client_mac,
    ) {
        return Err(HandshakeError::BadMac);
    }
    send(stream, FrameKind::ControlResp, auth_id, &ready(role)).await?;
    Ok(role)
}

/// Client side (used by the host's tests; the desktop and SQuant implement the same
/// four messages over `sentinel_core::shp1`). `role_key` is `K_role`, never the token.
///
/// # Errors
/// [`HandshakeError`].
pub async fn client_handshake<S>(
    stream: &mut S,
    role: ClientRole,
    role_key: &[u8; 32],
) -> Result<ReadyMsg, HandshakeError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let client_nonce = nonce().ok_or(HandshakeError::Protocol)?;
    let hello = HelloMsg {
        protocol_version: SHP1_PROTOCOL_VERSION,
        client_role: role,
        client_nonce_hex: encode_hex(&client_nonce),
    };
    send(stream, FrameKind::ControlReq, 1, &hello).await?;
    let (_, text) = recv(stream, FrameKind::ControlResp).await?;
    let challenge: ChallengeMsg =
        serde_json::from_str(&text).map_err(|_| HandshakeError::Protocol)?;
    let (host_nonce, host_mac) = challenge.validate().map_err(|_| HandshakeError::Protocol)?;
    if !verify(
        role_key,
        &server_mac_message(&client_nonce, &host_nonce),
        &host_mac,
    ) {
        return Err(HandshakeError::BadMac);
    }
    let client_mac = mac(
        role_key,
        &client_mac_message(role, &host_nonce, &client_nonce),
    )
    .ok_or(HandshakeError::Protocol)?;
    send(
        stream,
        FrameKind::ControlReq,
        2,
        &AuthMsg {
            client_mac_hex: encode_hex(&client_mac),
        },
    )
    .await?;
    let (_, text) = recv(stream, FrameKind::ControlResp).await?;
    serde_json::from_str(&text).map_err(|_| HandshakeError::Protocol)
}

/// Decodes the supervisor's token line: exactly 64 lowercase hex chars (a trailing
/// `\n` / `\r\n` is stripped). The result is wiped on drop.
///
/// # Errors
/// `None` for any other input.
#[must_use]
pub fn decode_token(line: &str) -> Option<Key32> {
    let hex = line.trim_end_matches(['\r', '\n']);
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = Zeroizing::new([0_u8; 32]);
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, &[hi, lo]) in out.iter_mut().zip(pairs) {
        *slot = (nibble(hi)? << 4) | nibble(lo)?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn token_decoding() {
        let hex = "00ff".repeat(16);
        let key = decode_token(&format!("{hex}\n")).unwrap();
        assert_eq!(key[0], 0);
        assert_eq!(key[1], 0xff);
        assert!(decode_token(&hex.to_uppercase()).is_none());
        assert!(decode_token("abc").is_none());
    }

    #[tokio::test]
    async fn handshake_round_trip_and_wrong_token() {
        let token = [7_u8; 32];
        for (client_token, ok) in [([7_u8; 32], true), ([8_u8; 32], false)] {
            let (mut a, mut b) = tokio::io::duplex(4096);
            let server = tokio::spawn(async move {
                server_handshake(&mut a, &token, |_| ReadyMsg {
                    host_version: "t".into(),
                    protocol_version: 1,
                    capabilities: vec![],
                    vault_unlocked: false,
                    active_providers: vec![],
                })
                .await
            });
            let key = role_key(&client_token, ClientRole::Desktop);
            let client = client_handshake(&mut b, ClientRole::Desktop, &key).await;
            assert_eq!(client.is_ok(), ok);
            drop(b);
            let server = server.await.unwrap();
            if ok {
                assert_eq!(server, Ok(ClientRole::Desktop));
            } else {
                assert!(server.is_err());
            }
        }
    }
}
