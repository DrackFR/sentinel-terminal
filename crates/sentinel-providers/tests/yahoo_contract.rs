//! Synthetic contract tests for the personal-use Yahoo Finance connector
//! (`crates/sentinel-providers/src/personal/yahoo/`).
//!
//! All fixtures are small synthetic JSON payloads (never real Yahoo captures).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    compute_adjusted_ohlcv, CorporateActionKind, DataHubTopic, DataProvider, EntityNode,
    EntityResolver, Figi, InstrumentNode, Lei, PriceAdjustmentMode, ProviderId, ProviderOutput,
    ProviderRequest, UseClass, VendorTickerMapping,
};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::official::clock::Clock;
use sentinel_providers::personal::register_personal_providers;
use sentinel_providers::personal::yahoo::{
    to_yahoo_symbol, PriceBasis, Yahoo, YahooConfig, YahooIntradayInterval, YahooIntradayRange,
    BROWSER_USER_AGENT,
};
use sentinel_providers::{FetchMode, ProviderError, ProviderRegistry};

const FIGI_SYNTH_US: &str = "BBG000B9XRY4";
const FIGI_SYNTH_BR: &str = "BBG000BLNNH6";

#[derive(Debug)]
struct TestClock(Mutex<Timestamp>);

impl TestClock {
    fn new(iso: &str) -> Arc<Self> {
        Arc::new(Self(Mutex::new(iso.parse().unwrap())))
    }

    fn set(&self, iso: &str) {
        *self.0.lock().unwrap() = iso.parse().unwrap();
    }
}

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

struct MapResolver {
    map: HashMap<(String, String), Figi>,
}

impl MapResolver {
    fn single(provider: &str, symbol: &str, figi: &str) -> Self {
        let mut map = HashMap::new();
        map.insert(
            (provider.to_owned(), symbol.to_owned()),
            Figi::parse(figi).unwrap(),
        );
        Self { map }
    }
}

impl EntityResolver for MapResolver {
    fn resolve_vendor_ticker(
        &self,
        provider: &ProviderId,
        vendor_ticker: &str,
    ) -> Result<Option<VendorTickerMapping>, sentinel_core::CoreError> {
        let figi = self
            .map
            .get(&(provider.as_str().to_owned(), vendor_ticker.to_owned()))
            .cloned();
        Ok(figi
            .map(|figi| VendorTickerMapping::deterministic(provider.clone(), vendor_ticker, figi)))
    }

    fn instrument(&self, _: &Figi) -> Result<Option<InstrumentNode>, sentinel_core::CoreError> {
        Ok(None)
    }

    fn entity_by_lei(&self, _: &Lei) -> Result<Option<EntityNode>, sentinel_core::CoreError> {
        Ok(None)
    }
}

fn yahoo_id() -> ProviderId {
    ProviderId::new("yahoo").unwrap()
}

fn build_yahoo(
    enabled: bool,
    transport: &ScriptedTransport,
    clock: Arc<dyn Clock>,
    symbols: HashMap<Figi, String>,
) -> (ProviderRegistry, Yahoo) {
    let mut reg = ProviderRegistry::bundled().unwrap();
    register_personal_providers(&mut reg).unwrap();
    if enabled {
        reg.grant_personal_use(clock.now());
    }
    let gw = reg
        .gateway(&yahoo_id(), Arc::new(transport.clone()))
        .unwrap();
    let conn = Yahoo::new(Arc::new(gw), YahooConfig::default(), symbols)
        .unwrap()
        .with_clock(clock);
    (reg, conn)
}

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

