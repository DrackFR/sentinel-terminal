//! P-01 regression (PersonalBB port audit): brapi's cash `rate` is already restated
//! by its own share-event factors, while `sentinel_core::corporate_actions` builds the
//! total-return factor over **raw** closes. The connector must hand core the declared
//! (unadjusted) amount — `rawRate` with `includeRaw`, or `rate × cumulative share factor`
//! without it — and as-traded bars, so the dividend is applied exactly once.
//!
//! Fixtures `brapi_synm3_split_dividend_*.json` are SYNTHETIC (invented values shaped
//! like an MGLU3 history: a dividend followed by 8:1, 8:1, 4:1 splits, a 1:10 reverse
//! split and a 5% bonus, cumulative factor 26.88; rawRate 1.0173 vs rate ~0.0378).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use jiff::Timestamp;
use sentinel_core::{
    compute_adjusted_ohlcv, CorporateActionKind, DataHubTopic, Figi, PriceAdjustmentMode,
    ProviderRequest, RawOhlcvBar,
};
use sentinel_providers::brapi::{BarBasis, Brapi, BrapiConfig, BrapiInterval, BrapiOutput};
use sentinel_providers::http::{RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::clock::Clock;

const SYMBOL: &str = "SYNM3";
const RAW_RATE: f64 = 1.0173;
const ADJUSTED_RATE: f64 = 0.037_845_982_142_857;
const SHARE_FACTOR: f64 = 26.88; // 8 * 8 * 4 * 0.1 * 1.05
const RAW_CLOSE_BEFORE_EX: f64 = 20.0; // 2026-01-05, last cum session

#[derive(Debug)]
struct SettableClock(Mutex<Timestamp>);

impl Clock for SettableClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

fn figi() -> Figi {
    Figi::parse(FIGI_VALE3).unwrap()
}

fn resolver() -> StubResolver {
    StubResolver::default().with("brapi", SYMBOL, FIGI_VALE3)
}

fn connector(t: &ScriptedTransport, clock: Arc<SettableClock>) -> Brapi {
    let mut symbols = HashMap::new();
    symbols.insert(figi(), SYMBOL.to_owned());
    let cfg = BrapiConfig {
        base_url: "https://example.invalid/api/quote".into(),
        interval: BrapiInterval::Day1,
        monthly_budget: 500_000,
    };
    Brapi::new(
        gateway(t),
        SecretString::new("SYNTHETIC-TOKEN"),
        cfg,
        symbols,
    )
    .unwrap()
    .with_clock(clock)
}

fn clock() -> Arc<SettableClock> {
    Arc::new(SettableClock(Mutex::new(ts("2026-12-07T12:00:00Z"))))
}

fn request() -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: None,
        end: None,
    }
}

