//! SPEC-0006 Amendment A4, milestone F-BR (X-06-A3-1): brapi daily bars are labelled
//! `00:00:00Z` of their `America/Sao_Paulo` trade date, an epoch on a different civil day in
//! UTC and São Paulo is refused, the `5m` guard uses the bar end, and the bar basis counts
//! kept bars only (Rule D3). Payloads are synthetic.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::{Figi, RawOhlcvBar};
use sentinel_providers::brapi::{
    BarBasis, Brapi, BrapiConfig, BrapiInterval, BrapiOutput, BrapiPayload, BrapiQuery,
};
use sentinel_providers::http::{ScriptedTransport, SecretString};
use sentinel_providers::ProviderError;
use tracing_subscriber::fmt::MakeWriter;

const NANOS_PER_DAY: i64 = 86_400_000_000_000;
const SYMBOL: &str = "PETR4";

fn figi() -> Figi {
    Figi::parse(FIGI_PETR4).unwrap()
}

fn provider(interval: BrapiInterval) -> Brapi {
    let t = ScriptedTransport::new();
    let mut symbols = HashMap::new();
    symbols.insert(figi(), SYMBOL.to_owned());
    let cfg = BrapiConfig {
        base_url: "https://example.invalid/api/quote".into(),
        interval,
        monthly_budget: 500_000,
    };
    Brapi::new(
        gateway(&t),
        SecretString::new("SYNTHETIC-TOKEN"),
        cfg,
        symbols,
    )
    .unwrap()
}

fn parse(interval: BrapiInterval, body: &str, as_of: &str) -> Result<BrapiOutput, ProviderError> {
    parse_bytes(interval, body.as_bytes().to_vec(), as_of)
}

fn parse_bytes(
    interval: BrapiInterval,
    body: Vec<u8>,
    as_of: &str,
) -> Result<BrapiOutput, ProviderError> {
    let resolver = StubResolver::default().with("brapi", SYMBOL, FIGI_PETR4);
    let payload = BrapiPayload {
        body,
        query: BrapiQuery {
            figi: figi(),
            symbol: SYMBOL.to_owned(),
            range: "3mo",
            interval,
            start: None,
            end: None,
            as_of: ts(as_of),
        },
        captured_at: ts(as_of),
        include_raw: true,
    };
    provider(interval).parse_bundle(&payload, &resolver)
}

fn epoch(rfc3339: &str) -> i64 {
    ts(rfc3339).as_second()
}

fn ns(rfc3339: &str) -> i64 {
    i64::try_from(ts(rfc3339).as_nanosecond()).unwrap()
}

/// One bar with `raw*` fields (as traded).
fn raw_row(date: i64) -> String {
    format!(
        r#"{{"date":{date},"open":1.0,"high":2.0,"low":0.5,"close":1.5,"volume":10,
            "rawOpen":10.0,"rawHigh":20.0,"rawLow":5.0,"rawClose":15.0}}"#
    )
}

