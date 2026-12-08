//! Offline contract tests for EODHD (SPEC-0010 section 4.1): manifest compliance,
//! Bulk EOD 100-call quota accounting, raw OHLCV vs separate splits/dividends with
//! point-in-time filtering, D1 resolution and `api_token` redaction (Rule S5).
//!
//! Every payload is a minimal **synthetic** schema sample (no licensed EODHD data) and
//! every request goes through `ScriptedTransport` (zero network).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as StdInstant};

use common::*;
use sentinel_core::{
    AssetClass, CorporateActionKind, CurrencyCode, DataHubTopic, DataProvider, Figi,
    FreshnessBadge, Protocol, ProviderManifest, ProviderOutput, ProviderRequest, RateLimitKind,
};
use sentinel_providers::global::eodhd::{
    parse_bulk_eod, Eodhd, EodhdConfig, EodhdSymbol, BULK_EOD_CALL_COST, EODHD_TOML,
};
use sentinel_providers::http::{HttpGateway, RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::clock::FixedClock;
use sentinel_providers::{ProviderError, RateLimiter};
use tracing_subscriber::fmt::MakeWriter;

const TOKEN: &str = "EODHD-TOKEN-do-not-leak-4242";
const CAPTURE: &str = "2026-12-07T12:00:00Z";

// Synthetic vendor codes mapped to test FIGIs.
const SYN_A: &str = "SYNA.US";
const SYN_B: &str = "SYNB.US";

fn figi_a() -> Figi {
    Figi::parse(FIGI_PETR4).unwrap()
}

fn usd() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}

fn resolver() -> StubResolver {
    StubResolver::default()
        .with("eodhd", SYN_A, FIGI_PETR4)
        .with("eodhd", SYN_B, FIGI_VALE3)
        // Fuzzy (untrusted) candidate: must never be used (D1).
        .with_pending("eodhd", "SYNC.US", FIGI_OLDLOT3)
}

fn cfg(daily_call_budget: u64) -> EodhdConfig {
    EodhdConfig {
        base_url: "https://example.invalid/api".into(),
        daily_call_budget,
        include_corporate_actions: true,
    }
}

fn symbols() -> HashMap<Figi, EodhdSymbol> {
    let mut m = HashMap::new();
    m.insert(figi_a(), EodhdSymbol::new("SYNA", "US", usd()).unwrap());
    m
}

fn connector_on(gw: Arc<HttpGateway>, cfg: EodhdConfig) -> Eodhd {
    Eodhd::new(gw, SecretString::new(TOKEN), cfg, symbols())
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(CAPTURE))))
}

fn connector(t: &ScriptedTransport, cfg: EodhdConfig) -> Eodhd {
    connector_on(gateway(t), cfg)
}

fn request(as_of: &str) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi_a()),
        as_of_date: ts(as_of),
        start: None,
        end: None,
    }
}

/// Synthetic `filter=extended` Bulk EOD sample: `adjusted_close` is deliberately far
/// from `close` so any leak is visible.
const BULK_BODY: &str = r#"[
 {"code":"SYNA","exchange_short_name":"US","date":"2026-12-04","open":100.0,"high":104.5,"low":99.0,"close":103.25,"adjusted_close":1.0,"volume":250000,"prev_close":100.5,"change":2.75,"change_p":2.7363,"ema_50":95.1,"ema_200":90.2,"hi_250d":120,"lo_250d":80,"avgvol_14d":200000,"avgvol_50d":210000,"avgvol_200d":220000,"name":"Synthetic A","type":"Common Stock","MarketCapitalization":1000000},
 {"code":"SYNB","exchange_short_name":"US","date":"2026-12-04","open":"10.5","high":"11","low":"10.25","close":"10.75","adjusted_close":"0.1","volume":"1200"},
 {"code":"SYNC","exchange_short_name":"US","date":"2026-12-04","open":5,"high":5,"low":5,"close":5,"adjusted_close":5,"volume":1},
 {"code":"SYND","exchange_short_name":"US","date":"2026-12-04","open":7,"high":7,"low":7,"close":7,"adjusted_close":7,"volume":1},
 {"code":"SYNE","exchange_short_name":"US","date":"2026-12-04","open":null,"high":null,"low":null,"close":null,"adjusted_close":null,"volume":0}
]"#;