/// Synthetic daily chart with a 4:1 split on 2025-05-15 and a dividend on 2025-05-13.
/// Timestamps are 13:30 UTC (09:30 America/New_York EDT) for 2025-05-12..16.
/// Pre-split split-adjusted close on 2025-05-14 is 25.00 -> raw traded close = 100.00.
/// Split-adjusted dividend on 2025-05-13 is 0.25 -> raw declared dividend = 1.00.
const SYNTH_SPLIT_CHART: &str = r#"{
  "chart": {
    "result": [{
      "meta": {
        "currency": "USD",
        "symbol": "SYNUS",
        "exchangeName": "NMS",
        "fullExchangeName": "Synthetic Exchange",
        "instrumentType": "EQUITY",
        "gmtoffset": -14400,
        "exchangeTimezoneName": "America/New_York",
        "longName": "Synthetic Corp",
        "shortName": "Synthetic",
        "regularMarketTime": 1747425600,
        "regularMarketPrice": 26.50,
        "chartPreviousClose": 24.00
      },
      "timestamp": [1747056600, 1747143000, 1747229400, 1747315800, 1747402200],
      "indicators": {
        "quote": [{
          "open":   [24.50, 24.80, 24.90, 25.20, 26.00],
          "high":   [25.10, 25.20, 25.30, 26.10, 26.80],
          "low":    [24.20, 24.60, 24.70, 25.00, 25.80],
          "close":  [24.75, 25.00, 25.00, 26.00, 26.50],
          "volume": [4000000, 4400000, 4800000, 5000000, 5200000]
        }],
        "adjclose": [{
          "adjclose": [24.25, 24.75, 24.75, 26.00, 26.50]
        }]
      },
      "events": {
        "dividends": {
          "1747143000": { "amount": 0.25, "date": 1747143000 }
        },
        "splits": {
          "1747315800": { "date": 1747315800, "numerator": 4.0, "denominator": 1.0, "splitRatio": "4:1" }
        }
      }
    }],
    "error": null
  }
}"#;

/// Synthetic chart with a 1:10 reverse split on 2025-05-15 (`numerator = 1, denominator = 10`).
const SYNTH_REVERSE_SPLIT_CHART: &str = r#"{
  "chart": {
    "result": [{
      "meta": {
        "currency": "BRL",
        "symbol": "SYN3.SA",
        "exchangeName": "SAO",
        "gmtoffset": -10800,
        "regularMarketTime": 1747425600,
        "regularMarketPrice": 15.00
      },
      "timestamp": [1747229400, 1747315800],
      "indicators": {
        "quote": [{
          "open":   [14.00, 14.50],
          "high":   [15.00, 15.50],
          "low":    [13.50, 14.20],
          "close":  [14.50, 15.00],
          "volume": [100000, 120000]
        }]
      },
      "events": {
        "splits": {
          "1747315800": { "date": 1747315800, "numerator": 1.0, "denominator": 10.0 }
        }
      }
    }],
    "error": null
  }
}"#;

const SYNTH_INTRADAY_CHART: &str = r#"{
  "chart": {
    "result": [{
      "meta": {
        "currency": "USD",
        "symbol": "SYNUS",
        "gmtoffset": -14400
      },
      "timestamp": [1747402200, 1747402500, 1747402800],
      "indicators": {
        "quote": [{
          "open":   [26.00, null, 26.20],
          "high":   [26.25, null, 26.40],
          "low":    [25.95, null, 26.10],
          "close":  [26.15, null, 26.35],
          "volume": [10000, null, 12500]
        }]
      }
    }],
    "error": null
  }
}"#;

const SYNTH_SEARCH: &str = r#"{
  "quotes": [
    {
      "symbol": "SYN4.SA",
      "shortname": "SYNTHETIC PN",
      "longname": "Synthetic Energy S.A.",
      "exchange": "SAO",
      "exchDisp": "Sao Paulo",
      "quoteType": "EQUITY"
    },
    { "index": "news-without-symbol" }
  ]
}"#;

