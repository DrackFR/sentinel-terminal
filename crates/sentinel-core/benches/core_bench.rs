//! Criterion benchmarks for the SPEC-0002 performance budgets (section 5).
//!
//! | bench id                           | budget            |
//! | ---------------------------------- | ----------------- |
//! | `compute_adjusted_ohlcv_100k_50ca` | p95 < 5.0 ms      |
//! | `ohlcv_record_batch_100k`          | median < 2.0 ms   |
//! | `parse_command_input`              | p95 < 10 us       |
//! | `select_pit_series_50k`            | p95 < 3.0 ms      |

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use criterion::{criterion_group, criterion_main, Criterion};
use sentinel_core::{
    compute_adjusted_ohlcv, parse_command_input, select_pit_series, AnalyticalBatch,
    CorporateActionEvent, CorporateActionKind, CurrencyCode, Figi, MacroObservation,
    PointInTimeQuery, PriceAdjustmentMode, ProviderId, RawOhlcvBar, SeriesId, VintageId,
};

const NANOS_PER_MINUTE: i64 = 60_000_000_000;

fn utc(y: i32, m: u32, d: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).single().unwrap()
}

/// 100k one-minute bars starting 2020-01-01T00:00Z (~69 days).
fn bars(n: usize) -> Vec<RawOhlcvBar> {
    let start = utc(2020, 1, 1).timestamp() * 1_000_000_000;
    (0..n)
        .map(|i| {
            let p = 100.0 + (i % 997) as f64 * 0.01;
            RawOhlcvBar {
                timestamp_ns: start + i as i64 * NANOS_PER_MINUTE,
                open: p,
                high: p + 0.5,
                low: p - 0.5,
                close: p + 0.1,
                volume: 1_000.0 + (i % 13) as f64,
            }
        })
        .collect()
}

/// 50 dated actions (splits, reverse splits, dividends, JCP) spread across the bar range.
fn actions() -> Vec<CorporateActionEvent> {
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let currency = CurrencyCode::parse("USD").unwrap();
    let provider = ProviderId::new("bench").unwrap();
    let first_ex = NaiveDate::from_ymd_opt(2020, 1, 3).unwrap();
    (0..50)
        .map(|i| {
            let (kind, num, den, cash) = match i % 5 {
                0 => (CorporateActionKind::Split, 2.0, 1.0, None),
                1 => (CorporateActionKind::Dividend, 1.0, 1.0, Some(0.25)),
                2 => (CorporateActionKind::Jcp, 1.0, 1.0, Some(0.10)),
                3 => (CorporateActionKind::Bonus, 11.0, 10.0, None),
                _ => (CorporateActionKind::ReverseSplit, 1.0, 2.0, None),
            };
            CorporateActionEvent {
                figi: figi.clone(),
                kind,
                ex_date: first_ex + Duration::days(i64::from(i)),
                record_date: None,
                pay_date: None,
                known_at: utc(2019, 12, 1),
                ratio_numerator: num,
                ratio_denominator: den,
                cash_amount: cash,
                currency: currency.clone(),
                source_provider: provider.clone(),
            }
        })
        .collect()
}

/// 50k observations: 10k reference dates x 5 vintages, ordered by release (vintage-major).
fn observations() -> (Vec<MacroObservation>, PointInTimeQuery) {
    let series = SeriesId::new("FRED:CPIAUCSL").unwrap();
    let provider = ProviderId::new("fred").unwrap();
    let base = NaiveDate::from_ymd_opt(1990, 1, 1).unwrap();
    let release0 = utc(2000, 1, 1);
    let mut out = Vec::with_capacity(50_000);
    for v in 0..5_i64 {
        let vintage = VintageId::new(format!("v{v}")).unwrap();
        for d in 0..10_000_i64 {
            out.push(MacroObservation {
                series_id: series.clone(),
                observation_date: base + Duration::days(d),
                known_at: release0 + Duration::days(v * 30 + d / 400),
                realtime_end: None,
                vintage_id: vintage.clone(),
                value: (d + v) as f64,
                is_preliminary: v == 4,
                source_provider: provider.clone(),
                snapshot_sha256: None,
            });
        }
    }
    let query = PointInTimeQuery {
        series_id: series,
        as_of_date: release0 + Duration::days(75),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    (out, query)
}

fn benches(c: &mut Criterion) {
    let raw = bars(100_000);
    let acts = actions();
    let as_of = utc(2021, 1, 1);
    c.bench_function("compute_adjusted_ohlcv_100k_50ca", |b| {
        b.iter(|| {
            compute_adjusted_ohlcv(
                black_box(&raw),
                black_box(&acts),
                PriceAdjustmentMode::TotalReturn,
                as_of,
            )
            .unwrap()
        });
    });

    c.bench_function("ohlcv_record_batch_100k", |b| {
        b.iter(|| AnalyticalBatch::from_ohlcv(black_box(&raw)).unwrap());
    });

    c.bench_function("parse_command_input", |b| {
        b.iter(|| parse_command_input(black_box("SMFT3 B3 EQ DES")).unwrap());
    });

    let (obs, query) = observations();
    c.bench_function("select_pit_series_50k", |b| {
        b.iter(|| select_pit_series(black_box(&obs), black_box(&query)));
    });
}

criterion_group!(core_benches, benches);
criterion_main!(core_benches);
