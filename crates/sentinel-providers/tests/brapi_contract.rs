//! Offline contract tests for Brapi Pro: raw OHLCV vs corporate actions, freshness
//! badges, BYOK redaction and the monthly request budget.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use jiff::Timestamp;
use sentinel_core::{
    CorporateActionKind, DataHubTopic, DataProvider, Figi, FreshnessBadge, ProviderOutput,
    ProviderRequest,
};
use sentinel_providers::brapi::{Brapi, BrapiConfig, BrapiInterval};
use sentinel_providers::http::{Auth, RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::clock::{Clock, FixedClock};

const TOKEN: &str = "BRAPI-TOKEN-do-not-leak-7731";

fn figi() -> Figi {
    Figi::parse(FIGI_PETR4).unwrap()
}

fn resolver() -> StubResolver {
    StubResolver::default().with("brapi", "PETR4", FIGI_PETR4)
}

const CAPTURE: &str = "2026-12-07T12:00:00Z";

fn connector(t: &ScriptedTransport, cfg: BrapiConfig) -> Brapi {
    let mut symbols = HashMap::new();
    symbols.insert(figi(), "PETR4".to_owned());
    Brapi::new(gateway(t), SecretString::new(TOKEN), cfg, symbols)
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(CAPTURE))))
}

/// Advanceable clock for billing-period rollover tests.
#[derive(Debug)]
struct SettableClock(Mutex<Timestamp>);

impl Clock for SettableClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

fn request(start: Option<(i16, i8, i8)>) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: start.map(|d| date(d.0, d.1, d.2)),
        end: None,
    }
}

fn cfg(interval: BrapiInterval) -> BrapiConfig {
    BrapiConfig {
        base_url: "https://example.invalid/api/quote".into(),
        interval,
        monthly_budget: 500_000,
    }
}

#[tokio::test(start_paused = true)]
async fn eod_raw_bars_are_separated_from_corporate_actions() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let p = connector(&t, cfg(BrapiInterval::Day1));
    let out = p.fetch(&request(None), &resolver()).await.unwrap();

    assert_eq!(out.freshness, FreshnessBadge::DelayedEod);
    assert_eq!(out.freshness.symbol(), "*");

    // Raw traded prices only; `adjustedClose` (27.1 ...) is never used. The null
    // no-trade row and today's unfinished session (2026-12-07) are excluded.
    assert_eq!(out.bars.len(), 2);
    assert_eq!(
        (
            out.bars[0].open,
            out.bars[0].high,
            out.bars[0].low,
            out.bars[0].close
        ),
        (31.0, 32.5, 30.5, 31.99)
    );
    assert_eq!(out.bars[1].close, 32.75);
    assert_eq!(out.bars[0].volume, 1_000_000.0);
    assert!(
        out.bars.iter().all(|b| b.close > 31.0),
        "no adjusted values leaked"
    );

    // Corporate actions: split, reverse split, JCP, dividend; the capital return is
    // skipped and the dividend approved after the cutoff is dropped.
    let kinds: Vec<(CorporateActionKind, String)> = out
        .corporate_actions
        .iter()
        .map(|e| (e.kind, e.ex_date.to_string()))
        .collect();
    assert_eq!(
        kinds,
        [
            (CorporateActionKind::Split, "2026-04-29".into()),
            (CorporateActionKind::ReverseSplit, "2026-05-18".into()), // Fri data-com -> Mon ex
            (CorporateActionKind::Dividend, "2026-09-14".into()),     // vendor exDate wins
            (CorporateActionKind::Jcp, "2026-10-19".into()),          // Fri data-com -> Mon ex
            // Thu 2026-11-19 data-com; Fri 11-20 is a B3 holiday, so ex is Mon 11-23.
            (CorporateActionKind::Dividend, "2026-11-23".into()),
        ]
    );
    let by = |k: CorporateActionKind| out.corporate_actions.iter().find(|e| e.kind == k).unwrap();
    // Missing `approvedOn` => first-capture instant, never the request's as_of_date.
    let vendor_ex = out
        .corporate_actions
        .iter()
        .find(|e| e.ex_date == date(2026, 9, 14))
        .unwrap();
    assert_eq!(vendor_ex.known_at, ts(CAPTURE));
    let div = out
        .corporate_actions
        .iter()
        .find(|e| e.ex_date == date(2026, 11, 23))
        .unwrap();
    assert_eq!(div.cash_amount, Some(0.5));
    // `approvedOn` 2026-11-05: start of 11-06 in America/Sao_Paulo (D3, SPEC-0028 §4.4.7).
    assert_eq!(div.known_at, ts("2026-11-06T03:00:00Z"));
    assert_eq!(div.record_date, Some(date(2026, 11, 19)));
    assert_eq!(div.pay_date, Some(date(2026, 12, 18)));
    assert_eq!(div.currency.as_str(), "BRL");
    assert_eq!(div.source_provider.as_str(), "brapi");
    assert_eq!(by(CorporateActionKind::Jcp).cash_amount, Some(0.25));
    let split = by(CorporateActionKind::Split);
    assert_eq!((split.ratio_numerator, split.ratio_denominator), (2.0, 1.0));
    let rev = by(CorporateActionKind::ReverseSplit);
    assert_eq!((rev.ratio_numerator, rev.ratio_denominator), (1.0, 10.0));
    assert!(out.corporate_actions.iter().all(|e| e.figi == figi()));
}