#[tokio::test(start_paused = true)]
async fn disabled_by_default_makes_zero_transport_calls() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(SYNTH_SPLIT_CHART));
    let clock = TestClock::new("2025-05-20T18:00:00Z");
    let figi = Figi::parse(FIGI_SYNTH_US).unwrap();
    let (reg, yahoo) = build_yahoo(
        false,
        &t,
        clock,
        HashMap::from([(figi.clone(), "SYNUS".to_owned())]),
    );

    assert_eq!(reg.fetch_mode(&yahoo_id()), Some(FetchMode::OptInDownload));
    assert_eq!(yahoo.manifest().use_class, UseClass::PersonalUse);
    assert!(!yahoo.manifest().commercial_redistribution_allowed);

    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi),
        as_of_date: "2025-05-20T18:00:00Z".parse().unwrap(),
        start: Some(d(2025, 5, 12)),
        end: Some(d(2025, 5, 16)),
    };
    let q = yahoo.transform_query(&req).unwrap();

    assert!(matches!(
        yahoo.fetch_daily_raw(&q).await,
        Err(ProviderError::OptInRequired {
            fetch_mode: FetchMode::OptInDownload,
            ..
        })
    ));
    assert!(matches!(
        yahoo
            .fetch_intraday(
                "SYNUS",
                YahooIntradayInterval::Min5,
                YahooIntradayRange::Day1
            )
            .await,
        Err(ProviderError::OptInRequired { .. })
    ));
    assert!(matches!(
        yahoo.fetch_quote("SYNUS").await,
        Err(ProviderError::OptInRequired { .. })
    ));
    // Search must NOT swallow OptInRequired.
    assert!(matches!(
        yahoo.search("synthetic", 5).await,
        Err(ProviderError::OptInRequired { .. })
    ));
    assert!(
        t.requests().is_empty(),
        "disabled personal_use provider must make 0 network calls"
    );
}

#[tokio::test(start_paused = true)]
async fn daily_chart_unadjusts_splits_dividends_and_round_trips_with_core() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(SYNTH_SPLIT_CHART));
    let clock = TestClock::new("2025-05-20T18:00:00Z");
    let figi = Figi::parse(FIGI_SYNTH_US).unwrap();
    let (_reg, yahoo) = build_yahoo(
        true,
        &t,
        clock.clone(),
        HashMap::from([(figi.clone(), "SYNUS".to_owned())]),
    );
    let resolver = MapResolver::single("yahoo", "SYNUS", FIGI_SYNTH_US);

    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi.clone()),
        as_of_date: "2025-05-20T18:00:00Z".parse().unwrap(),
        start: Some(d(2025, 5, 12)),
        end: Some(d(2025, 5, 16)),
    };
    let q = yahoo.transform_query(&req).unwrap();
    let raw = yahoo.fetch_daily_raw(&q).await.unwrap();
    let out = yahoo.parse_daily(&raw, &resolver).unwrap();

    // Browser User-Agent was sent.
    assert_eq!(
        t.requests()[0].user_agent.as_deref(),
        Some(BROWSER_USER_AGENT)
    );
    assert_eq!(out.price_basis, PriceBasis::ReconstructedFromSplits);
    assert_eq!(out.bars.len(), 5);

    // Pre-split bars (May 12..14) multiplied by 4.0, volume divided by 4.0.
    assert!((out.bars[0].close - 99.0).abs() < 1e-9);
    assert!((out.bars[0].volume - 1_000_000.0).abs() < 1e-6);
    assert!((out.bars[2].close - 100.0).abs() < 1e-9);
    assert!((out.bars[2].volume - 1_200_000.0).abs() < 1e-6);
    // Post-split bars (May 15..16) unchanged (factor = 1.0).
    assert!((out.bars[3].close - 26.0).abs() < 1e-9);
    assert!((out.bars[3].volume - 5_000_000.0).abs() < 1e-6);
    assert!((out.bars[4].close - 26.5).abs() < 1e-9);

    // Corporate actions: 1 split (4:1) + 1 unadjusted dividend (0.25 * 4 = 1.00),
    // both stamped with known_at = captured_at (never earlier).
    assert_eq!(out.corporate_actions.len(), 2);
    let split = out
        .corporate_actions
        .iter()
        .find(|e| e.kind == CorporateActionKind::Split)
        .unwrap();
    assert_eq!(split.ex_date, d(2025, 5, 15));
    assert_eq!((split.ratio_numerator, split.ratio_denominator), (4.0, 1.0));
    assert_eq!(split.known_at, clock.now());

    let div = out
        .corporate_actions
        .iter()
        .find(|e| e.kind == CorporateActionKind::Dividend)
        .unwrap();
    assert_eq!(div.ex_date, d(2025, 5, 13));
    assert!((div.cash_amount.unwrap() - 1.0).abs() < 1e-9);
    assert_eq!(div.known_at, clock.now());

    // Round-trip proof: sentinel-core's SplitAdjusted over our raw bars + split event
    // reproduces Yahoo's split-adjusted close series.
    let adj = compute_adjusted_ohlcv(
        &out.bars,
        &out.corporate_actions,
        PriceAdjustmentMode::SplitAdjusted,
        clock.now(),
    )
    .unwrap();
    assert!((adj[0].close - 24.75).abs() < 1e-9);
    assert!((adj[2].close - 25.00).abs() < 1e-9);
    assert!((adj[3].close - 26.00).abs() < 1e-9);
}

