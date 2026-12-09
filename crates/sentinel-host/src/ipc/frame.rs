//! Reading and writing `SHP1` frames over an async byte stream (SPEC-0026 §4.3.3).

use sentinel_core::shp1::{FrameKind, Shp1Header};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

/// A received frame. A binary-secret payload lives in a zeroizing buffer.
pub enum Frame {
    /// A JSON payload.
    Json(Shp1Header, String),
    /// A binary-secret payload (`SHP1_FLAG_BINARY_SECRET`).
    Secret(Shp1Header, Zeroizing<Vec<u8>>),
}

impl Frame {
    /// The header.
    #[must_use]
    pub fn header(&self) -> &Shp1Header {
        match self {
            Self::Json(h, _) | Self::Secret(h, _) => h,
        }
    }
}

/// A read failure.
#[derive(Debug)]
pub enum ReadError {
    /// The peer closed the stream.
    Closed,
    /// A malformed header or payload (`PROTOCOL_ERROR`, close).
    Protocol,
}

/// Reads one frame. With `handshake`, the header must also pass `check_handshake`.
///
/// # Errors
/// [`ReadError`].
pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    handshake: bool,
) -> Result<Frame, ReadError> {
    let mut head = [0_u8; Shp1Header::HEADER_LEN];
    match reader.read_exact(&mut head).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(ReadError::Closed)
        }
        Err(_) => return Err(ReadError::Closed),
    }
    let header = Shp1Header::decode(&head).map_err(|_| ReadError::Protocol)?;
    if handshake && header.check_handshake().is_err() {
        return Err(ReadError::Protocol);
    }
    let len = usize::try_from(header.payload_len()).map_err(|_| ReadError::Protocol)?;
    if header.is_binary_secret() {
        let mut buf = Zeroizing::new(vec![0_u8; len]);
        reader
            .read_exact(&mut buf)
            .await
            .map_err(|_| ReadError::Closed)?;
        Ok(Frame::Secret(header, buf))
    } else {
        let mut buf = vec![0_u8; len];
        reader
            .read_exact(&mut buf)
            .await
            .map_err(|_| ReadError::Closed)?;
        let text = String::from_utf8(buf).map_err(|_| ReadError::Protocol)?;
        Ok(Frame::Json(header, text))
    }
}

/// Encodes a JSON frame.
///
/// # Errors
/// `None` when the payload exceeds the kind's ceiling.
#[must_use]
pub fn encode_json(kind: FrameKind, request_id: u64, json: &str) -> Option<Vec<u8>> {
    sentinel_core::shp1::encode_frame(kind, request_id, json).ok()
}

/// Writes raw frame bytes.
///
/// # Errors
/// I/O errors.
pub async fn write_bytes<W: AsyncWrite + Unpin>(
    writer: &mut W,
    bytes: &[u8],
) -> std::io::Result<()> {
    writer.write_all(bytes).await?;
    writer.flush().await
}
