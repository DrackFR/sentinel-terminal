//! Batch H `STAT`: return statistics over daily bars synced through the real host path
//! (a fixed synthetic OHLCV source, the analytical store, the Rule D3 cutoff) and the
//! split-like move guard on raw (unadjusted) closes.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use jiff::civil::Date;
use jiff::ToSpan;
use sentinel_core::calendar::B3Sessions;
use sentinel_core::returns::{return_stats, stat_batch, stat_schema};
use sentinel_core::shp1::HostEvent;
use sentinel_core::Figi;
use sentinel_storage::AnalyticalStore;

/// The sync instant (after the last session close).
const NOW: &str = "2026-03-04T12:00:00Z";
/// Daily returns repeated over the series.
const CYCLE: [f64; 4] = [0.01, -0.005, 0.008, -0.012];
/// A 2:1 split shows on raw closes as a halving on this day.
const SPLIT_DAY: (i16, i8, i8) = (2026, 1, 15);

/// B3 session closes 2025-12-01 ..= 2026-03-02 with the cycle of returns and the split.
fn series() -> Vec<(Date, f64)> {
    let split = d(SPLIT_DAY.0, SPLIT_DAY.1, SPLIT_DAY.2);
    let mut out = Vec::new();
    let (mut day, mut c, mut i) = (d(2025, 12, 1), 100.0_f64, 0usize);
    while day <= d(2026, 3, 2) {
        if B3Sessions::is_session(day).unwrap() {
            if !out.is_empty() {
                c *= 1.0 + CYCLE[i % CYCLE.len()];
                i += 1;
                if day == split {
                    c /= 2.0;
                }
            }
            out.push((day, c));
        }
        day = day.checked_add(1.day()).unwrap();
    }
    out
}

fn bars(closes: &[(Date, f64)]) -> Vec<sentinel_core::RawOhlcvBar> {
    closes
        .iter()
        .map(|&(day, c)| {
            let mut b = bar(day);
            b.open = c;
            b.close = c;
            b.high = c * 1.01;
            b.low = c * 0.99;
            b
        })
        .collect()
}

#[tokio::test]
async fn cmd_stat_return_statistics_from_synced_bars_excluding_split_like_moves() {
    let closes = series();
    let source = FixedSource::new(FIGI_PETR4, bars(&closes));
    let t = Setup::new(NOW).source("brapi", source).boot().await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let event = wait_job(&mut events, &job_id(&resp)).await;
    let HostEvent::DataReady { row_count, .. } = event else {
        panic!("sync failed: {event:?}")
    };
    assert_eq!(row_count as usize, closes.len());

    // Read back exactly as the desktop does: raw bars known at `as_of`.
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let figi = Figi::parse(FIGI_PETR4).unwrap();
    let read = |as_of: &str| {
        let store = &store;
        let figi = &figi;
        let as_of_ns = i64::try_from(ts(as_of).as_nanosecond()).unwrap();
        async move {
            let batch = store
                .query_raw_ohlcv_arrow(figi, i64::MIN, as_of_ns, as_of_ns)
                .await
                .unwrap();
            batch
                .to_ohlcv_bars()
                .unwrap()
                .iter()
                .map(|b| {
                    let t = jiff::Timestamp::from_nanosecond(i128::from(b.timestamp_ns)).unwrap();
                    (t.to_zoned_datetime(jiff::tz::TimeZone::UTC).date(), b.close)
                })
                .collect::<Vec<_>>()
        }
    };
    let stored = read(NOW).await;
    assert_eq!(stored, closes);

    let (stats, splits) = return_stats(&stored);
    // The halving is reported and kept out of every statistic.
    assert_eq!(splits.len(), 1);
    assert_eq!(splits[0].date, d(SPLIT_DAY.0, SPLIT_DAY.1, SPLIT_DAY.2));
    assert!(
        (splits[0].ratio - (1.0 + CYCLE[splits_index(&closes) % CYCLE.len()]) / 2.0).abs() < 1e-12
    );
    let max = stats.iter().find(|s| s.id == "MAX").unwrap();
    let n_returns = closes.len() - 1;
    assert_eq!(max.observations as usize, n_returns - 1);
    assert_eq!(max.excluded, 1);
    // Compounded return without the split day.
    let split_ret = splits[0].ratio * 2.0;
    let expected = (closes.last().unwrap().1 / closes[0].1 * 2.0 / split_ret - 1.0) * 100.0;
    let got = max.total_return.unwrap();
    assert!((got - expected).abs() < 1e-9, "{got} vs {expected}");
    // Volatility and VaR come from the cycle of returns, not from the -50 % day.
    assert!(max.worst_day.unwrap() > -1.3, "{:?}", max.worst_day);
    assert!(max.var99.unwrap() < 1.3);
    assert!(max.max_drawdown.unwrap() > -5.0);
    // A 5-year window has no full history: flagged, not extrapolated.
    let five = stats.iter().find(|s| s.id == "5Y").unwrap();
    assert!(!five.covered);
    assert!(five.cagr.is_none());
    // The Arrow encoding carries every window and the split row.
    let batch = stat_batch(&stats, &splits).unwrap();
    assert_eq!(batch.schema().as_ref(), &stat_schema());
    assert_eq!(batch.num_rows(), stats.len() + 1);

    // Rule D3: mid-session on 2026-03-02 that day's close is not known yet.
    let earlier = read("2026-03-02T15:00:00Z").await;
    assert_eq!(earlier.last().unwrap().0, d(2026, 2, 27));
    assert_eq!(earlier.len(), closes.len() - 1);
}

/// Index into `CYCLE` of the split day's underlying return.
fn splits_index(closes: &[(Date, f64)]) -> usize {
    let split = d(SPLIT_DAY.0, SPLIT_DAY.1, SPLIT_DAY.2);
    closes.iter().position(|(day, _)| *day == split).unwrap() - 1
}