#[tokio::test(start_paused = true)]
async fn reverse_split_and_pit_as_of_cutoff() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(SYNTH_REVERSE_SPLIT_CHART));
    let clock = TestClock::new("2025-05-20T18:00:00Z");
    let figi = Figi::parse(FIGI_SYNTH_BR).unwrap();
    let (_reg, yahoo) = build_yahoo(
        true,
        &t,
        clock.clone(),
        HashMap::from([(figi.clone(), "SYN3.SA".to_owned())]),
    );
    let resolver = MapResolver::single("yahoo", "SYN3.SA", FIGI_SYNTH_BR);

    // as_of is BEFORE captured_at: corporate actions must NOT leak (zero look-ahead).
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi),
        as_of_date: "2025-05-16T00:00:00Z".parse().unwrap(),
        start: Some(d(2025, 5, 14)),
        end: Some(d(2025, 5, 15)),
    };
    let q = yahoo.transform_query(&req).unwrap();
    let raw = yahoo.fetch_daily_raw(&q).await.unwrap();
    let out = yahoo.parse_daily(&raw, &resolver).unwrap();

    // Pre-reverse-split bar (May 14) multiplied by 1/10 = 0.1 -> raw close = 1.45, vol = 1_000_000.
    assert!((out.bars[0].close - 1.45).abs() < 1e-9);
    assert!((out.bars[0].volume - 1_000_000.0).abs() < 1e-6);
    assert!((out.bars[1].close - 15.00).abs() < 1e-9);
    assert!(
        out.corporate_actions.is_empty(),
        "actions with known_at (capture time) > as_of must be excluded"
    );
}

