//! Worker channel: length-prefixed frames on the worker's stdio.
//!
//! Frame: `u32 LE header_len ‖ u32 LE blob_len ‖ header (UTF-8 JSON control message) ‖ blob`.
//! The header is control-plane JSON only (≤ 1 MiB); tabular data always travels in the blob
//! as Arrow IPC stream bytes (Rules S3/D4), never as JSON rows. The worker writes frames to a
//! private duplicate of its original stdout; `print` output and fd-level writes are routed to
//! log frames and stderr, so user code cannot corrupt the channel.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::jobs::JobKind;
use crate::SQuantError;

/// Largest control header.
pub const MAX_HEADER_BYTES: usize = 1024 * 1024;
/// Largest blob (one Arrow IPC table).
pub const MAX_BLOB_BYTES: usize = 1024 * 1024 * 1024;

/// Host → worker messages.
#[derive(Debug, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum HostMsg<'a> {
    /// Run one job.
    Job {
        job_id: u64,
        kind: &'a JobKind,
        args: &'a Value,
        /// Knowledge ceiling (RFC 3339 UTC); every data call is clamped to it.
        as_of: String,
        project_root: Option<String>,
        scratch_dir: String,
        network: bool,
        seed: Option<u64>,
    },
    /// Answer to a worker `call` (the blob carries Arrow IPC bytes when `meta.arrow`).
    Reply {
        call_id: u64,
        ok: bool,
        error: Option<String>,
        meta: Value,
    },
}

/// Worker → host messages.
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum WorkerMsg {
    Ready {
        pid: u32,
        #[serde(default)]
        python: String,
    },
    Log {
        job_id: u64,
        stream: String,
        line: String,
    },
    Progress {
        job_id: u64,
        pct: f64,
        #[serde(default)]
        message: String,
    },
    Output {
        job_id: u64,
        id: String,
        kind: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        meta: Value,
        #[serde(default)]
        rows: Option<u64>,
    },
    Call {
        job_id: u64,
        call_id: u64,
        method: String,
        #[serde(default)]
        params: Value,
    },
    Done {
        job_id: u64,
        status: String,
        #[serde(default)]
        error_kind: Option<String>,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        traceback: Option<String>,
        #[serde(default)]
        result: Value,
    },
}

/// Writes one frame.
pub(crate) async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    header: &HostMsg<'_>,
    blob: &[u8],
) -> Result<(), SQuantError> {
    let header = serde_json::to_vec(header).map_err(|e| SQuantError::Protocol(e.to_string()))?;
    if header.len() > MAX_HEADER_BYTES || blob.len() > MAX_BLOB_BYTES {
        return Err(SQuantError::Protocol("frame too large".into()));
    }
    let mut prefix = [0u8; 8];
    prefix[..4].copy_from_slice(
        &u32::try_from(header.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    prefix[4..].copy_from_slice(&u32::try_from(blob.len()).unwrap_or(u32::MAX).to_le_bytes());
    let io = |e| SQuantError::io("write worker frame", e);
    w.write_all(&prefix).await.map_err(io)?;
    w.write_all(&header).await.map_err(io)?;
    if !blob.is_empty() {
        w.write_all(blob).await.map_err(io)?;
    }
    w.flush().await.map_err(io)
}

/// Reads one frame; `Ok(None)` on a clean EOF at a frame boundary.
pub(crate) async fn read_frame<R: AsyncRead + Unpin>(
    r: &mut R,
) -> Result<Option<(WorkerMsg, Vec<u8>)>, SQuantError> {
    let mut prefix = [0u8; 8];
    match r.read_exact(&mut prefix[..1]).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(SQuantError::io("read worker frame", e)),
    }
    r.read_exact(&mut prefix[1..])
        .await
        .map_err(|e| SQuantError::Protocol(format!("truncated frame: {e}")))?;
    let header_len = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]) as usize;
    let blob_len = u32::from_le_bytes([prefix[4], prefix[5], prefix[6], prefix[7]]) as usize;
    if header_len > MAX_HEADER_BYTES || blob_len > MAX_BLOB_BYTES {
        return Err(SQuantError::Protocol("frame too large".into()));
    }
    let mut header = vec![0u8; header_len];
    r.read_exact(&mut header)
        .await
        .map_err(|e| SQuantError::Protocol(format!("truncated frame header: {e}")))?;
    let mut blob = vec![0u8; blob_len];
    r.read_exact(&mut blob)
        .await
        .map_err(|e| SQuantError::Protocol(format!("truncated frame blob: {e}")))?;
    let msg = serde_json::from_slice(&header)
        .map_err(|e| SQuantError::Protocol(format!("bad frame header: {e}")))?;
    Ok(Some((msg, blob)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn raw(header: &[u8], blob: &[u8]) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(&u32::try_from(header.len()).unwrap().to_le_bytes());
        f.extend_from_slice(&u32::try_from(blob.len()).unwrap().to_le_bytes());
        f.extend_from_slice(header);
        f.extend_from_slice(blob);
        f
    }

    #[tokio::test]
    async fn frames_round_trip_and_eof() {
        let bytes = raw(br#"{"t":"ready","pid":7,"python":"3.12"}"#, b"xyz");
        let mut r = bytes.as_slice();
        let (msg, blob) = read_frame(&mut r).await.unwrap().unwrap();
        assert!(matches!(msg, WorkerMsg::Ready { pid: 7, .. }));
        assert_eq!(blob, b"xyz");
        assert!(read_frame(&mut r).await.unwrap().is_none());

        let mut out = Vec::new();
        let reply = HostMsg::Reply {
            call_id: 3,
            ok: true,
            error: None,
            meta: serde_json::json!({"arrow": true}),
        };
        write_frame(&mut out, &reply, b"ARROW").await.unwrap();
        assert_eq!(&out[out.len() - 5..], b"ARROW");
        let header: Value = serde_json::from_slice(&out[8..out.len() - 5]).unwrap();
        assert_eq!(header["t"], "reply");
        assert_eq!(header["call_id"], 3);
    }

    #[tokio::test]
    async fn malformed_and_oversized_frames_are_protocol_errors() {
        let bytes = raw(b"not json", b"");
        assert!(matches!(
            read_frame(&mut bytes.as_slice()).await,
            Err(SQuantError::Protocol(_))
        ));
        let mut huge = Vec::new();
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        huge.extend_from_slice(&0u32.to_le_bytes());
        assert!(matches!(
            read_frame(&mut huge.as_slice()).await,
            Err(SQuantError::Protocol(_))
        ));
        let truncated = &raw(br#"{"t":"ready","pid":1}"#, b"")[..5];
        assert!(read_frame(&mut &truncated[..]).await.is_err());
    }
}
