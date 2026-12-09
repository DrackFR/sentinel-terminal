//! Criterion benchmarks for the SPEC-0002 and SPEC-0011 performance budgets (section 5).
//!
//! | bench id                                  | budget                  |
//! | ----------------------------------------- | ----------------------- |
//! | `compute_adjusted_ohlcv_100k_50ca`        | p95 < 5.0 ms            |
//! | `ohlcv_record_batch_100k`                 | median < 2.0 ms         |
//! | `parse_command_input`                     | p95 < 10 us             |
//! | `select_pit_series_50k`                   | p95 < 3.0 ms            |
//! | `analytical_batch_from_trades_100k`       | estimate < 5.0 ms       |
//! | `analytical_batch_from_book_deltas_100k`  | estimate < 5.0 ms       |
//! | `analytical_batch_to_ohlcv_bars_100k`     | estimate < 1.5 ms       |
//! | `envelope_validate_trade`                 | estimate < 100 ns       |
//! | `envelope_validate_book_snapshot_2x50`    | estimate < 1.0 us       |
//! | `instrument_key_parse_display`            | estimate < 250 ns       |
//! | `freshness_policy_classify`               | estimate < 20 ns / call |
//! | `b3_is_session` (SPEC-0028 §5)            | <= 200 ns               |
//! | `du_50y` (SPEC-0028 §5)                   | <= 50 us                |
//! | `market_status` (SPEC-0028 §5)            | <= 5 us                 |

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::time::Duration;

use criterion::{criterion_group, criterion_main, Criterion};
use jiff::civil::{date, Date};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use sentinel_core::{
    compute_adjusted_ohlcv, parse_command_input, select_pit_series, AnalyticalBatch, BookLevel,
    BookSide, CorporateActionEvent, CorporateActionKind, CurrencyCode, Figi, FreshnessBadge,
    FreshnessPolicy, InstrumentKey, MacroObservation, MarketTickEnvelope, MarketTickPayload,
    OrderBookDelta, OrderBookSnapshot, PointInTimeQuery, PriceAdjustmentMode, ProviderId,
    RawOhlcvBar, SeriesId, TradeSide, TradeTick, VintageId,
};

const NANOS_PER_MINUTE: i64 = 60_000_000_000;

fn utc(y: i16, m: i8, d: i8) -> Timestamp {
    TimeZone::UTC
        .to_timestamp(date(y, m, d).at(0, 0, 0, 0))
        .unwrap()
}

fn plus_days(ts: Timestamp, days: i64) -> Timestamp {
    Timestamp::from_second(ts.as_second() + days * 86_400).unwrap()
}

fn plus_days_date(d: Date, days: i64) -> Date {
    d.checked_add(Span::new().days(days)).unwrap()
}

