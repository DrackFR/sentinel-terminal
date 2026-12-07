//! SPEC-0006 §4.2.5: one golden `SNF1` byte fixture shared by this Rust encoder test and the
//! TS `frame.ts` vitest (`src/ipc/fixtures/snf1-golden.hex`). Regenerate with
//! `SENTINEL_WRITE_GOLDEN=1`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use sentinel_core::{stream_status_arrow_schema, AnalyticalBatch};
use sentinel_desktop_lib::arrow_ipc::{decode_stream, encode_stream};
use sentinel_desktop_lib::datahub::frame::{decode_frame, encode_frame};
use sentinel_desktop_lib::datahub::{FrameHeaderDto, FrameKindDto, FreshnessCodeDto};

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src/ipc/fixtures/snf1-golden.hex")
}

fn golden_header() -> FrameHeaderDto {
    FrameHeaderDto {
        topic: "market:quote:SNGLP0000012".into(),
        kind: FrameKindDto::Freshness,
        seq: "42".into(),
        code: FreshnessCodeDto::L,
        source_provider: "loopback".into(),
        updated_at_utc: "2026-01-01T00:00:00Z".into(),
        rows: 0,
        dropped: 3,
        resync_required: true,
    }
}

fn golden_frame() -> Vec<u8> {
    let body = AnalyticalBatch::from_stream_status(&[]).unwrap();
    encode_frame(
        &golden_header(),
        &encode_stream(body.record_batch()).unwrap(),
    )
    .unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn encoder_matches_the_shared_golden_fixture() {
    let frame = golden_frame();
    if std::env::var_os("SENTINEL_WRITE_GOLDEN").is_some_and(|v| v == "1") {
        std::fs::write(fixture_path(), hex(&frame)).unwrap();
    }
    let golden = std::fs::read_to_string(fixture_path()).unwrap();
    assert_eq!(golden.trim(), hex(&frame));
}

#[test]
fn golden_fixture_decodes_to_header_and_zero_row_status_stream() {
    let frame = golden_frame();
    assert_eq!(&frame[..4], b"SNF1");
    let (header, body) = decode_frame(&frame).unwrap();
    assert_eq!(header, golden_header());
    let batches = decode_stream(body).unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].num_rows(), 0);
    assert_eq!(batches[0].schema().as_ref(), &stream_status_arrow_schema());
}