#[tokio::test(start_paused = true)]
async fn drift_detection_rejects_all_null_close_and_missing_quote() {
    let t = ScriptedTransport::new();
    let all_null = r#"{
      "chart": {
        "result": [{
          "meta": { "symbol": "DRIFT", "gmtoffset": 0 },
          "timestamp": [1747056600, 1747143000],
          "indicators": { "quote": [{ "open": [null, null], "high": [null, null], "low": [null, null], "close": [null, null], "volume": [null, null] }] }
        }],
        "error": null
      }
    }"#;
    let missing_quote = r#"{
      "chart": {
        "result": [{
          "meta": { "symbol": "DRIFT", "gmtoffset": 0 },
          "timestamp": [1747056600],
          "indicators": {}
        }],
        "error": null
      }
    }"#;
    let all_null_ohl = r#"{
      "chart": {
        "result": [{
          "meta": { "symbol": "DRIFT", "gmtoffset": 0 },
          "timestamp": [1747056600, 1747143000, 1747229400, 1747315800, 1747402200],
          "indicators": { "quote": [{
            "open": [null, null, null, null, null],
            "high": [null, null, null, null, null],
            "low":  [null, null, null, null, null],
            "close": [10.0, 11.0, 12.0, 13.0, 14.0],
            "volume": [100, 100, 100, 100, 100]
          }] }
        }],
        "error": null
      }
    }"#;
    t.push(RawResponse::ok(all_null));
    t.push(RawResponse::ok(missing_quote));
    t.push(RawResponse::ok(all_null_ohl));

    let clock = TestClock::new("2025-05-20T18:00:00Z");
    let figi = Figi::parse(FIGI_SYNTH_US).unwrap();
    let (_reg, yahoo) = build_yahoo(
        true,
        &t,
        clock,
        HashMap::from([(figi.clone(), "DRIFT".to_owned())]),
    );
    let resolver = MapResolver::single("yahoo", "DRIFT", FIGI_SYNTH_US);
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi),
        as_of_date: "2025-05-20T18:00:00Z".parse().unwrap(),
        start: None,
        end: None,
    };
    let q = yahoo.transform_query(&req).unwrap();

    for case in ["all_null_close", "missing_quote", "all_null_ohl"] {
        let raw = yahoo.fetch_daily_raw(&q).await.unwrap();
        let err = yahoo.parse_daily(&raw, &resolver).unwrap_err();
        assert!(
            matches!(err, ProviderError::Parse { .. }),
            "{case}: expected schema drift Parse error, got {err:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn cookie_crumb_handshake_caches_and_refreshes_on_401_and_ttl() {
    let t = ScriptedTransport::new();
    // 1. Initial chart call gets 401 -> triggers cookie+crumb handshake -> retry succeeds.
    t.push(RawResponse {
        status: 401,
        retry_after: None,
        body: b"unauthorized".to_vec(),
    });
    // fc.yahoo.com answers 404 with Set-Cookie: A3=...
    t.push_with_cookies(
        RawResponse {
            status: 404,
            retry_after: None,
            body: Vec::new(),
        },
        vec!["A3=d=SYNTHCOOKIE1; Path=/; Domain=.yahoo.com".to_owned()],
    );
    // /v1/test/getcrumb returns crumb #1
    t.push(RawResponse::ok("crumbOne123"));
    // Retry with crumb #1 succeeds
    t.push(RawResponse::ok(SYNTH_SPLIT_CHART));

    // 2. Second call while within TTL: chart gets 401 -> reuses cached crumb #1 without re-fetching cookie!
    t.push(RawResponse {
        status: 401,
        retry_after: None,
        body: Vec::new(),
    });
    t.push(RawResponse::ok(SYNTH_SPLIT_CHART));

    // 3. Third call after TTL expiry (> 3600s): gets 401 -> fetches fresh cookie + crumb #2!
    t.push(RawResponse {
        status: 401,
        retry_after: None,
        body: Vec::new(),
    });
    t.push_with_cookies(
        RawResponse {
            status: 404,
            retry_after: None,
            body: Vec::new(),
        },
        vec!["A3=d=SYNTHCOOKIE2; Path=/".to_owned()],
    );
    t.push(RawResponse::ok("crumbTwo456"));
    t.push(RawResponse::ok(SYNTH_SPLIT_CHART));

    let clock = TestClock::new("2025-05-20T18:00:00Z");
    let figi = Figi::parse(FIGI_SYNTH_US).unwrap();
    let (_reg, yahoo) = build_yahoo(
        true,
        &t,
        clock.clone(),
        HashMap::from([(figi.clone(), "SYNUS".to_owned())]),
    );

    let q1 = yahoo.fetch_quote("SYNUS").await.unwrap();
    assert!((q1.price - 26.50).abs() < 1e-9);
    assert_eq!(t.requests().len(), 4);
    assert!(t.requests()[3].url.as_str().contains("crumb=crumbOne123"));

    // 30 minutes later: within CRUMB_TTL_SECS -> reuses crumbOne123 (no fc.yahoo.com call).
    clock.set("2025-05-20T18:30:00Z");
    let q2 = yahoo.fetch_quote("SYNUS").await.unwrap();
    assert!((q2.price - 26.50).abs() < 1e-9);
    assert_eq!(t.requests().len(), 6);
    assert!(t.requests()[5].url.as_str().contains("crumb=crumbOne123"));

    // 2 hours later: TTL expired -> refreshes cookie + crumbTwo456.
    clock.set("2025-05-20T20:05:00Z");
    let q3 = yahoo.fetch_quote("SYNUS").await.unwrap();
    assert!((q3.price - 26.50).abs() < 1e-9);
    assert_eq!(t.requests().len(), 10);
    assert!(t.requests()[9].url.as_str().contains("crumb=crumbTwo456"));
}

#[tokio::test(start_paused = true)]
async fn intraday_quote_and_search_work_and_validate_bounds() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(SYNTH_INTRADAY_CHART));
    t.push(RawResponse::ok(SYNTH_SPLIT_CHART));
    t.push(RawResponse::ok(SYNTH_SEARCH));
    t.push(RawResponse {
        status: 500,
        retry_after: None,
        body: Vec::new(),
    });

    let clock = TestClock::new("2025-05-20T18:00:00Z");
    let (_reg, yahoo) = build_yahoo(true, &t, clock.clone(), HashMap::new());

    // Range exceeding Yahoo's 7-day cap for 1m bars fails before transport.
    assert!(matches!(
        yahoo
            .fetch_intraday(
                "SYNUS",
                YahooIntradayInterval::Min1,
                YahooIntradayRange::Month1
            )
            .await,
        Err(ProviderError::InvalidConfig(_))
    ));
    assert!(t.requests().is_empty());

    // Valid intraday call drops the null-close gap row and keeps 2 bars.
    let intra = yahoo
        .fetch_intraday(
            "SYNUS",
            YahooIntradayInterval::Min5,
            YahooIntradayRange::Day1,
        )
        .await
        .unwrap();
    assert_eq!(intra.bars.len(), 2);
    assert_eq!(intra.drift.null_close_rows, 1);
    assert!((intra.bars[0].close - 26.15).abs() < 1e-9);
    assert!((intra.bars[1].close - 26.35).abs() < 1e-9);

    // Quote derives price, prev_close (prior session = 26.00), change_pct, and known_at = captured_at.
    let quote = yahoo.fetch_quote("SYNUS").await.unwrap();
    assert!((quote.price - 26.50).abs() < 1e-9);
    assert!((quote.prev_close.unwrap() - 26.00).abs() < 1e-9);
    assert_eq!(quote.known_at, clock.now());
    let snap = quote.to_quote_snapshot(Figi::parse(FIGI_SYNTH_US).unwrap(), Some(5_200_000.0));
    assert!((snap.last - 26.50).abs() < 1e-9);

    // Search parses symbols and degrades cleanly to [] on upstream 500.
    let hits = yahoo.search("synthetic", 5).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].symbol, "SYN4.SA");
    assert_eq!(hits[0].exchange.as_deref(), Some("SAO"));

    let empty = yahoo.search("degraded", 5).await.unwrap();
    assert!(empty.is_empty());
}