const EOD_BODY: &str = r#"[
 {"date":"2026-12-02","open":50.0,"high":52.0,"low":49.5,"close":51.0,"adjusted_close":12.75,"volume":1000},
 {"date":"2026-12-03","open":51.0,"high":53.0,"low":50.0,"close":52.5,"adjusted_close":13.125,"volume":1100},
 {"date":"2026-12-04","open":null,"high":null,"low":null,"close":null,"adjusted_close":null,"volume":0},
 {"date":"2026-12-07","open":53.0,"high":54.0,"low":52.0,"close":53.5,"adjusted_close":13.375,"volume":900}
]"#;

const SPLITS_BODY: &str = r#"[
 {"date":"2026-03-02","split":"4.000000/1.000000"},
 {"date":"2026-06-01","split":"1.000000/10.000000"}
]"#;

const DIV_BODY: &str = r#"[
 {"date":"2026-08-10","declarationDate":"2026-07-30","recordDate":"2026-08-11","paymentDate":"2026-08-20","period":"Quarterly","value":0.05,"unadjustedValue":0.2,"currency":"USD"},
 {"date":"2026-11-10","declarationDate":null,"recordDate":null,"paymentDate":null,"period":"Quarterly","value":0.07,"unadjustedValue":0.07,"currency":"USD"},
 {"date":"2026-12-20","declarationDate":"2026-12-08","recordDate":"2026-12-21","paymentDate":"2026-12-30","period":"Quarterly","value":0.3,"unadjustedValue":0.3,"currency":"USD"},
 {"date":"2026-02-10","declarationDate":"2026-01-30","value":0.4,"currency":"USD"}
]"#;

fn query_of(url: &reqwest::Url) -> HashMap<String, String> {
    url.query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

// ---------------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------------

#[test]
fn manifest_parses_strictly_and_forbids_commercial_redistribution() {
    let m = ProviderManifest::from_toml_str(EODHD_TOML).unwrap();
    assert_eq!(m.id.as_str(), "eodhd");
    assert_eq!(m.region, "Global");
    assert_eq!(
        m.asset_classes,
        [
            AssetClass::Eq,
            AssetClass::Etf,
            AssetClass::Idx,
            AssetClass::Cur,
            AssetClass::Cc
        ]
    );
    assert_eq!(m.protocols, [Protocol::Rest]);
    assert!(!m.pit_vintages);
    assert!(m.byok_required);
    assert!(!m.commercial_redistribution_allowed);
    assert_eq!(m.contract_tests, ["tests/eodhd_contract.rs"]);
    assert_eq!(m.rate_limit.kind, RateLimitKind::TokenBucket);

    // The manifest profile can admit one 100-call bulk request.
    let limiter = RateLimiter::from_profile(&m.rate_limit).unwrap();
    assert!(limiter.reserve(BULK_EOD_CALL_COST).is_ok());

    // The connector exposes the same manifest through the TET trait.
    let t = ScriptedTransport::new();
    assert_eq!(connector(&t, cfg(0)).manifest(), &m);
}

// ---------------------------------------------------------------------------------
// Bulk EOD
// ---------------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn bulk_eod_charges_100_calls_and_keeps_raw_prices_for_trusted_symbols_only() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(BULK_BODY));
    let p = connector(&t, cfg(100_000));
    let out = p
        .fetch_bulk_eod("US", None, ts("2026-12-07T12:00:00Z"), &resolver())
        .await
        .unwrap();

    // Request shape: path, documented query, token only as the `api_token` parameter.
    let reqs = t.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url.path(), "/api/eod-bulk-last-day/US");
    let q = query_of(&reqs[0].url);
    assert_eq!(q.get("fmt").map(String::as_str), Some("json"));
    assert_eq!(q.get("filter").map(String::as_str), Some("extended"));
    assert_eq!(q.get("api_token").map(String::as_str), Some(TOKEN));
    assert!(!q.contains_key("date"));

    // Quota: exactly 100 API calls for one exchange.
    assert_eq!(out.api_calls, 100);
    assert_eq!(p.api_calls_used(), 100);

    // D1: SYNC is only a fuzzy candidate and SYND is unknown -> both dropped.
    assert_eq!(out.unresolved_rows, 2);
    assert_eq!(out.incomplete_rows, 1);
    assert_eq!(out.not_yet_visible_rows, 0);
    assert_eq!(out.freshness, FreshnessBadge::DelayedEod);
    assert_eq!(out.bars.len(), 2);

    // D3: raw traded prices, never `adjusted_close` (1.0 / 0.1).
    let a = &out.bars[0];
    assert_eq!(a.figi, figi_a());
    assert_eq!(a.date, date(2026, 12, 4));
    assert_eq!(
        (a.bar.open, a.bar.high, a.bar.low, a.bar.close, a.bar.volume),
        (100.0, 104.5, 99.0, 103.25, 250_000.0)
    );
    let b = &out.bars[1];
    assert_eq!(b.figi, Figi::parse(FIGI_VALE3).unwrap());
    assert_eq!(
        (b.bar.close, b.bar.volume),
        (10.75, 1200.0),
        "numeric strings parsed"
    );
    assert!(out.bars.iter().all(|x| x.bar.close > 1.0));
}

