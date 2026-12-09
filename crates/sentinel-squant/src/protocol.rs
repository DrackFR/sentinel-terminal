//! Framed binary control protocol between the host and a sandboxed Python process.
//!
//! Frame: `u32 LE header_len ‖ u32 LE blob_len ‖ header (UTF-8 JSON) ‖ blob`. Headers are
//! control-plane JSON (<= 64 KiB, every array <= 1,000 elements, checked by `json_guard`);
//! blobs carry opaque control payloads (job arguments, host-call payloads, <= 1 MiB). Arrow
//! data never travels in frames: only [`ShmBatchDescriptor`]s do. The codec is generic over
//! `AsyncRead`/`AsyncWrite` so a named-pipe / Unix-socket host channel can reuse it.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::json_guard::{self, MAX_HOST_PAYLOAD_BYTES};
use crate::shm_bridge::ShmBatchDescriptor;
use crate::SQuantError;

/// Maximum header size.
pub(crate) const MAX_HEADER_BYTES: usize = 64 * 1024;

/// Host → worker messages.
#[derive(Debug, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum HostMsg<'a> {
    Ping {
        seq: u64,
    },
    Job {
        job_id: u64,
        nonce: &'a str,
        kind: KindMsg<'a>,
        project_root: Option<&'a str>,
        inputs: &'a [ShmBatchDescriptor],
        as_of_ceiling: String,
        as_of_ceiling_ns: String,
        seed: Option<u64>,
        host_services: Vec<&'a str>,
    },
    HostReply {
        call_id: u64,
        ok: bool,
        error_kind: Option<&'a str>,
        message: Option<String>,
        outputs: Vec<ShmBatchDescriptor>,
    },
}

/// Job kind as sent to the worker.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum KindMsg<'a> {
    Script { entry: &'a str },
    Callable { module: &'a str, function: &'a str },
    DotWidget { name: &'a str },
}

/// Worker → host messages.
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum WorkerMsg {
    Ready {
        pid: u32,
        python: String,
        #[serde(default)]
        limits: serde_json::Value,
    },
    Pong {
        seq: u64,
    },
    Progress {
        job_id: u64,
        pct: u8,
        message: String,
    },
    Log {
        job_id: u64,
        level: String,
        line: String,
    },
    Output {
        job_id: u64,
        id: String,
        batch: ShmBatchDescriptor,
    },
    HostCall {
        job_id: u64,
        call_id: u64,
        nonce: String,
        service: String,
        method: String,
        #[serde(default)]
        inputs: Vec<ShmBatchDescriptor>,
    },
    Done {
        job_id: u64,
        status: String,
        #[serde(default)]
        error_kind: Option<String>,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        peak_rss_mb: u64,
        #[serde(default)]
        threads_leaked: bool,
    },
}

/// Writes one frame.
pub(crate) async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    header: &HostMsg<'_>,
    blob: &[u8],
) -> Result<(), SQuantError> {
    let header = serde_json::to_vec(header).map_err(|e| SQuantError::Protocol(e.to_string()))?;
    if header.len() > MAX_HEADER_BYTES {
        return Err(SQuantError::ControlPayloadTooLarge {
            len: header.len(),
            max: MAX_HEADER_BYTES,
        });
    }
    if blob.len() > MAX_HOST_PAYLOAD_BYTES {
        return Err(SQuantError::ControlPayloadTooLarge {
            len: blob.len(),
            max: MAX_HOST_PAYLOAD_BYTES,
        });
    }
    let mut frame = Vec::with_capacity(8 + header.len() + blob.len());
    frame.extend_from_slice(&(header.len() as u32).to_le_bytes());
    frame.extend_from_slice(&(blob.len() as u32).to_le_bytes());
    frame.extend_from_slice(&header);
    frame.extend_from_slice(blob);
    w.write_all(&frame)
        .await
        .map_err(|e| SQuantError::io("write control frame", e))?;
    w.flush()
        .await
        .map_err(|e| SQuantError::io("flush control frame", e))
}