fn include_raw_param(t: &ScriptedTransport, i: usize) -> Option<String> {
    t.requests()[i]
        .url
        .query_pairs()
        .find(|(k, _)| k == "includeRaw")
        .map(|(_, v)| v.into_owned())
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn bar_on(bars: &[RawOhlcvBar], y: i16, m: i8, d: i8) -> RawOhlcvBar {
    let day = date(y, m, d);
    let epoch_day = i64::from(date(1970, 1, 1).until(day).unwrap().get_days());
    *bars
        .iter()
        .find(|b| b.epoch_day() == epoch_day)
        .unwrap_or_else(|| panic!("no bar on {day}"))
}

/// End to end through `sentinel_core::corporate_actions`: the total-return factor of
/// the dividend must be `1 - declared / raw close`, applied once.
fn assert_dividend_applied_once(out: &BrapiOutput) {
    let div = out
        .corporate_actions
        .iter()
        .find(|e| e.kind == CorporateActionKind::Dividend)
        .unwrap();
    assert_eq!(div.ex_date, date(2026, 1, 6), "Mon data-com -> Tue ex");
    let cash = div.cash_amount.unwrap();
    assert!(close(cash, RAW_RATE, 1e-9), "unadjusted amount, got {cash}");

    let as_of = ts("2026-12-07T12:00:00Z");
    let split = compute_adjusted_ohlcv(
        &out.bars,
        &out.corporate_actions,
        PriceAdjustmentMode::SplitAdjusted,
        as_of,
    )
    .unwrap();
    let total = compute_adjusted_ohlcv(
        &out.bars,
        &out.corporate_actions,
        PriceAdjustmentMode::TotalReturn,
        as_of,
    )
    .unwrap();

    // Split view of the last cum close = raw / 26.88 (all five share events after it).
    let raw_cum = bar_on(&out.bars, 2026, 1, 5);
    assert!(
        close(raw_cum.close, RAW_CLOSE_BEFORE_EX, 1e-9),
        "{}",
        raw_cum.close
    );
    let split_cum = bar_on(&split, 2026, 1, 5);
    assert!(close(
        split_cum.close,
        RAW_CLOSE_BEFORE_EX / SHARE_FACTOR,
        1e-9
    ));

    // TR / split on the cum bar isolates the dividend factor.
    let tr_cum = bar_on(&total, 2026, 1, 5);
    let dividend_factor = tr_cum.close / split_cum.close;
    let expected = 1.0 - RAW_RATE / RAW_CLOSE_BEFORE_EX; // 0.949135
    assert!(
        close(dividend_factor, expected, 1e-9),
        "dividend factor {dividend_factor}, expected {expected}"
    );
    // The P-01 bug: the adjusted `rate` against a raw close (restated twice).
    let double_restated = 1.0 - ADJUSTED_RATE / RAW_CLOSE_BEFORE_EX;
    assert!(!close(dividend_factor, double_restated, 1e-4));

    // Bars on/after the ex-date carry no dividend factor (no leakage).
    for (y, m, d) in [(2026, 1, 6), (2026, 3, 2), (2026, 6, 2)] {
        let (s, t) = (bar_on(&split, y, m, d), bar_on(&total, y, m, d));
        assert!(close(s.close, t.close, 1e-12), "{y}-{m}-{d}");
    }
    // After every event the split view equals the raw close.
    assert!(close(bar_on(&split, 2026, 6, 2).close, 0.80, 1e-9));
}

#[tokio::test(start_paused = true)]
async fn raw_rate_and_raw_bars_apply_the_dividend_once() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture(
        "brapi_synm3_split_dividend_raw.json",
    )));
    let p = connector(&t, clock());
    let out = p.fetch(&request(), &resolver()).await.unwrap();

    assert_eq!(include_raw_param(&t, 0).as_deref(), Some("true"));
    assert_eq!(out.bar_basis, BarBasis::VendorRaw);
    assert!(out.derived_cash_amounts.is_empty(), "rawRate was present");
    assert!(!out.include_raw_refused);
    assert_eq!(out.bars.len(), 4);
    // As-traded prices, not brapi's adjusted `close` (0.744...).
    assert_eq!(bar_on(&out.bars, 2026, 1, 5).close, 20.0);
    assert_eq!(bar_on(&out.bars, 2026, 3, 2).close, 2.40);

    // brapi factors are new:old ratios: reverse split 0.1 and 5% bonus 1.05.
    let ratios: Vec<(CorporateActionKind, f64)> = out
        .corporate_actions
        .iter()
        .filter(|e| e.cash_amount.is_none())
        .map(|e| (e.kind, e.ratio_numerator / e.ratio_denominator))
        .collect();
    assert_eq!(
        ratios,
        [
            (CorporateActionKind::Split, 8.0),
            (CorporateActionKind::Split, 8.0),
            (CorporateActionKind::Split, 4.0),
            (CorporateActionKind::ReverseSplit, 0.1),
            (CorporateActionKind::Bonus, 1.05),
        ]
    );
    assert_dividend_applied_once(&out);
}