#[tokio::test(start_paused = true)]
async fn bulk_eod_for_a_historical_date_hides_days_not_yet_closed() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(BULK_BODY));
    let p = connector(&t, cfg(100_000));
    // as_of is during the 2026-12-04 UTC day: the bar is not knowable yet.
    let out = p
        .fetch_bulk_eod(
            "US",
            Some(date(2026, 12, 4)),
            ts("2026-12-04T21:00:00Z"),
            &resolver(),
        )
        .await
        .unwrap();
    let q = query_of(&t.requests()[0].url);
    assert_eq!(q.get("date").map(String::as_str), Some("2026-12-04"));
    assert!(out.bars.is_empty());
    assert_eq!(out.not_yet_visible_rows, 4);
}

#[tokio::test(start_paused = true)]
async fn bulk_cost_of_100_is_paced_by_the_token_bucket() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok("[]"));
    t.push(RawResponse::ok("[]"));
    // 100-token bucket refilling 100 tokens/minute: one bulk call per minute.
    let gw = Arc::new(HttpGateway::with_transport(
        Arc::new(t.clone()),
        RateLimiter::token_bucket(100, 100.0 / 60.0).unwrap(),
    ));
    let p = connector_on(gw, cfg(0));
    let started = tokio::time::Instant::now();
    p.fetch_bulk_eod("LSE", None, ts(CAPTURE), &resolver())
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_millis(1));
    p.fetch_bulk_eod("XETRA", None, ts(CAPTURE), &resolver())
        .await
        .unwrap();
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(59) && waited <= Duration::from_secs(61),
        "second bulk call must wait for 100 tokens (~60 s), waited {waited:?}"
    );
    let reqs = t.requests();
    assert_eq!(reqs[0].url.path(), "/api/eod-bulk-last-day/LSE");
    assert_eq!(reqs[1].url.path(), "/api/eod-bulk-last-day/XETRA");
    assert_eq!(
        p.api_calls_used(),
        200,
        "counted even with the guard disabled"
    );
}

