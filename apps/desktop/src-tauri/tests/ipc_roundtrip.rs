//! SPEC-0006 §5.2: in-process IPC round trip of 100,000 OHLCV bars through
//! `tauri::test::mock_builder()` + `build_app` + `get_ipc_response`. Exact numeric fidelity
//! is gated; the wall time (DuckDB scan included) is recorded, not gated.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use std::time::Instant;

use common::app::{minute_bars, seed_bars, state_with_storage, Harness};
use common::{figi, T0};
use sentinel_core::AnalyticalBatch;
use sentinel_desktop_lib::arrow_ipc::decode_stream;
use serde_json::json;

#[test]
fn fetch_ohlcv_arrow_round_trips_100k_bars_bit_exact() {
    const ROWS: usize = 100_000;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let f = figi(40);
    let bars = minute_bars(T0, ROWS);
    seed_bars(state.storage().unwrap(), &f, &bars);
    let h = Harness::new(state);
    let last = bars.last().unwrap().timestamp_ns;
    let args = json!({ "args": {
        "figi": f.as_str(),
        "startNs": T0.to_string(),
        "endNs": last.to_string(),
        "mode": "Raw",
        "asOfUtc": "2099-01-01T00:00:00Z",
    }});
    let mut timings = Vec::new();
    let mut bytes = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        bytes = h.invoke_raw("fetch_ohlcv_arrow", args.clone()).unwrap();
        timings.push(start.elapsed());
    }
    let decoded: Vec<_> = decode_stream(&bytes)
        .unwrap()
        .into_iter()
        .flat_map(|b| AnalyticalBatch::new(b).to_ohlcv_bars().unwrap())
        .collect();
    assert_eq!(decoded.len(), ROWS);
    for (got, want) in decoded.iter().zip(&bars) {
        assert_eq!(got.timestamp_ns, want.timestamp_ns);
        for (g, w) in [
            (got.open, want.open),
            (got.high, want.high),
            (got.low, want.low),
            (got.close, want.close),
            (got.volume, want.volume),
        ] {
            assert_eq!(g.to_bits(), w.to_bits());
        }
    }
    timings.sort_unstable();
    println!(
        "RECORDED ipc_roundtrip fetch_ohlcv_arrow rows={ROWS} ipc_bytes={} runs={} min={:.3} ms median={:.3} ms max={:.3} ms (DuckDB scan included, not gated)",
        bytes.len(),
        timings.len(),
        timings[0].as_secs_f64() * 1e3,
        timings[timings.len() / 2].as_secs_f64() * 1e3,
        timings[timings.len() - 1].as_secs_f64() * 1e3,
    );
}