#[tokio::test(start_paused = true)]
async fn intraday_five_minute_bars_are_delayed_short() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("brapi_petr4_5m.json")));
    let p = connector(&t, cfg(BrapiInterval::Min5));
    let out = p.fetch(&request(None), &resolver()).await.unwrap();
    assert_eq!(out.freshness, FreshnessBadge::DelayedShort);
    assert_eq!(out.freshness.symbol(), "L");
    // As-of is 12:00Z and every bar is later: nothing is visible (no look-ahead).
    assert!(out.bars.is_empty());

    let t2 = ScriptedTransport::new();
    t2.push(RawResponse::ok(fixture("brapi_petr4_5m.json")));
    let p2 = connector(&t2, cfg(BrapiInterval::Min5));
    let mut late = request(None);
    late.as_of_date = ts("2026-12-07T13:10:00Z");
    let out = p2.fetch(&late, &resolver()).await.unwrap();
    assert_eq!(out.bars.len(), 2, "the 16:00Z bar is still in the future");
    assert_eq!(out.bars[1].close, 32.90);
    assert!(out.corporate_actions.is_empty());
    let interval = t2.requests()[0]
        .url
        .query_pairs()
        .find(|(k, _)| k == "interval")
        .unwrap()
        .1
        .into_owned();
    assert_eq!(interval, "5m");
}

#[tokio::test(start_paused = true)]
async fn token_is_bearer_only_never_in_url_and_redacted_everywhere() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let p = connector(&t, cfg(BrapiInterval::Day1));
    p.fetch(&request(Some((2026, 11, 1))), &resolver())
        .await
        .unwrap();
    let seen = &t.requests()[0];
    assert!(
        !seen.url.as_str().contains(TOKEN),
        "token must not be in the URL"
    );
    assert!(matches!(&seen.auth, Auth::Bearer(s) if s.expose() == TOKEN));
    assert_eq!(seen.url.path(), "/api/quote/PETR4");
    let dbg = format!("{p:?} {:?}", seen.auth);
    assert!(dbg.contains("[REDACTED]") && !dbg.contains(TOKEN), "{dbg}");
}

#[tokio::test(start_paused = true)]
async fn monthly_budget_is_enforced_per_attempt() {
    let t = ScriptedTransport::new();
    for _ in 0..3 {
        t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    }
    let mut c = cfg(BrapiInterval::Day1);
    c.monthly_budget = 2;
    let p = connector(&t, c);
    p.fetch(&request(None), &resolver()).await.unwrap();
    p.fetch(&request(None), &resolver()).await.unwrap();
    assert_eq!(p.requests_used(), 2);
    let err = p.fetch(&request(None), &resolver()).await.unwrap_err();
    assert!(err.to_string().contains("budget"), "{err}");
    assert_eq!(
        t.requests().len(),
        2,
        "no request may be sent past the budget"
    );
}

#[tokio::test(start_paused = true)]
async fn every_retry_attempt_is_charged_before_dispatch() {
    // Budget 1: the 429 consumes it, so the retry must be refused (and never sent).
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 429,
        retry_after: None,
        body: vec![],
    });
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let mut c = cfg(BrapiInterval::Day1);
    c.monthly_budget = 1;
    let p = connector(&t, c);
    let err = p.fetch(&request(None), &resolver()).await.unwrap_err();
    assert!(err.to_string().contains("budget"), "{err}");
    assert_eq!(
        t.requests().len(),
        1,
        "only the first attempt left the process"
    );
    assert_eq!(p.requests_used(), 1);

    // Budget 2: 429 + successful retry = two billable attempts.
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 429,
        retry_after: None,
        body: vec![],
    });
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let mut c = cfg(BrapiInterval::Day1);
    c.monthly_budget = 2;
    let p = connector(&t, c);
    p.fetch(&request(None), &resolver()).await.unwrap();
    assert_eq!(t.requests().len(), 2);
    assert_eq!(p.requests_used(), 2);
}