#[tokio::test(start_paused = true)]
async fn daily_call_budget_blocks_a_bulk_call_before_dispatch_and_bills_retries() {
    // 150 calls/day: one bulk (100) fits, a second (200 > 150) is refused unsent.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok("[]"));
    t.push(RawResponse::ok("[]"));
    let p = connector(&t, cfg(150));
    p.fetch_bulk_eod("US", None, ts(CAPTURE), &resolver())
        .await
        .unwrap();
    let err = p
        .fetch_bulk_eod("TO", None, ts(CAPTURE), &resolver())
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::BudgetExhausted(_)), "{err}");
    assert_eq!(t.requests().len(), 1, "refused call never reached the wire");
    assert_eq!(p.api_calls_used(), 100);

    // Every attempt is billable: a 429 retry costs another 100 calls.
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 429,
        retry_after: Some(Duration::from_millis(10)),
        body: vec![],
    });
    t.push(RawResponse::ok("[]"));
    let p = connector(&t, cfg(100_000));
    p.fetch_bulk_eod("US", None, ts(CAPTURE), &resolver())
        .await
        .unwrap();
    assert_eq!(t.requests().len(), 2);
    assert_eq!(p.api_calls_used(), 200);
}

#[tokio::test(start_paused = true)]
async fn invalid_exchange_codes_are_rejected_without_a_request() {
    let t = ScriptedTransport::new();
    let p = connector(&t, cfg(0));
    for bad in ["", "US/../x", "US?x=1", "U S"] {
        let err = p
            .fetch_bulk_eod(bad, None, ts(CAPTURE), &resolver())
            .await
            .unwrap_err();
        assert!(
            matches!(err, ProviderError::InvalidConfig(_)),
            "{bad}: {err}"
        );
    }
    assert!(t.requests().is_empty());
}

// ---------------------------------------------------------------------------------
// Single-symbol EOD + separate splits / dividends
// ---------------------------------------------------------------------------------

fn push_history(t: &ScriptedTransport) {
    t.push(RawResponse::ok(EOD_BODY));
    t.push(RawResponse::ok(SPLITS_BODY));
    t.push(RawResponse::ok(DIV_BODY));
}

#[tokio::test(start_paused = true)]
async fn history_separates_raw_bars_from_splits_and_dividends() {
    let t = ScriptedTransport::new();
    push_history(&t);
    let p = connector(&t, cfg(100_000));
    let out = p
        .fetch_history(&request("2026-12-07T12:00:00Z"), &resolver())
        .await
        .unwrap();

    // Three endpoints, 1 call each, all authenticated by query parameter.
    let reqs = t.requests();
    let paths: Vec<&str> = reqs.iter().map(|r| r.url.path()).collect();
    assert_eq!(
        paths,
        [
            "/api/eod/SYNA.US",
            "/api/splits/SYNA.US",
            "/api/div/SYNA.US"
        ]
    );
    for r in &reqs {
        let q = query_of(&r.url);
        assert_eq!(q.get("fmt").map(String::as_str), Some("json"));
        assert_eq!(q.get("api_token").map(String::as_str), Some(TOKEN));
    }
    assert_eq!(p.api_calls_used(), 3);

    // D3: raw OHLCV only; the null row and the unfinished 2026-12-07 day are excluded.
    assert_eq!(out.freshness, FreshnessBadge::DelayedEod);
    assert_eq!(out.bars.len(), 2);
    assert_eq!(
        (
            out.bars[0].open,
            out.bars[0].high,
            out.bars[0].low,
            out.bars[0].close
        ),
        (50.0, 52.0, 49.5, 51.0)
    );
    assert_eq!(out.bars[1].close, 52.5);
    assert!(
        out.bars.iter().all(|b| b.close > 50.0),
        "adjusted_close never leaks"
    );

    // Corporate actions are separate events; the dividend declared 2026-12-08 is not
    // yet knowable and the one without `unadjustedValue` is dropped (never `value`).
    let kinds: Vec<(CorporateActionKind, String)> = out
        .corporate_actions
        .iter()
        .map(|e| (e.kind, e.ex_date.to_string()))
        .collect();
    assert_eq!(
        kinds,
        [
            (CorporateActionKind::Split, "2026-03-02".into()),
            (CorporateActionKind::ReverseSplit, "2026-06-01".into()),
            (CorporateActionKind::Dividend, "2026-08-10".into()),
            (CorporateActionKind::Dividend, "2026-11-10".into()),
        ]
    );
    assert_eq!(out.dividends_without_raw_amount, 1);
    let ev = &out.corporate_actions;
    assert_eq!((ev[0].ratio_numerator, ev[0].ratio_denominator), (4.0, 1.0));
    assert_eq!(
        (ev[1].ratio_numerator, ev[1].ratio_denominator),
        (1.0, 10.0)
    );
    // Splits carry no announcement date: first-capture instant.
    assert_eq!(ev[0].known_at, ts(CAPTURE));
    // Declared dividend (`declarationDate = 2026-07-30` on US exchange): start of
    // `2026-07-31` in `America/New_York` (04:00:00Z EDT); raw (unadjusted) cash.
    assert_eq!(ev[2].known_at, ts("2026-07-31T04:00:00Z"));
    assert_eq!(ev[2].cash_amount, Some(0.2));
    assert_eq!(ev[2].record_date, Some(date(2026, 8, 11)));
    assert_eq!(ev[2].pay_date, Some(date(2026, 8, 20)));
    assert_eq!(ev[2].currency.as_str(), "USD");
    // Undeclared dividend: first-capture instant, never the caller's as_of_date.
    assert_eq!(ev[3].known_at, ts(CAPTURE));
    assert!(ev
        .iter()
        .all(|e| e.figi == figi_a() && e.source_provider.as_str() == "eodhd"));
}