/// Reads one frame; `Ok(None)` on a clean EOF at a frame boundary.
///
/// Rejects oversized frames and headers carrying analytical JSON arrays
/// ([`SQuantError::JsonAnalyticalPayloadForbidden`]).
pub(crate) async fn read_frame<R: AsyncRead + Unpin>(
    r: &mut R,
) -> Result<Option<(WorkerMsg, Vec<u8>)>, SQuantError> {
    let mut prefix = [0u8; 8];
    match r.read_exact(&mut prefix[..1]).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(SQuantError::io("read control frame", e)),
    }
    r.read_exact(&mut prefix[1..])
        .await
        .map_err(|e| SQuantError::Protocol(format!("truncated frame prefix: {e}")))?;
    let header_len = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]) as usize;
    let blob_len = u32::from_le_bytes([prefix[4], prefix[5], prefix[6], prefix[7]]) as usize;
    if header_len > MAX_HEADER_BYTES {
        return Err(SQuantError::ControlPayloadTooLarge {
            len: header_len,
            max: MAX_HEADER_BYTES,
        });
    }
    if blob_len > MAX_HOST_PAYLOAD_BYTES {
        return Err(SQuantError::ControlPayloadTooLarge {
            len: blob_len,
            max: MAX_HOST_PAYLOAD_BYTES,
        });
    }
    let mut header = vec![0u8; header_len];
    r.read_exact(&mut header)
        .await
        .map_err(|e| SQuantError::Protocol(format!("truncated frame header: {e}")))?;
    let mut blob = vec![0u8; blob_len];
    r.read_exact(&mut blob)
        .await
        .map_err(|e| SQuantError::Protocol(format!("truncated frame blob: {e}")))?;
    let value: serde_json::Value = serde_json::from_slice(&header)
        .map_err(|e| SQuantError::Protocol(format!("frame header is not JSON: {e}")))?;
    json_guard::check_value(&value)?;
    let msg = serde_json::from_value(value)
        .map_err(|e| SQuantError::Protocol(format!("unknown frame: {e}")))?;
    Ok(Some((msg, blob)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn raw_frame(header: &[u8], blob: &[u8]) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(&(header.len() as u32).to_le_bytes());
        f.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        f.extend_from_slice(header);
        f.extend_from_slice(blob);
        f
    }

    #[tokio::test]
    async fn frames_round_trip_and_eof() {
        let bytes = raw_frame(br#"{"t":"pong","seq":7}"#, b"xyz");
        let mut r = bytes.as_slice();
        let (msg, blob) = read_frame(&mut r).await.unwrap().unwrap();
        assert!(matches!(msg, WorkerMsg::Pong { seq: 7 }));
        assert_eq!(blob, b"xyz");
        assert!(read_frame(&mut r).await.unwrap().is_none());

        let mut out = Vec::new();
        write_frame(&mut out, &HostMsg::Ping { seq: 3 }, b"")
            .await
            .unwrap();
        assert_eq!(&out[8..], br#"{"t":"ping","seq":3}"#);
    }

    #[tokio::test]
    async fn analytical_json_frames_are_rejected() {
        let rows: Vec<u32> = (0..5_000).collect();
        let header = serde_json::to_vec(&serde_json::json!({
            "t": "log", "job_id": 1, "level": "info", "line": "x", "rows": rows
        }))
        .unwrap();
        let bytes = raw_frame(&header, b"");
        let mut r = bytes.as_slice();
        assert!(matches!(
            read_frame(&mut r).await,
            Err(SQuantError::JsonAnalyticalPayloadForbidden {
                elements: 5_000,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn malformed_frames_are_protocol_errors() {
        let bytes = raw_frame(b"not json", b"");
        assert!(matches!(
            read_frame(&mut bytes.as_slice()).await,
            Err(SQuantError::Protocol(_))
        ));
        let mut huge = Vec::new();
        huge.extend_from_slice(&(u32::MAX).to_le_bytes());
        huge.extend_from_slice(&0u32.to_le_bytes());
        assert!(matches!(
            read_frame(&mut huge.as_slice()).await,
            Err(SQuantError::ControlPayloadTooLarge { .. })
        ));
        let truncated = &raw_frame(br#"{"t":"pong","seq":1}"#, b"")[..5];
        assert!(read_frame(&mut &truncated[..]).await.is_err());
    }
}