/// 100k one-minute bars starting 2020-01-01T00:00Z (~69 days).
fn bars(n: usize) -> Vec<RawOhlcvBar> {
    let start = utc(2020, 1, 1).as_second() * 1_000_000_000;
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
    let first_ex = date(2020, 1, 3);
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
                ex_date: plus_days_date(first_ex, i64::from(i)),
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
    let base = date(1990, 1, 1);
    let release0 = utc(2000, 1, 1);
    let mut out = Vec::with_capacity(50_000);
    for v in 0..5_i64 {
        let vintage = VintageId::new(format!("v{v}")).unwrap();
        for d in 0..10_000_i64 {
            out.push(MacroObservation {
                series_id: series.clone(),
                observation_date: plus_days_date(base, d),
                known_at: plus_days(release0, v * 30 + d / 400),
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
        as_of_date: plus_days(release0, 75),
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

/// 100k trades on one venue key, 10% carrying a `trade_id`.
fn trades(n: usize) -> Vec<TradeTick> {
    let key = InstrumentKey::Venue("binance:BTCUSDT".parse().unwrap());
    (0..n)
        .map(|i| TradeTick {
            instrument: key.clone(),
            timestamp_ns: i as i64,
            price: 65_000.0 + (i % 101) as f64 * 0.5,
            size: 0.001 * (1 + i % 7) as f64,
            aggressor: if i % 2 == 0 {
                TradeSide::Buy
            } else {
                TradeSide::Sell
            },
            is_liquidation: i % 97 == 0,
            trade_id: (i % 10 == 0).then(|| format!("{i}")),
        })
        .collect()
}

/// 100k book deltas on one venue key.
fn deltas(n: usize) -> Vec<OrderBookDelta> {
    let key = InstrumentKey::Venue("binance:BTCUSDT".parse().unwrap());
    (0..n)
        .map(|i| OrderBookDelta {
            instrument: key.clone(),
            timestamp_ns: i as i64,
            sequence: i as u64,
            side: if i % 2 == 0 {
                BookSide::Bid
            } else {
                BookSide::Ask
            },
            price: 65_000.0 + (i % 101) as f64 * 0.5,
            size: (i % 5) as f64,
        })
        .collect()
}

fn envelope(topic: &str, payload: MarketTickPayload) -> MarketTickEnvelope {
    MarketTickEnvelope {
        topic: topic.parse().unwrap(),
        sequence: 1,
        received_at_ns: 2,
        freshness: FreshnessBadge::Live,
        source_provider: ProviderId::new("binance").unwrap(),
        payload,
    }
}

fn contract_benches(c: &mut Criterion) {
    let trades = trades(100_000);
    c.bench_function("analytical_batch_from_trades_100k", |b| {
        b.iter(|| AnalyticalBatch::from_trades(black_box(&trades)).unwrap());
    });

    let deltas = deltas(100_000);
    c.bench_function("analytical_batch_from_book_deltas_100k", |b| {
        b.iter(|| AnalyticalBatch::from_book_deltas(black_box(&deltas)).unwrap());
    });

    let ohlcv = AnalyticalBatch::from_ohlcv(&bars(100_000)).unwrap();
    c.bench_function("analytical_batch_to_ohlcv_bars_100k", |b| {
        b.iter(|| black_box(&ohlcv).to_ohlcv_bars().unwrap());
    });

    let key: InstrumentKey = "binance:BTCUSDT".parse().unwrap();
    let trade = envelope(
        "perp:trade:binance:BTCUSDT",
        MarketTickPayload::Trade(TradeTick {
            instrument: key.clone(),
            timestamp_ns: 1,
            price: 65_000.5,
            size: 0.25,
            aggressor: TradeSide::Buy,
            is_liquidation: false,
            trade_id: Some("123456789".into()),
        }),
    );
    c.bench_function("envelope_validate_trade", |b| {
        b.iter(|| black_box(&trade).validate().unwrap());
    });

    let level = |price: f64| BookLevel { price, size: 1.5 };
    let snapshot = envelope(
        "perp:book:binance:BTCUSDT",
        MarketTickPayload::BookSnapshot(OrderBookSnapshot {
            instrument: key,
            timestamp_ns: 1,
            sequence: 9,
            bids: (0..50).map(|i| level(65_000.0 - f64::from(i))).collect(),
            asks: (1..=50).map(|i| level(65_000.0 + f64::from(i))).collect(),
        }),
    );
    c.bench_function("envelope_validate_book_snapshot_2x50", |b| {
        b.iter(|| black_box(&snapshot).validate().unwrap());
    });

    c.bench_function("instrument_key_parse_display", |b| {
        b.iter(|| {
            black_box(
                black_box("hyperliquid:xyz:TSLA")
                    .parse::<InstrumentKey>()
                    .unwrap(),
            )
            .to_string()
        });
    });

    let policy = FreshnessPolicy::STREAMING;
    let ages = [0_u64, 59, 60, 1200, 1201, 2_592_000].map(Duration::from_secs);
    let silences = [
        None,
        Some(Duration::from_secs(30)),
        Some(Duration::from_secs(31)),
    ];
    let mut i = 0_usize;
    c.bench_function("freshness_policy_classify", |b| {
        b.iter(|| {
            i = (i + 1) % 6;
            policy.classify(black_box(ages[i]), black_box(silences[i % 3]))
        });
    });
}

/// SPEC-0028 §5 calendar budgets.
fn calendar_benches(c: &mut Criterion) {
    use sentinel_core::calendar::{status, Anbima, B3Sessions, CalendarId};
    use sentinel_core::ExchangeMic;

    let day = date(2024, 11, 20);
    // Warm the lazily built tables outside the timed loop.
    B3Sessions::is_session(day).unwrap();
    c.bench_function("b3_is_session", |b| {
        b.iter(|| B3Sessions::is_session(black_box(day)).unwrap());
    });
    let (start, end) = (date(2001, 1, 1), date(2051, 1, 1));
    c.bench_function("du_50y", |b| {
        b.iter(|| Anbima::business_days(black_box(start), black_box(end)).unwrap());
    });
    let xnys = CalendarId::Mic(ExchangeMic::parse("XNYS").unwrap());
    let at: Timestamp = "2026-03-09T14:00:00Z".parse().unwrap();
    status(&xnys, at).unwrap();
    c.bench_function("market_status", |b| {
        b.iter(|| status(black_box(&xnys), black_box(at)).unwrap());
    });
}

criterion_group!(core_benches, benches, contract_benches, calendar_benches);
criterion_main!(core_benches);
