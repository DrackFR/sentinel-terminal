//! Adjustment-parity reference values (SPEC-0015 §7: "the reference values are produced by an
//! M1 Rust test from `sentinel_core` and committed under `tests/fixtures/query/`").
//!
//! The M2 parity test runs the generated SQL over these bars/events and compares with the
//! committed closes (1e-10 relative); it never re-implements the reference. The fixture covers
//! splits, a reverse split, a bonus, a dividend, a JCP, an event announced after `as_of`, an
//! event going ex after `as_of`, and back-adjustment relative to intermediate cut-offs `d`
//! (the `ts.*` window rule of §4.7.1). `SQQ_BLESS=1` rewrites the fixture after review.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use jiff::civil::{date, Date};
use jiff::Timestamp;
use sentinel_core::{
    compute_adjusted_ohlcv, CorporateActionEvent, CorporateActionKind, CurrencyCode, Figi,
    PriceAdjustmentMode, ProviderId, RawOhlcvBar,
};

const NS_DAY: i64 = 86_400_000_000_000;

fn day_ns(d: Date) -> i64 {
    sentinel_squant::query::dates::epoch_day(d) * NS_DAY
}

fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn bars() -> Vec<RawOhlcvBar> {
    let mut out = Vec::new();
    let mut d = date(2024, 1, 2);
    let mut i = 0.0f64;
    while d <= date(2024, 12, 31) {
        if !matches!(
            d.weekday(),
            jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday
        ) {
            // Raw prices fall on each share-ratio ex-date like a real series would.
            let level = if d < date(2024, 3, 11) {
                100.0
            } else if d < date(2024, 10, 7) {
                50.0
            } else if d < date(2024, 11, 11) {
                500.0
            } else {
                500.0 / 1.1
            };
            let px = level * (1.0 + 0.001 * i);
            out.push(RawOhlcvBar {
                timestamp_ns: day_ns(d),
                open: px,
                high: px * 1.01,
                low: px * 0.99,
                close: px,
                volume: 1_000.0 + i,
            });
            i += 1.0;
        }
        d = d.tomorrow().unwrap();
    }
    out
}

fn event(
    kind: CorporateActionKind,
    ex: Date,
    known: &str,
    num: f64,
    den: f64,
    cash: Option<f64>,
) -> CorporateActionEvent {
    CorporateActionEvent {
        figi: Figi::parse("BBG00SQA0A04").unwrap(),
        kind,
        ex_date: ex,
        record_date: None,
        pay_date: None,
        known_at: ts(known),
        ratio_numerator: num,
        ratio_denominator: den,
        cash_amount: cash,
        currency: CurrencyCode::parse("BRL").unwrap(),
        source_provider: ProviderId::new("fixture").unwrap(),
    }
}

fn events() -> Vec<CorporateActionEvent> {
    use CorporateActionKind as K;
    vec![
        event(
            K::Split,
            date(2024, 3, 11),
            "2024-03-01T12:00:00Z",
            2.0,
            1.0,
            None,
        ),
        event(
            K::Dividend,
            date(2024, 5, 6),
            "2024-04-20T12:00:00Z",
            1.0,
            1.0,
            Some(0.5),
        ),
        event(
            K::Jcp,
            date(2024, 8, 5),
            "2024-07-25T12:00:00Z",
            1.0,
            1.0,
            Some(0.3),
        ),
        event(
            K::ReverseSplit,
            date(2024, 10, 7),
            "2024-09-25T12:00:00Z",
            1.0,
            10.0,
            None,
        ),
        event(
            K::Bonus,
            date(2024, 11, 11),
            "2024-11-01T12:00:00Z",
            11.0,
            10.0,
            None,
        ),
        // Announced after as_of: must never adjust anything.
        event(
            K::Dividend,
            date(2024, 12, 20),
            "2025-01-15T12:00:00Z",
            1.0,
            1.0,
            Some(1.0),
        ),
        // Goes ex after as_of: must never adjust anything.
        event(
            K::Split,
            date(2025, 1, 10),
            "2024-12-01T12:00:00Z",
            3.0,
            1.0,
            None,
        ),
    ]
}

fn kind_name(k: CorporateActionKind) -> &'static str {
    match k {
        CorporateActionKind::Split => "split",
        CorporateActionKind::ReverseSplit => "reverse_split",
        CorporateActionKind::Dividend => "dividend",
        CorporateActionKind::Jcp => "jcp",
        CorporateActionKind::Bonus => "bonus",
        CorporateActionKind::Subscription => "subscription",
        CorporateActionKind::Spinoff => "spinoff",
    }
}

fn build() -> String {
    let raw = bars();
    let ev = events();
    let cutoffs = [
        "2024-06-28T23:59:59.999999999Z",
        "2024-09-30T23:59:59.999999999Z",
        "2024-12-31T21:00:00Z",
    ];
    let mut views = Vec::new();
    for c in cutoffs {
        for (mode, name) in [
            (PriceAdjustmentMode::SplitAdjusted, "split_adjusted"),
            (PriceAdjustmentMode::TotalReturn, "total_return"),
        ] {
            let adj = compute_adjusted_ohlcv(&raw, &ev, mode, ts(c)).unwrap();
            let cut_ns = i64::try_from(ts(c).as_nanosecond()).unwrap();
            let rows: Vec<serde_json::Value> = adj
                .iter()
                .filter(|b| b.timestamp_ns <= cut_ns)
                .map(|b| serde_json::json!([b.timestamp_ns, b.close, b.volume]))
                .collect();
            views.push(serde_json::json!({ "cutoff": c, "cutoff_ns": cut_ns, "mode": name, "timestamp_ns_close_volume": rows }));
        }
    }
    let doc = serde_json::json!({
        "about": "sentinel_core::compute_adjusted_ohlcv reference for the SQQ adjustment parity test (SPEC-0015 M2)",
        "figi": "BBG00SQA0A04",
        "bars": raw.iter().map(|b| serde_json::json!([b.timestamp_ns, b.open, b.high, b.low, b.close, b.volume])).collect::<Vec<_>>(),
        "events": ev.iter().map(|e| serde_json::json!({
            "kind": kind_name(e.kind),
            "ex_date": e.ex_date.to_string(),
            "known_at_ns": i64::try_from(e.known_at.as_nanosecond()).unwrap(),
            "ratio_numerator": e.ratio_numerator,
            "ratio_denominator": e.ratio_denominator,
            "cash_amount": e.cash_amount,
        })).collect::<Vec<_>>(),
        "views": views,
    });
    let mut s = serde_json::to_string(&doc).unwrap();
    s.push('\n');
    s
}

#[test]
fn adjustment_reference_matches_sentinel_core() {
    let got = build();
    let path = support::fixtures().join("adjustment_reference.json");
    if std::env::var("SQQ_BLESS").is_ok_and(|v| v == "1") {
        std::fs::write(&path, &got).unwrap();
    }
    let want = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        want,
        got,
        "core adjustment output changed; review and bless {}",
        path.display()
    );
    // Sanity: under rolling semantics the as-traded level at d equals the raw close.
    let v: serde_json::Value = serde_json::from_str(&got).unwrap();
    let raw_last = v["bars"].as_array().unwrap().last().unwrap()[4]
        .as_f64()
        .unwrap();
    let final_view = v["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["mode"] == "split_adjusted" && x["cutoff"] == "2024-12-31T21:00:00Z")
        .unwrap();
    let adj_last = final_view["timestamp_ns_close_volume"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()[1]
        .as_f64()
        .unwrap();
    assert!(
        (raw_last - adj_last).abs() < 1e-12,
        "the bar at as_of is never adjusted"
    );
}
