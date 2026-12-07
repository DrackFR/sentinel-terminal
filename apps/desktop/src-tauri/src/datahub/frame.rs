//! Frozen `SNF1` live-frame layout (SPEC-0006 §4.2.5), mirrored by `src/ipc/frame.ts`.
//!
//! ```text
//! offset 0   : [u8; 4]  magic  b"SNF1"
//! offset 4   : u32 LE   header_len   (1..=4096)
//! offset 8   : header_len bytes UTF-8 JSON = FrameHeaderDto
//! offset 8+n : Apache Arrow IPC stream bytes (schema message, ≤ 1 record batch, EOS)
//! ```
//!
//! The header carries small control metadata only, never analytical rows.

use serde::{Deserialize, Serialize};
use specta::Type;

use sentinel_core::FreshnessBadge;

/// Frame magic.
pub const MAGIC: [u8; 4] = *b"SNF1";
/// Fixed prefix: magic + `header_len`.
pub const PREFIX_LEN: usize = 8;
/// Largest accepted JSON header.
pub const MAX_HEADER_LEN: usize = 4096;

/// Freshness badge on the wire: `"A"`, `"L"`, `"S"`, `"*"` (`FreshnessBadge::symbol`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub enum FreshnessCodeDto {
    #[serde(rename = "A")]
    A,
    #[serde(rename = "L")]
    L,
    #[serde(rename = "S")]
    S,
    #[serde(rename = "*")]
    Eod,
}

impl From<FreshnessBadge> for FreshnessCodeDto {
    fn from(badge: FreshnessBadge) -> Self {
        match badge {
            FreshnessBadge::Live => Self::A,
            FreshnessBadge::DelayedShort => Self::L,
            FreshnessBadge::Stale => Self::S,
            FreshnessBadge::DelayedEod => Self::Eod,
        }
    }
}

impl FreshnessCodeDto {
    /// The glyph, identical to `FreshnessBadge::symbol()`.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::L => "L",
            Self::S => "S",
            Self::Eod => "*",
        }
    }
}

/// Payload kind of a frame (§4.2.2 / §4.2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum FrameKindDto {
    Quote,
    BookDelta,
    BookSnapshot,
    Trade,
    PerpStats,
    Status,
    Freshness,
}

/// Small control header of a live frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FrameHeaderDto {
    pub topic: String,
    pub kind: FrameKindDto,
    /// Decimal `sequence` of the last accepted envelope of the topic.
    pub seq: String,
    pub code: FreshnessCodeDto,
    pub source_provider: String,
    /// RFC 3339 UTC of the newest data-payload `timestamp_ns` (epoch if none yet).
    pub updated_at_utc: String,
    pub rows: u32,
    /// Entries dropped since the previous frame of the topic.
    pub dropped: u32,
    pub resync_required: bool,
}

/// Malformed frame (dropped and counted by the consumer, never thrown).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("frame shorter than its prefix")]
    Truncated,
    #[error("bad frame magic")]
    BadMagic,
    #[error("frame header length out of range")]
    HeaderLength,
    #[error("frame header is not valid JSON")]
    HeaderJson,
}