#[tokio::test(start_paused = true)]
async fn without_raw_rate_the_amount_is_rate_times_the_cumulative_split_factor() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture(
        "brapi_synm3_split_dividend_adjusted_only.json",
    )));
    let p = connector(&t, clock());
    let out = p.fetch(&request(), &resolver()).await.unwrap();

    // Provenance: the amount and the bars were derived, not reported raw.
    assert_eq!(out.bar_basis, BarBasis::ReconstructedFromAdjusted);
    assert_eq!(out.derived_cash_amounts.len(), 1);
    let derived = out.derived_cash_amounts[0];
    assert_eq!(derived.ex_date, date(2026, 1, 6));
    assert_eq!(derived.kind, CorporateActionKind::Dividend);
    assert_eq!(derived.vendor_rate, ADJUSTED_RATE);
    assert!(close(derived.share_factor, SHARE_FACTOR, 1e-12));
    // Reconstructed raw closes: adjusted × factor of the later events.
    assert!(close(bar_on(&out.bars, 2026, 1, 5).close, 20.0, 1e-9));
    assert!(close(bar_on(&out.bars, 2026, 3, 2).close, 2.40, 1e-9));
    assert!(close(bar_on(&out.bars, 2026, 6, 2).close, 0.80, 1e-12));
    assert_dividend_applied_once(&out);
}

#[tokio::test(start_paused = true)]
async fn refused_include_raw_is_retried_once_without_it_then_not_asked_for_a_while() {
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 403,
        retry_after: None,
        body: b"{\"error\":true}".to_vec(),
    });
    t.push(RawResponse::ok(fixture(
        "brapi_synm3_split_dividend_adjusted_only.json",
    )));
    t.push(RawResponse::ok(fixture(
        "brapi_synm3_split_dividend_adjusted_only.json",
    )));
    t.push(RawResponse::ok(fixture(
        "brapi_synm3_split_dividend_raw.json",
    )));
    let c = clock();
    let p = connector(&t, Arc::clone(&c));

    let out = p.fetch(&request(), &resolver()).await.unwrap();
    assert_eq!(t.requests().len(), 2, "one refusal + exactly one retry");
    assert_eq!(include_raw_param(&t, 0).as_deref(), Some("true"));
    assert_eq!(include_raw_param(&t, 1), None);
    assert_eq!(p.requests_used(), 2, "both attempts are billed");
    assert!(out.include_raw_refused);
    assert_dividend_applied_once(&out);

    // Within the refusal window includeRaw is not requested again.
    *c.0.lock().unwrap() = ts("2026-12-07T15:00:00Z");
    let out = p.fetch(&request(), &resolver()).await.unwrap();
    assert_eq!(include_raw_param(&t, 2), None);
    assert!(out.include_raw_refused);

    // After it, the plan is asked again.
    *c.0.lock().unwrap() = ts("2026-12-07T18:00:01Z");
    let out = p.fetch(&request(), &resolver()).await.unwrap();
    assert_eq!(include_raw_param(&t, 3).as_deref(), Some("true"));
    assert!(!out.include_raw_refused);
}

#[tokio::test(start_paused = true)]
async fn bad_request_is_also_retried_but_other_errors_are_not() {
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 400,
        retry_after: None,
        body: vec![],
    });
    t.push(RawResponse::ok(fixture(
        "brapi_synm3_split_dividend_raw.json",
    )));
    let p = connector(&t, clock());
    p.fetch(&request(), &resolver()).await.unwrap();
    assert_eq!(t.requests().len(), 2);

    // A 500 is not a plan refusal: no retry without the parameter.
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 500,
        retry_after: None,
        body: vec![],
    });
    let p = connector(&t, clock());
    let err = p.fetch(&request(), &resolver()).await.unwrap_err();
    assert!(err.to_string().contains("500"), "{err}");
    assert_eq!(t.requests().len(), 1);

    // A second refusal (without includeRaw) is surfaced, not retried again.
    let t = ScriptedTransport::new();
    for _ in 0..2 {
        t.push(RawResponse {
            status: 403,
            retry_after: None,
            body: vec![],
        });
    }
    let p = connector(&t, clock());
    assert!(p.fetch(&request(), &resolver()).await.is_err());
    assert_eq!(t.requests().len(), 2);
}