#[tokio::test(start_paused = true)]
async fn budget_rolls_over_with_the_calendar_month_of_the_injected_clock() {
    let t = ScriptedTransport::new();
    for _ in 0..3 {
        t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    }
    let clock = Arc::new(SettableClock(Mutex::new(ts("2026-12-31T23:59:59Z"))));
    let mut c = cfg(BrapiInterval::Day1);
    c.monthly_budget = 1;
    let mut symbols = HashMap::new();
    symbols.insert(figi(), "PETR4".to_owned());
    let p = Brapi::new(gateway(&t), SecretString::new(TOKEN), c, symbols)
        .unwrap()
        .with_clock(clock.clone());
    p.fetch(&request(None), &resolver()).await.unwrap();
    assert!(
        p.fetch(&request(None), &resolver()).await.is_err(),
        "December exhausted"
    );
    assert_eq!(p.requests_used(), 1);
    // New billing month: no external reset needed.
    *clock.0.lock().unwrap() = ts("2027-01-01T00:00:00Z");
    assert_eq!(p.requests_used(), 0);
    p.fetch(&request(None), &resolver()).await.unwrap();
    assert_eq!(p.requests_used(), 1);
    assert_eq!(t.requests().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn symbol_must_resolve_to_the_requested_figi() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let p = connector(&t, cfg(BrapiInterval::Day1));
    // Resolver maps PETR4 to a different instrument than requested.
    let wrong = StubResolver::default().with("brapi", "PETR4", FIGI_VALE3);
    assert!(p.fetch(&request(None), &wrong).await.is_err());

    // Pending (untrusted) mappings are rejected too.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let p = connector(&t, cfg(BrapiInterval::Day1));
    let pending = StubResolver::default().with_pending("brapi", "PETR4", FIGI_PETR4);
    let err = p.fetch(&request(None), &pending).await.unwrap_err();
    assert!(err.to_string().contains("unresolved"), "{err}");
}

#[tokio::test(start_paused = true)]
async fn trait_output_contains_only_raw_ohlcv() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let p = connector(&t, cfg(BrapiInterval::Day1));
    let q = p.transform_query(&request(None)).unwrap();
    assert_eq!(q.range, "1mo");
    let raw = p.extract_raw(&q).await.unwrap();
    let ProviderOutput::OhlcvBars { figi: f, bars } = p.transform_data(raw, &resolver()).unwrap()
    else {
        panic!()
    };
    assert_eq!(f, figi());
    assert_eq!(bars.len(), 2);
}

#[test]
fn unregistered_figi_is_rejected_and_ranges_scale_with_the_window() {
    let t = ScriptedTransport::new();
    let p = Brapi::new(
        gateway(&t),
        SecretString::new(TOKEN),
        cfg(BrapiInterval::Day1),
        HashMap::new(),
    )
    .unwrap();
    assert!(p.transform_query(&request(None)).is_err());
    let p = connector(&t, cfg(BrapiInterval::Day1));
    let mut r = request(Some((2022, 12, 7)));
    r.end = Some(date(2026, 12, 7));
    assert_eq!(p.transform_query(&r).unwrap().range, "5y");
    r.start = Some(date(2026, 12, 1));
    assert_eq!(p.transform_query(&r).unwrap().range, "1mo");
}

#[tokio::test(start_paused = true)]
async fn vendor_ex_date_is_kept_without_last_date_prior() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("brapi_petr4_exdate_only.json")));
    let p = connector(&t, cfg(BrapiInterval::Day1));
    let out = p.fetch(&request(None), &resolver()).await.unwrap();
    let got: Vec<(CorporateActionKind, String, Option<jiff::civil::Date>)> = out
        .corporate_actions
        .iter()
        .map(|e| (e.kind, e.ex_date.to_string(), e.record_date))
        .collect();
    // `exDate` / `exDividendDate` are used as-is; with no `lastDatePrior` there is no
    // record date (and none is invented).
    assert_eq!(
        got,
        [
            (CorporateActionKind::Split, "2026-03-20".into(), None),
            (CorporateActionKind::Dividend, "2026-09-22".into(), None),
            (CorporateActionKind::Jcp, "2026-10-05".into(), None),
        ]
    );
    let div = &out.corporate_actions[1];
    assert_eq!(div.cash_amount, Some(0.3));
    assert_eq!(div.pay_date, Some(date(2026, 10, 30)));
    // `approvedOn` 2026-09-01: start of 09-02 in America/Sao_Paulo (D3, SPEC-0028 §4.4.7).
    assert_eq!(div.known_at, ts("2026-09-02T03:00:00Z"));
    let split = &out.corporate_actions[0];
    assert_eq!((split.ratio_numerator, split.ratio_denominator), (3.0, 1.0));
    // Only the action with neither date is dropped, and it is counted explicitly.
    assert_eq!(out.undated_actions_dropped, 1);
}

#[tokio::test(start_paused = true)]
async fn the_standard_fixture_drops_no_undated_action() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let p = connector(&t, cfg(BrapiInterval::Day1));
    let out = p.fetch(&request(None), &resolver()).await.unwrap();
    assert_eq!(out.undated_actions_dropped, 0);
}