#[tokio::test(start_paused = true)]
async fn tet_pipeline_and_symbol_mapping_and_429_throttle() {
    assert_eq!(to_yahoo_symbol("PETR4", Some("B3")).unwrap(), "PETR4.SA");
    assert_eq!(to_yahoo_symbol("AAPL", Some("US")).unwrap(), "AAPL");
    assert_eq!(to_yahoo_symbol("IBOV", Some("B3")).unwrap(), "^BVSP");
    assert_eq!(to_yahoo_symbol("EURUSD", Some("FX")).unwrap(), "EURUSD=X");
    assert_eq!(to_yahoo_symbol("BTC", Some("CC")).unwrap(), "BTC-USD");

    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 429,
        retry_after: Some(Duration::from_secs(1)),
        body: Vec::new(),
    });
    t.push(RawResponse::ok(SYNTH_SPLIT_CHART));

    let clock = TestClock::new("2025-05-20T18:00:00Z");
    let figi = Figi::parse(FIGI_SYNTH_US).unwrap();
    let (_reg, yahoo) = build_yahoo(
        true,
        &t,
        clock,
        HashMap::from([(figi.clone(), "SYNUS".to_owned())]),
    );
    let resolver = MapResolver::single("yahoo", "SYNUS", FIGI_SYNTH_US);

    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi.clone()),
        as_of_date: "2025-05-20T18:00:00Z".parse().unwrap(),
        start: Some(d(2025, 5, 12)),
        end: Some(d(2025, 5, 16)),
    };
    let q = yahoo.transform_query(&req).unwrap();
    let raw = yahoo.extract_raw(&q).await.unwrap();
    match yahoo.transform_data(raw, &resolver).unwrap() {
        ProviderOutput::OhlcvBars { figi: f, bars } => {
            assert_eq!(f, figi);
            assert_eq!(bars.len(), 5);
        }
        other => panic!("expected OhlcvBars, got {other:?}"),
    }
    assert_eq!(t.requests().len(), 2, "429 retried once then succeeded");
}