#[tokio::test(start_paused = true)]
async fn point_in_time_query_before_capture_sees_no_look_ahead() {
    let t = ScriptedTransport::new();
    push_history(&t);
    let p = connector(&t, cfg(100_000));
    // Backtest as of 2026-09-01: everything captured "now" (2026-12-07) is invisible.
    let out = p
        .fetch_history(&request("2026-09-01T00:00:00Z"), &resolver())
        .await
        .unwrap();
    assert!(out.bars.is_empty(), "December bars are in the future");
    let kinds: Vec<(CorporateActionKind, String)> = out
        .corporate_actions
        .iter()
        .map(|e| (e.kind, e.ex_date.to_string()))
        .collect();
    assert_eq!(
        kinds,
        [(CorporateActionKind::Dividend, "2026-08-10".into())]
    );
    assert_eq!(out.corporate_actions.len(), 1);
    assert_eq!(
        out.corporate_actions[0].known_at,
        ts("2026-07-31T04:00:00Z")
    );
}

#[tokio::test(start_paused = true)]
async fn dividend_declaration_date_uses_next_exchange_day_and_unknown_fallback() {
    // R3-4: Date-only `declarationDate` must map to start of `D + 1` in the exchange's
    // IANA timezone (or `D + 1 12:00:00Z` when the exchange timezone is unknown), never
    // midnight UTC of `declarationDate`.
    let cases = [
        (
            "US",
            "SYNA.US",
            "2026-07-31T03:59:59Z",
            "2026-07-31T04:00:00Z",
        ),
        (
            "SA",
            "SYNA.SA",
            "2026-07-31T02:59:59Z",
            "2026-07-31T03:00:00Z",
        ),
        (
            "ZZEX",
            "SYNA.ZZEX",
            "2026-07-31T11:59:59Z",
            "2026-07-31T12:00:00Z",
        ),
    ];
    let single_div = r#"[{"date":"2026-08-10","declarationDate":"2026-07-30","recordDate":"2026-08-11","paymentDate":"2026-08-20","period":"Quarterly","value":0.05,"unadjustedValue":0.2,"currency":"USD"}]"#;

    for (exchange, vendor_code, before_cutoff, exact_known_at) in cases {
        let mut syms = HashMap::new();
        syms.insert(figi_a(), EodhdSymbol::new("SYNA", exchange, usd()).unwrap());
        let res = StubResolver::default().with("eodhd", vendor_code, FIGI_PETR4);

        // 1. Inside declarationDate or 1 second before start of next exchange day: hidden.
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok("[]"));
        t.push(RawResponse::ok("[]"));
        t.push(RawResponse::ok(single_div));
        let p = Eodhd::new(
            gateway(&t),
            SecretString::new(TOKEN),
            cfg(100_000),
            syms.clone(),
        )
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(CAPTURE))));
        let hidden = p
            .fetch_history(&request(before_cutoff), &res)
            .await
            .unwrap();
        assert!(
            hidden.corporate_actions.is_empty(),
            "exchange={exchange} must hide dividend at {before_cutoff}"
        );

        // 2. At exact start of `D + 1` in exchange tz (or D+1 12:00Z if unknown): visible.
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok("[]"));
        t.push(RawResponse::ok("[]"));
        t.push(RawResponse::ok(single_div));
        let p = Eodhd::new(gateway(&t), SecretString::new(TOKEN), cfg(100_000), syms)
            .unwrap()
            .with_clock(Arc::new(FixedClock(ts(CAPTURE))));
        let visible = p
            .fetch_history(&request(exact_known_at), &res)
            .await
            .unwrap();
        assert_eq!(visible.corporate_actions.len(), 1, "exchange={exchange}");
        assert_eq!(
            visible.corporate_actions[0].known_at,
            ts(exact_known_at),
            "exchange={exchange}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn tet_cycle_sends_the_date_range_and_returns_raw_bars_only() {
    let t = ScriptedTransport::new();
    push_history(&t);
    let p = connector(&t, cfg(100_000));
    let mut req = request("2026-12-07T12:00:00Z");
    req.start = Some(date(2026, 12, 3));
    req.end = Some(date(2026, 12, 31));
    let query = p.transform_query(&req).unwrap();
    let raw = p.extract_raw(&query).await.unwrap();
    assert_eq!(raw.captured_at, ts(CAPTURE));
    let q = query_of(&t.requests()[0].url);
    assert_eq!(q.get("from").map(String::as_str), Some("2026-12-03"));
    assert_eq!(q.get("to").map(String::as_str), Some("2026-12-31"));
    assert_eq!(q.get("period").map(String::as_str), Some("d"));
    match p.transform_data(raw, &resolver()).unwrap() {
        ProviderOutput::OhlcvBars { figi, bars } => {
            assert_eq!(figi, figi_a());
            // 12-02 is before `start`: only 12-03 remains (12-07 not closed yet).
            assert_eq!(bars.len(), 1);
            assert_eq!(bars[0].close, 52.5);
        }
        other => panic!("unexpected output {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn corporate_action_endpoints_can_be_disabled() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(EOD_BODY));
    let mut c = cfg(100_000);
    c.include_corporate_actions = false;
    let p = connector(&t, c);
    let out = p
        .fetch_history(&request(CAPTURE), &resolver())
        .await
        .unwrap();
    assert_eq!(t.requests().len(), 1);
    assert_eq!(out.bars.len(), 2);
    assert!(out.corporate_actions.is_empty());
}

// ---------------------------------------------------------------------------------
// D1
// ---------------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn d1_only_trusted_mappings_of_the_requested_figi_are_accepted() {
    // Untrusted (fuzzy) mapping for the requested symbol.
    let t = ScriptedTransport::new();
    push_history(&t);
    let p = connector(&t, cfg(100_000));
    let pending = StubResolver::default().with_pending("eodhd", SYN_A, FIGI_PETR4);
    let err = p
        .fetch_history(&request(CAPTURE), &pending)
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("unresolved vendor symbol `SYNA.US`"),
        "{err}"
    );

    // Trusted mapping, but to another instrument.
    let t = ScriptedTransport::new();
    push_history(&t);
    let p = connector(&t, cfg(100_000));
    let other = StubResolver::default().with("eodhd", SYN_A, FIGI_VALE3);
    let err = p
        .fetch_history(&request(CAPTURE), &other)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("unresolved"), "{err}");

    // A FIGI without a registered EODHD symbol is never guessed.
    let t = ScriptedTransport::new();
    let p = connector(&t, cfg(100_000));
    let mut req = request(CAPTURE);
    req.topic = DataHubTopic::MarketQuote(Figi::parse(FIGI_VALE3).unwrap());
    assert!(p.transform_query(&req).is_err());
    assert!(t.requests().is_empty());
}

