//! Binary Apache Arrow IPC transport helpers and the anti-JSON guard (SPEC-0006 §4.4,
//! Rules S3 and D4).
//!
//! Analytical results above [`ARROW_ONLY_ROW_THRESHOLD`] rows travel only as Arrow IPC
//! stream bytes (a `tauri::ipc::Response` or an `SNF1` channel frame). Every
//! JSON-returning command whose result is a collection calls [`json_guard`] first.

use arrow_array::RecordBatch;
use arrow_ipc::reader::StreamReader;
use arrow_ipc::writer::StreamWriter;
use arrow_schema::{ArrowError, Schema};
use sentinel_core::ARROW_ONLY_ROW_THRESHOLD;

use crate::ipc_error::IpcError;

/// Fails with [`IpcError::JsonAnalyticalPayloadForbidden`] above 1,000 rows.
///
/// # Errors
///
/// When `rows > ARROW_ONLY_ROW_THRESHOLD`.
pub fn json_guard(rows: usize) -> Result<(), IpcError> {
    if rows > ARROW_ONLY_ROW_THRESHOLD {
        return Err(IpcError::JsonAnalyticalPayloadForbidden {
            rows: u32::try_from(rows).unwrap_or(u32::MAX),
        });
    }
    Ok(())
}

/// Encodes one record batch as an Arrow IPC stream (schema, the batch, EOS).
///
/// # Errors
///
/// Any Arrow writer failure.
pub fn encode_stream(batch: &RecordBatch) -> Result<Vec<u8>, ArrowError> {
    let mut bytes = Vec::with_capacity(batch.get_array_memory_size() + 512);
    {
        let mut writer = StreamWriter::try_new(&mut bytes, &batch.schema())?;
        writer.write(batch)?;
        writer.finish()?;
    }
    Ok(bytes)
}

/// Encodes a schema-only Arrow IPC stream (schema message + EOS, no record batch).
///
/// # Errors
///
/// Any Arrow writer failure.
pub fn schema_only_stream(schema: &Schema) -> Result<Vec<u8>, ArrowError> {
    let mut bytes = Vec::with_capacity(512);
    {
        let mut writer = StreamWriter::try_new(&mut bytes, schema)?;
        writer.finish()?;
    }
    Ok(bytes)
}

/// Decodes every record batch of an Arrow IPC stream (tests, benches, fidelity checks).
///
/// # Errors
///
/// Any Arrow reader failure.
pub fn decode_stream(bytes: &[u8]) -> Result<Vec<RecordBatch>, ArrowError> {
    let reader = StreamReader::try_new(std::io::Cursor::new(bytes), None)?;
    reader.collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use sentinel_core::{ohlcv_arrow_schema, AnalyticalBatch, RawOhlcvBar};

    #[test]
    fn guard_allows_threshold_and_rejects_above() {
        assert!(json_guard(0).is_ok());
        assert!(json_guard(1_000).is_ok());
        assert_eq!(
            json_guard(1_001),
            Err(IpcError::JsonAnalyticalPayloadForbidden { rows: 1_001 })
        );
    }

    #[test]
    fn stream_round_trip_is_bit_exact() {
        let bars: Vec<RawOhlcvBar> = (0..10)
            .map(|i| RawOhlcvBar {
                timestamp_ns: i,
                open: f64::from(i as i32) + 0.1,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                volume: 100.0,
            })
            .collect();
        let batch = AnalyticalBatch::from_ohlcv(&bars).unwrap();
        let bytes = encode_stream(batch.record_batch()).unwrap();
        let decoded = decode_stream(&bytes).unwrap();
        assert_eq!(decoded.len(), 1);
        let back = AnalyticalBatch::new(decoded[0].clone())
            .to_ohlcv_bars()
            .unwrap();
        assert_eq!(back, bars);
    }

    #[test]
    fn schema_only_stream_has_no_batches() {
        let bytes = schema_only_stream(&ohlcv_arrow_schema()).unwrap();
        let reader = StreamReader::try_new(std::io::Cursor::new(&bytes), None).unwrap();
        assert_eq!(reader.schema().as_ref(), &ohlcv_arrow_schema());
        assert_eq!(reader.count(), 0);
    }
}