/// Encodes `header` + `arrow_stream` into one `SNF1` frame.
///
/// # Errors
///
/// [`FrameError::HeaderJson`] if the header cannot be serialized, and
/// [`FrameError::HeaderLength`] if it exceeds [`MAX_HEADER_LEN`].
pub fn encode_frame(header: &FrameHeaderDto, arrow_stream: &[u8]) -> Result<Vec<u8>, FrameError> {
    let json = serde_json::to_vec(header).map_err(|_| FrameError::HeaderJson)?;
    if json.is_empty() || json.len() > MAX_HEADER_LEN {
        return Err(FrameError::HeaderLength);
    }
    let header_len = u32::try_from(json.len()).map_err(|_| FrameError::HeaderLength)?;
    let mut out = Vec::with_capacity(PREFIX_LEN + json.len() + arrow_stream.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&header_len.to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(arrow_stream);
    Ok(out)
}

/// Splits a frame into its decoded header and the Arrow stream bytes (borrowed).
///
/// # Errors
///
/// Any [`FrameError`]: short buffer, bad magic, `header_len` of 0 or above
/// [`MAX_HEADER_LEN`] (or past the end), or a header that is not a valid
/// [`FrameHeaderDto`] (an unknown `kind` included).
pub fn decode_frame(bytes: &[u8]) -> Result<(FrameHeaderDto, &[u8]), FrameError> {
    let prefix = bytes.get(..PREFIX_LEN).ok_or(FrameError::Truncated)?;
    let (magic, len) = prefix.split_at(4);
    if magic != MAGIC {
        return Err(FrameError::BadMagic);
    }
    let len_bytes: [u8; 4] = len.try_into().map_err(|_| FrameError::Truncated)?;
    let header_len =
        usize::try_from(u32::from_le_bytes(len_bytes)).map_err(|_| FrameError::HeaderLength)?;
    if header_len == 0 || header_len > MAX_HEADER_LEN {
        return Err(FrameError::HeaderLength);
    }
    let end = PREFIX_LEN + header_len;
    let json = bytes.get(PREFIX_LEN..end).ok_or(FrameError::HeaderLength)?;
    let header: FrameHeaderDto =
        serde_json::from_slice(json).map_err(|_| FrameError::HeaderJson)?;
    let body = bytes.get(end..).ok_or(FrameError::Truncated)?;
    Ok((header, body))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn header() -> FrameHeaderDto {
        FrameHeaderDto {
            topic: "market:quote:BBG000B9XRY4".into(),
            kind: FrameKindDto::Quote,
            seq: "7".into(),
            code: FreshnessCodeDto::A,
            source_provider: "loopback".into(),
            updated_at_utc: "1970-01-01T00:00:00Z".into(),
            rows: 1,
            dropped: 0,
            resync_required: false,
        }
    }

    #[test]
    fn round_trips_and_borrows_the_body() {
        let frame = encode_frame(&header(), &[1, 2, 3]).unwrap();
        assert_eq!(&frame[..4], b"SNF1");
        let (h, body) = decode_frame(&frame).unwrap();
        assert_eq!(h, header());
        assert_eq!(body, &[1, 2, 3]);
    }

    #[test]
    fn header_json_is_camel_case_with_wire_enums() {
        let json = serde_json::to_string(&FrameHeaderDto {
            kind: FrameKindDto::BookSnapshot,
            code: FreshnessCodeDto::Eod,
            ..header()
        })
        .unwrap();
        assert!(json.contains("\"kind\":\"book_snapshot\""));
        assert!(json.contains("\"code\":\"*\""));
        assert!(json.contains("\"sourceProvider\""));
        assert!(json.contains("\"updatedAtUtc\""));
        assert!(json.contains("\"resyncRequired\":false"));
    }

    #[test]
    fn malformed_frames_are_rejected() {
        let good = encode_frame(&header(), &[]).unwrap();
        let mut bad_magic = good.clone();
        bad_magic[0] = b'X';
        assert_eq!(decode_frame(&bad_magic), Err(FrameError::BadMagic));
        let mut zero = good.clone();
        zero[4..8].copy_from_slice(&0_u32.to_le_bytes());
        assert_eq!(decode_frame(&zero), Err(FrameError::HeaderLength));
        let mut huge = good.clone();
        huge[4..8].copy_from_slice(&4097_u32.to_le_bytes());
        assert_eq!(decode_frame(&huge), Err(FrameError::HeaderLength));
        assert_eq!(decode_frame(&good[..5]), Err(FrameError::Truncated));
        let needle = b"\"kind\":\"quote\"";
        let at = good
            .windows(needle.len())
            .position(|w| w == needle)
            .unwrap();
        let mut unknown = good.clone();
        unknown[at + 8..at + 13].copy_from_slice(b"bogus");
        assert_eq!(decode_frame(&unknown), Err(FrameError::HeaderJson));
    }

    #[test]
    fn codes_match_core_symbols() {
        for badge in [
            FreshnessBadge::Live,
            FreshnessBadge::DelayedShort,
            FreshnessBadge::Stale,
            FreshnessBadge::DelayedEod,
        ] {
            assert_eq!(FreshnessCodeDto::from(badge).symbol(), badge.symbol());
        }
    }
}