// ---------------------------------------------------------------------------------
// Rule S5: api_token never leaks
// ---------------------------------------------------------------------------------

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

#[tokio::test(start_paused = true)]
async fn api_token_never_leaks_into_logs_debug_or_errors() {
    let cap = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(cap.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    // Process-global subscriber for this test binary (only this test captures logs) so
    // parallel tests hitting the same `tracing::warn!` callsite cannot cache `never()`.
    let _ = tracing::subscriber::set_global_default(subscriber);

    let t = ScriptedTransport::new();
    // Bulk: 429 (warn path) then success.
    t.push(RawResponse {
        status: 429,
        retry_after: Some(Duration::from_millis(5)),
        body: vec![],
    });
    t.push(RawResponse::ok(BULK_BODY));
    // History: an HTTP 401 (bad token) error.
    t.push(RawResponse {
        status: 401,
        retry_after: None,
        body: format!("{{\"error\":\"invalid api_token {TOKEN}\"}}").into_bytes(),
    });
    // Bulk: transport failure.
    t.push_error("connection reset");
    // Bulk: malformed body echoing the token.
    t.push(RawResponse::ok(format!(
        "[{{\"code\":\"{TOKEN}\",\"date\":1"
    )));
    let p = connector(&t, cfg(100_000));

    let ok = p
        .fetch_bulk_eod("US", None, ts(CAPTURE), &resolver())
        .await
        .unwrap();
    let mut errors = Vec::new();
    errors.push(
        p.fetch_history(&request(CAPTURE), &resolver())
            .await
            .unwrap_err()
            .to_string(),
    );
    let transport_err = p
        .fetch_bulk_eod("US", None, ts(CAPTURE), &resolver())
        .await
        .unwrap_err();
    errors.push(transport_err.to_string());
    errors.push(format!("{transport_err:?}"));
    let parse_err = p
        .fetch_bulk_eod("US", None, ts(CAPTURE), &resolver())
        .await
        .unwrap_err();
    errors.push(parse_err.to_string());
    errors.push(format!("{parse_err:?}"));
    assert!(errors[0].contains("401"), "{}", errors[0]);

    // The token *was* sent (query parameter inside the transport only).
    let reqs = t.requests();
    assert!(reqs
        .iter()
        .all(|r| query_of(&r.url).get("api_token").map(String::as_str) == Some(TOKEN)));

    let mut debug = vec![
        format!("{p:?}"),
        format!("{ok:?}"),
        format!("{reqs:?}"),
        format!("{:?}", SecretString::new(TOKEN)),
    ];
    let query = p.transform_query(&request(CAPTURE)).unwrap();
    debug.push(format!("{query:?}"));

    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("http 429; backing off"),
        "warn path exercised: {logs}"
    );
    assert!(logs.contains("eodhd"), "logs carry the provider id: {logs}");
    for (what, text) in [
        ("logs", vec![logs.clone()]),
        ("errors", errors),
        ("debug", debug),
    ] {
        for s in text {
            assert!(!s.contains(TOKEN), "{what} leaked the token: {s}");
            assert!(
                !s.contains("api_token="),
                "{what} leaked a credential URL: {s}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------
// Performance budget: 50,000-row Bulk EOD parse (< 60 ms median, release)
// ---------------------------------------------------------------------------------

/// Valid synthetic FIGI `BBG` + 8 digits + check digit.
fn synth_figi(n: u32) -> String {
    let body = format!("BBG{n:08}");
    let mut sum = 0u32;
    for (i, b) in body.bytes().enumerate() {
        let v = match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            _ => u32::from(b - b'A') + 10,
        };
        let v = if i % 2 == 1 { v * 2 } else { v };
        sum += v / 10 + v % 10;
    }
    format!("{body}{}", (10 - sum % 10) % 10)
}

fn synthetic_bulk(rows: u32) -> String {
    let mut s = String::with_capacity(rows as usize * 420);
    s.push('[');
    for i in 0..rows {
        if i > 0 {
            s.push(',');
        }
        let px = 10.0 + f64::from(i % 1000) * 0.25;
        s.push_str(&format!(
            "{{\"code\":\"S{i:06}\",\"exchange_short_name\":\"US\",\"date\":\"2026-12-04\",\
             \"open\":{o:.4},\"high\":{h:.4},\"low\":{l:.4},\"close\":{c:.4},\
             \"adjusted_close\":{a:.4},\"volume\":{v},\"prev_close\":{o:.4},\"change\":0.5,\
             \"change_p\":1.25,\"ema_50\":{c:.4},\"ema_200\":{c:.4},\"hi_250d\":{h:.4},\
             \"lo_250d\":{l:.4},\"avgvol_14d\":{v},\"avgvol_50d\":{v},\"avgvol_200d\":{v},\
             \"name\":\"Synthetic {i}\",\"type\":\"Common Stock\",\"MarketCapitalization\":123456789}}",
            o = px,
            h = px + 1.0,
            l = px - 0.5,
            c = px + 0.5,
            a = px * 0.5,
            v = 1000 + i,
        ));
    }
    s.push(']');
    s
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

#[test]
fn eodhd_bulk_50k_parse_under_60ms() {
    const ROWS: u32 = 50_000;
    let body = synthetic_bulk(ROWS);
    // Warm-up + correctness.
    let parsed = parse_bulk_eod(body.as_bytes()).unwrap();
    assert_eq!(parsed.records.len(), ROWS as usize);
    assert_eq!(
        parsed.records[1].bar.close, 10.75,
        "raw close, not adjusted_close"
    );

    // Debug builds only report timings: keep their runtime short.
    let (parse_runs, full_runs) = if cfg!(debug_assertions) {
        (3, 1)
    } else {
        (9, 5)
    };
    let mut samples = Vec::new();
    for _ in 0..parse_runs {
        let t0 = StdInstant::now();
        let p = parse_bulk_eod(body.as_bytes()).unwrap();
        samples.push(t0.elapsed());
        assert_eq!(p.records.len(), ROWS as usize);
    }
    let parse_median = median(samples);

    // Full transform including D1 resolution of every row (reported, not budgeted).
    let mut r = StubResolver::default();
    for i in 0..ROWS {
        r = r.with("eodhd", &format!("S{i:06}.US"), &synth_figi(i));
    }
    let t = ScriptedTransport::new();
    let p = connector(&t, cfg(0));
    let mut full = Vec::new();
    for _ in 0..full_runs {
        let t0 = StdInstant::now();
        let out = p
            .resolve_bulk("US", body.as_bytes(), ts(CAPTURE), &r)
            .unwrap();
        full.push(t0.elapsed());
        assert_eq!(out.bars.len(), ROWS as usize);
    }
    let full_median = median(full);

    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    eprintln!(
        "eodhd_bulk_50k [{profile}]: body {:.2} MiB, parse median {:.3} ms (budget < 60 ms, enforced in release), \
         parse+resolve median {:.3} ms",
        body.len() as f64 / (1024.0 * 1024.0),
        parse_median.as_secs_f64() * 1e3,
        full_median.as_secs_f64() * 1e3,
    );
    if !cfg!(debug_assertions) {
        assert!(
            parse_median < Duration::from_millis(60),
            "release parse median {parse_median:?} exceeds the 60 ms budget"
        );
    }
}
