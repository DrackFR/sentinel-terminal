//! Synthetic contract tests for the personal-use TradingView screener connector
//! (`crates/sentinel-providers/src/personal/tradingview/`).
//!
//! All fixtures are small synthetic JSON payloads (never real TradingView captures).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use jiff::Timestamp;
use sentinel_core::{ProviderId, UseClass};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::official::clock::Clock;
use sentinel_providers::personal::register_personal_providers;
use sentinel_providers::personal::tradingview::{
    ScanFilter, ScanRequest, ScanSymbols, TradingViewConfig, TradingViewScanner, QUOTE_COLUMNS,
};
use sentinel_providers::{FetchMode, ProviderError, ProviderRegistry};

#[derive(Debug)]
struct TestClock(Mutex<Timestamp>);

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

fn clock() -> Arc<dyn Clock> {
    Arc::new(TestClock(Mutex::new(
        "2026-12-08T18:00:00Z".parse().unwrap(),
    )))
}

fn build(enabled: bool, transport: &ScriptedTransport) -> (ProviderRegistry, TradingViewScanner) {
    let mut reg = ProviderRegistry::bundled().unwrap();
    register_personal_providers(&mut reg).unwrap();
    let clock = clock();
    if enabled {
        reg.grant_personal_use(clock.now());
    }
    let id = ProviderId::new("tradingview").unwrap();
    let gw = reg.gateway(&id, Arc::new(transport.clone())).unwrap();
    let scanner =
        TradingViewScanner::new(Arc::new(gw), TradingViewConfig::default()).with_clock(clock);
    (reg, scanner)
}

fn members_request() -> ScanRequest {
    ScanRequest {
        market: "america",
        markets: None,
        columns: Vec::new(),
        filters: vec![ScanFilter::at_least("market_cap_basic", 1e9)],
        sort: Some(("market_cap_basic", true)),
        limit: 600,
        usd: false,
        symbols: Some(ScanSymbols::SymbolSet("SYML:SP;SPX".into())),
    }
}

/// A synthetic answer with one row per entry, cells in [`QUOTE_COLUMNS`] order.
fn answer() -> String {
    let row = |s: &str, t: &str, close: &str, chg: &str| {
        format!(
            r#"{{"s":"{s}","d":["{t}","{t} Corp",{close},{chg},1000,50000,1e11,2e9,2.1e9,"USD","Finance","Major Banks","delayed_streaming_900",1.5,-2.5,12.0,1.2,"stock"]}}"#
        )
    };
    format!(
        r#"{{"totalCount":7,"data":[{},{}]}}"#,
        row("NYSE:SYNA", "SYNA", "50.5", "1.25"),
        row("NASDAQ:SYNB", "SYNB", "null", "null"),
    )
}

#[tokio::test(start_paused = true)]
async fn disabled_by_default_makes_zero_transport_calls() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(answer()));
    let (reg, scanner) = build(false, &t);
    let id = ProviderId::new("tradingview").unwrap();
    assert_eq!(reg.fetch_mode(&id), Some(FetchMode::OptInDownload));
    let manifest = reg.manifest(&id).unwrap();
    assert_eq!(manifest.use_class, UseClass::PersonalUse);
    assert!(!manifest.commercial_redistribution_allowed);
    assert!(matches!(
        scanner.scan_quotes(members_request()).await,
        Err(ProviderError::OptInRequired {
            fetch_mode: FetchMode::OptInDownload,
            ..
        })
    ));
    assert!(
        t.requests().is_empty(),
        "disabled personal_use provider must make 0 network calls"
    );
}

#[tokio::test(start_paused = true)]
async fn scan_posts_one_body_and_reads_quotes() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(answer()));
    let (_reg, scanner) = build(true, &t);
    let (total, quotes) = scanner.scan_quotes(members_request()).await.unwrap();
    let seen = t.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "POST");
    assert_eq!(
        seen[0].url.as_str(),
        "https://scanner.tradingview.com/america/scan"
    );
    assert!(seen[0]
        .user_agent
        .as_deref()
        .unwrap()
        .starts_with("Mozilla/5.0"));
    assert_eq!(total, 7);
    assert_eq!(quotes.len(), 2);
    let a = &quotes[0];
    assert_eq!(a.symbol, "NYSE:SYNA");
    assert_eq!(a.ticker, "SYNA");
    assert_eq!(a.name.as_deref(), Some("SYNA Corp"));
    assert_eq!(a.close, Some(50.5));
    assert_eq!(a.change_pct, Some(1.25));
    assert_eq!(a.float_shares, Some(2e9));
    assert_eq!(a.delay_minutes, Some(15));
    assert_eq!(a.perf_w, Some(1.5));
    assert_eq!(a.perf_ytd, Some(12.0));
    assert_eq!(a.kind.as_deref(), Some("stock"));
    assert_eq!(
        a.known_at,
        "2026-12-08T18:00:00Z".parse::<Timestamp>().unwrap()
    );
    // A null cell stays null: never a zero.
    assert_eq!(quotes[1].close, None);
    assert_eq!(QUOTE_COLUMNS.len(), 18);
}

#[tokio::test(start_paused = true)]
async fn shape_drift_is_a_parse_error() {
    for body in [
        r#"{"totalCount":1}"#.to_owned(),
        r#"{"data":[{"s":"NYSE:SYNA","d":["SYNA"]}]}"#.to_owned(),
        // `close` null on every row: the column moved.
        answer().replace("50.5", "null"),
    ] {
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok(body));
        let (_reg, scanner) = build(true, &t);
        assert!(matches!(
            scanner.scan_quotes(members_request()).await,
            Err(ProviderError::Parse { .. })
        ));
    }
}