/// One bar without `raw*` fields (adjusted scale only).
fn adjusted_row(date: i64) -> String {
    format!(r#"{{"date":{date},"open":1.0,"high":2.0,"low":0.5,"close":1.5,"volume":10}}"#)
}

fn body(rows: &[String]) -> String {
    format!(
        r#"{{"results":[{{"symbol":"{SYMBOL}","currency":"BRL","historicalDataPrice":[{}]}}]}}"#,
        rows.join(",")
    )
}

fn labels(out: &BrapiOutput) -> Vec<i64> {
    out.bars.iter().map(|b| b.timestamp_ns).collect()
}

#[test]
fn both_vendor_epoch_styles_get_the_trade_date_label() {
    let label = ns("2026-03-02T00:00:00Z");
    for vendor in [
        "2026-03-02T13:00:00Z", // 10:00 BRT
        "2026-03-02T03:00:00Z", // 00:00 BRT
    ] {
        let b = body(&[raw_row(epoch(vendor))]);
        let out = parse(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z").unwrap();
        assert_eq!(labels(&out), [label], "vendor epoch {vendor}");
    }
    // 00:00 BRST (UTC-2) on a Friday: still the Friday label.
    let b = body(&[raw_row(epoch("2018-02-09T02:00:00Z"))]);
    let out = parse(BrapiInterval::Day1, &b, "2018-02-12T12:00:00Z").unwrap();
    assert_eq!(labels(&out), [ns("2018-02-09T00:00:00Z")]);
}

#[test]
fn every_daily_label_is_a_multiple_of_a_utc_day() {
    // PF-35-6: brapi "meets (1)". Mixed epoch styles over a DST (BRST) and a non-DST span.
    let rows: Vec<String> = [
        "2018-02-08T02:00:00Z",
        "2018-02-09T02:00:00Z",
        "2026-03-02T13:00:00Z",
        "2026-03-03T03:00:00Z",
    ]
    .iter()
    .map(|e| raw_row(epoch(e)))
    .collect();
    let out = parse(BrapiInterval::Day1, &body(&rows), "2026-04-01T12:00:00Z").unwrap();
    assert_eq!(out.bars.len(), 4);
    assert!(out.bars.iter().all(|b| b.timestamp_ns % NANOS_PER_DAY == 0));
}

#[test]
fn a_repeated_daily_label_refuses_the_payload() {
    // 03:00Z and 13:00Z of the same São Paulo date both map to 2026-03-02T00:00Z; storage
    // does not deduplicate, so the payload fails closed (any order, any interleaving).
    for rows in [
        ["2026-03-02T03:00:00Z", "2026-03-02T13:00:00Z"],
        ["2026-03-02T13:00:00Z", "2026-03-02T03:00:00Z"],
        ["2026-03-02T13:00:00Z", "2026-03-02T13:00:00Z"],
    ] {
        let b = body(&rows.map(|e| raw_row(epoch(e))));
        let err = parse(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z").unwrap_err();
        assert!(
            matches!(err, ProviderError::Parse { .. }),
            "{rows:?}: {err:?}"
        );
        let text = err.to_string();
        assert!(
            !text.contains("2026") && !text.contains(SYMBOL),
            "no values in the message: {text}"
        );
    }
    // A different date in between is fine.
    let b = body(&[
        raw_row(epoch("2026-03-02T13:00:00Z")),
        raw_row(epoch("2026-03-03T03:00:00Z")),
    ]);
    assert_eq!(
        parse(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z")
            .unwrap()
            .bars
            .len(),
        2
    );
}

#[test]
fn the_brst_refusal_edge_is_exact() {
    // 2018-02-09 is BRST (UTC-2): 01:59:59Z is 23:59:59 on the 8th (UTC date differs) and
    // 02:00:00Z is 00:00:00 on the 9th.
    let b = body(&[raw_row(epoch("2018-02-09T01:59:59Z"))]);
    let err = parse(BrapiInterval::Day1, &b, "2018-02-12T12:00:00Z").unwrap_err();
    assert!(matches!(err, ProviderError::Parse { .. }), "{err:?}");
    let b = body(&[raw_row(epoch("2018-02-09T02:00:00Z"))]);
    let out = parse(BrapiInterval::Day1, &b, "2018-02-12T12:00:00Z").unwrap();
    assert_eq!(labels(&out), [ns("2018-02-09T00:00:00Z")]);
}

#[test]
fn a_null_no_trade_row_on_a_refused_epoch_refuses_the_payload() {
    // The guard looks at every row, not only at rows that carry prices.
    let null_row = format!(
        r#"{{"date":{},"open":null,"high":null,"low":null,"close":null,"volume":0}}"#,
        epoch("2026-03-02T00:00:00Z")
    );
    let b = body(&[raw_row(epoch("2026-03-03T13:00:00Z")), null_row]);
    let err = parse(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z").unwrap_err();
    assert!(matches!(err, ProviderError::Parse { .. }), "{err:?}");
}

#[test]
fn the_epoch_guard_is_daily_only() {
    // 00:00Z and 02:55Z are on a different civil day in São Paulo, which refuses a daily
    // payload; a 5m bar is labelled by its vendor epoch and needs no such guard.
    let rows = [
        raw_row(epoch("2026-03-02T00:00:00Z")),
        raw_row(epoch("2026-03-02T02:55:00Z")),
    ];
    let out = parse(BrapiInterval::Min5, &body(&rows), "2026-03-05T12:00:00Z").unwrap();
    assert_eq!(
        labels(&out),
        [ns("2026-03-02T00:00:00Z"), ns("2026-03-02T02:55:00Z")]
    );
    assert!(parse(BrapiInterval::Day1, &body(&rows), "2026-03-05T12:00:00Z").is_err());
}

#[test]
fn a_utc_midnight_epoch_is_refused_and_never_labels_the_previous_day() {
    // 2026-03-02T00:00Z is 21:00 BRT on Sunday 2026-03-01: a Sunday label would be
    // knowable a day early.
    let b = body(&[raw_row(epoch("2026-03-02T00:00:00Z"))]);
    let err = parse(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z").unwrap_err();
    assert!(matches!(err, ProviderError::Parse { .. }), "{err:?}");
    // One bad row refuses the whole payload, even next to good rows.
    let b = body(&[
        raw_row(epoch("2026-03-03T13:00:00Z")),
        raw_row(epoch("2026-03-02T00:00:00Z")),
    ]);
    assert!(parse(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z").is_err());
    // Just before São Paulo midnight (23:59:59 BRT = 02:59:59Z next UTC day) is refused too.
    let b = body(&[raw_row(epoch("2026-03-03T02:59:59Z"))]);
    assert!(parse(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z").is_err());
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Capture;
    fn make_writer(&'a self) -> Capture {
        self.clone()
    }
}

fn parse_logged(interval: BrapiInterval, b: &str, as_of: &str) -> (BrapiOutput, String) {
    let cap = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(cap.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    let out = tracing::subscriber::with_default(subscriber, || parse(interval, b, as_of)).unwrap();
    let log = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    (out, log)
}

#[test]
fn an_unusual_wall_clock_time_is_kept_and_counted_once_per_payload() {
    // 15:30Z = 12:30 BRT: not in {00:00, 10:00}, but the same civil day in UTC and São Paulo.
    let b = body(&[
        raw_row(epoch("2026-03-02T15:30:00Z")),
        raw_row(epoch("2026-03-03T13:00:00Z")),
    ]);
    let (out, log) = parse_logged(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z");
    assert_eq!(
        labels(&out),
        [ns("2026-03-02T00:00:00Z"), ns("2026-03-03T00:00:00Z")]
    );
    assert_eq!(
        log.matches("brapi_unusual_daily_epoch=1").count(),
        1,
        "{log}"
    );
    assert_eq!(log.lines().count(), 1, "one warning per payload: {log}");
    assert!(
        !log.contains(SYMBOL),
        "the warning carries no symbol: {log}"
    );

    // Two unusual rows are still one log line, counting both.
    let b = body(&[
        raw_row(epoch("2026-03-02T15:30:00Z")),
        raw_row(epoch("2026-03-03T14:00:00Z")),
    ]);
    let (_, log) = parse_logged(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z");
    assert_eq!(
        log.matches("brapi_unusual_daily_epoch=2").count(),
        1,
        "{log}"
    );
    assert_eq!(log.lines().count(), 1, "{log}");

    // Expected times log nothing, including 10:00 BRST-era (12:00Z) and 00:00 BRST (02:00Z).
    let b = body(&[
        raw_row(epoch("2026-03-02T13:00:00Z")),
        raw_row(epoch("2026-03-03T03:00:00Z")),
        raw_row(epoch("2018-02-09T02:00:00Z")),
        raw_row(epoch("2018-02-08T12:00:00Z")),
    ]);
    let (out, log) = parse_logged(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z");
    assert_eq!(out.bars.len(), 4);
    assert!(log.is_empty(), "{log}");
}

#[test]
fn a_dropped_row_without_raw_fields_does_not_mark_the_basis_reconstructed() {
    // The only adjusted-scale row is the forming bar of 2026-03-03: visibility drops it.
    let b = body(&[
        raw_row(epoch("2026-03-02T13:00:00Z")),
        adjusted_row(epoch("2026-03-03T13:00:00Z")),
    ]);
    let out = parse(BrapiInterval::Day1, &b, "2026-03-03T12:00:00Z").unwrap();
    assert_eq!(labels(&out), [ns("2026-03-02T00:00:00Z")]);
    assert_eq!(out.bar_basis, BarBasis::VendorRaw);

    // Kept adjusted-scale rows still mark the output reconstructed.
    let b = body(&[
        raw_row(epoch("2026-03-02T13:00:00Z")),
        adjusted_row(epoch("2026-03-03T13:00:00Z")),
    ]);
    let out = parse(BrapiInterval::Day1, &b, "2026-03-05T12:00:00Z").unwrap();
    assert_eq!(out.bars.len(), 2);
    assert_eq!(out.bar_basis, BarBasis::ReconstructedFromAdjusted);
}

#[test]
fn an_out_of_window_row_without_raw_fields_does_not_mark_the_basis_reconstructed() {
    let resolver = StubResolver::default().with("brapi", SYMBOL, FIGI_PETR4);
    let b = body(&[
        adjusted_row(epoch("2026-03-02T13:00:00Z")),
        raw_row(epoch("2026-03-03T13:00:00Z")),
    ]);
    let payload = BrapiPayload {
        body: b.into_bytes(),
        query: BrapiQuery {
            figi: figi(),
            symbol: SYMBOL.to_owned(),
            range: "3mo",
            interval: BrapiInterval::Day1,
            start: Some(date(2026, 3, 3)),
            end: None,
            as_of: ts("2026-03-05T12:00:00Z"),
        },
        captured_at: ts("2026-03-05T12:00:00Z"),
        include_raw: true,
    };
    let out = provider(BrapiInterval::Day1)
        .parse_bundle(&payload, &resolver)
        .unwrap();
    assert_eq!(labels(&out), [ns("2026-03-03T00:00:00Z")]);
    assert_eq!(out.bar_basis, BarBasis::VendorRaw);
}

#[test]
fn a_daily_bar_is_knowable_at_the_next_sao_paulo_midnight_and_not_before() {
    for vendor in ["2026-03-02T13:00:00Z", "2026-03-02T03:00:00Z"] {
        let b = body(&[raw_row(epoch(vendor))]);
        let absent = parse(BrapiInterval::Day1, &b, "2026-03-03T02:59:59Z").unwrap();
        assert!(absent.bars.is_empty(), "vendor epoch {vendor}");
        let present = parse(BrapiInterval::Day1, &b, "2026-03-03T03:00:00Z").unwrap();
        assert_eq!(labels(&present), [ns("2026-03-02T00:00:00Z")]);
    }
}

#[test]
fn a_weekday_bar_is_not_knowable_before_the_session_ends() {
    // Friday 2026-03-06: not knowable on Friday 21:00Z (18:00 BRT) nor at Saturday 00:00Z.
    let b = body(&[raw_row(epoch("2026-03-06T13:00:00Z"))]);
    for as_of in [
        "2026-03-06T13:00:00Z",
        "2026-03-06T21:00:00Z",
        "2026-03-07T02:59:59Z",
    ] {
        let out = parse(BrapiInterval::Day1, &b, as_of).unwrap();
        assert!(out.bars.is_empty(), "as_of {as_of}");
    }
    let out = parse(BrapiInterval::Day1, &b, "2026-03-07T03:00:00Z").unwrap();
    assert_eq!(labels(&out), [ns("2026-03-06T00:00:00Z")]);
}

#[test]
fn the_five_minute_guard_uses_the_bar_end() {
    // The label stays the vendor epoch (the bar start).
    let start = "2026-03-02T20:55:00Z";
    let b = body(&[raw_row(epoch(start))]);
    let absent = parse(BrapiInterval::Min5, &b, "2026-03-02T20:59:59.999999999Z").unwrap();
    assert!(absent.bars.is_empty());
    // Under the old open-based guard this would already have been visible.
    let at_open = parse(BrapiInterval::Min5, &b, start).unwrap();
    assert!(at_open.bars.is_empty());
    let present = parse(BrapiInterval::Min5, &b, "2026-03-02T21:00:00Z").unwrap();
    assert_eq!(labels(&present), [ns(start)]);
}

#[test]
fn reconstructed_ohlc_is_identical_for_both_epoch_styles() {
    // The adjusted-only fixture (13:00Z epochs, byte-identical on disk) against the same
    // payload with every epoch moved to 03:00Z (00:00 BRT): same labels, same as-traded OHLC.
    let original = fixture("brapi_synm3_split_dividend_adjusted_only.json");
    let text = String::from_utf8(original.clone()).unwrap();
    let mut shifted = text.clone();
    for e in [
        1_767_618_000_i64,
        1_767_704_400,
        1_772_456_400,
        1_780_405_200,
    ] {
        assert!(shifted.contains(&e.to_string()));
        shifted = shifted.replace(&e.to_string(), &(e - 10 * 3600).to_string());
    }
    assert_ne!(text, shifted);
    let resolver = StubResolver::default().with("brapi", "SYNM3", FIGI_VALE3);
    let run = |body: Vec<u8>| {
        let payload = BrapiPayload {
            body,
            query: BrapiQuery {
                figi: Figi::parse(FIGI_VALE3).unwrap(),
                symbol: "SYNM3".to_owned(),
                range: "1y",
                interval: BrapiInterval::Day1,
                start: None,
                end: None,
                as_of: ts("2026-12-07T12:00:00Z"),
            },
            captured_at: ts("2026-12-07T12:00:00Z"),
            include_raw: false,
        };
        provider(BrapiInterval::Day1)
            .parse_bundle(&payload, &resolver)
            .unwrap()
    };
    let a = run(original);
    let b = run(shifted.into_bytes());
    assert_eq!(a.bars.len(), 4);
    assert_eq!(a.bar_basis, BarBasis::ReconstructedFromAdjusted);
    let key = |bars: &[RawOhlcvBar]| -> Vec<(i64, f64, f64, f64, f64, f64)> {
        bars.iter()
            .map(|b| (b.timestamp_ns, b.open, b.high, b.low, b.close, b.volume))
            .collect()
    };
    assert_eq!(key(&a.bars), key(&b.bars));
    assert_eq!(a.bars[0].timestamp_ns, ns("2026-01-05T00:00:00Z"));
}
