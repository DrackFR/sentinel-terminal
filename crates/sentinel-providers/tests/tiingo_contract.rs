//! Offline contract tests for Tiingo (SPEC-0010 §4.2):
//! manifest compliance, 30Y raw OHLCV vs corporate actions (`divCash`/`splitFactor`),
//! IEX live (`A`) vs off-hours (`*`) freshness badges, Starter-tier quota limits
//! (50 req/hour, 1,000 req/day, 500 unique symbols/month), Rule D1 `EntityResolver`
//! checks, and Rule S5 `Authorization: Token <secret>` injection with zero secret leaks.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use common::*;
use jiff::Timestamp;
use sentinel_core::{
    compute_adjusted_ohlcv, AssetClass, CorporateActionKind, DataHubTopic, DataProvider, Figi,
    FreshnessBadge, PriceAdjustmentMode, Protocol, ProviderManifest, ProviderOutput,
    ProviderRequest, RateLimitKind, SeriesId,
};
use sentinel_providers::global::tiingo::{
    Tiingo, TiingoConfig, TiingoEndpoint, TiingoQuotaLimits, TiingoQuotaUsage, STARTER_DAILY_LIMIT,
    STARTER_HOURLY_LIMIT, STARTER_MONTHLY_UNIQUE_SYMBOLS, TIINGO_TOML,
};
use sentinel_providers::http::{
    Auth, HttpGateway, RawResponse, ReqwestTransport, ScriptedTransport, SecretString,
};
use sentinel_providers::manifest::load_manifest;
use sentinel_providers::official::clock::{Clock, FixedClock};
use sentinel_providers::RateLimiter;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing_subscriber::fmt::MakeWriter;

const TOKEN: &str = "TIINGO-CONTRACT-TOKEN-7741";
const CAPTURE_EOD: &str = "2026-12-07T12:00:00Z";
const SYNTH_SYM: &str = "SYNTH";

const EOD_FIXTURE: &[u8] = include_bytes!("../src/global/tiingo/fixtures/eod_synth.json");
const IEX_LIVE_FIXTURE: &[u8] = include_bytes!("../src/global/tiingo/fixtures/iex_live_synth.json");
const IEX_AFTER_HOURS_FIXTURE: &[u8] =
    include_bytes!("../src/global/tiingo/fixtures/iex_after_hours_synth.json");

#[derive(Debug)]
struct SettableClock(Mutex<Timestamp>);

impl Clock for SettableClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

#[derive(Clone, Default)]
struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogCapture {
    type Writer = LogCapture;

    fn make_writer(&'a self) -> LogCapture {
        self.clone()
    }
}

fn global_log_capture() -> LogCapture {
    static CAPTURE: OnceLock<LogCapture> = OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let cap = LogCapture::default();
            let sub = tracing_subscriber::fmt()
                .with_writer(cap.clone())
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .finish();
            let _ = tracing::subscriber::set_global_default(sub);
            cap
        })
        .clone()
}

/// Generates a deterministic, checksum-valid OpenFIGI string for synthetic tests.
fn synthetic_figi(index: u32) -> Figi {
    let prefix = format!("BBG{index:08}");
    let mut sum = 0u32;
    for (i, b) in prefix.bytes().enumerate() {
        let v = match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            b'A'..=b'Z' => u32::from(b - b'A') + 10,
            _ => unreachable!(),
        };
        let mut n = if i % 2 == 1 { v * 2 } else { v };
        while n > 0 {
            sum += n % 10;
            n /= 10;
        }
    }
    let check = (10 - sum % 10) % 10;
    Figi::parse(&format!("{prefix}{check}")).unwrap()
}

fn synth_figi() -> Figi {
    Figi::parse(FIGI_PETR4).unwrap()
}

fn resolver() -> StubResolver {
    StubResolver::default().with("tiingo", SYNTH_SYM, FIGI_PETR4)
}

fn config(endpoint: TiingoEndpoint) -> TiingoConfig {
    TiingoConfig {
        base_url: "https://example.invalid".into(),
        endpoint,
        quota: TiingoQuotaLimits::default(),
    }
}

fn connector(t: &ScriptedTransport, cfg: TiingoConfig, capture: &str) -> Tiingo {
    let mut symbols = HashMap::new();
    symbols.insert(synth_figi(), SYNTH_SYM.to_owned());
    Tiingo::new(gateway(t), SecretString::new(TOKEN), cfg, symbols)
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(capture))))
}

fn req_at(
    as_of: &str,
    start: Option<(i16, i8, i8)>,
    end: Option<(i16, i8, i8)>,
) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MarketQuote(synth_figi()),
        as_of_date: ts(as_of),
        start: start.map(|d| date(d.0, d.1, d.2)),
        end: end.map(|d| date(d.0, d.1, d.2)),
    }
}

#[test]
fn manifest_declares_tiingo_starter_profile_and_non_commercial_redistribution() {
    let embedded = ProviderManifest::from_toml_str(TIINGO_TOML).unwrap();
    let on_disk = load_manifest(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/global/tiingo/provider.toml"),
    )
    .unwrap();
    assert_eq!(embedded, on_disk);
    assert_eq!(embedded.id.as_str(), "tiingo");
    assert_eq!(embedded.region, "US");
    assert_eq!(
        embedded.asset_classes,
        vec![
            AssetClass::Eq,
            AssetClass::Etf,
            AssetClass::Cur,
            AssetClass::Cc
        ]
    );
    assert_eq!(embedded.protocols, vec![Protocol::Rest]);
    assert!(!embedded.pit_vintages);
    assert!(embedded.byok_required);
    assert!(
        !embedded.commercial_redistribution_allowed,
        "Tiingo personal/Starter tier must prohibit commercial redistribution"
    );
    assert_eq!(embedded.contract_tests, vec!["tests/tiingo_contract.rs"]);
    assert_eq!(embedded.rate_limit.kind, RateLimitKind::TokenBucket);
    assert_eq!(embedded.rate_limit.requests, 50);
    assert_eq!(embedded.rate_limit.per_seconds, 3600);
    assert_eq!(embedded.rate_limit.burst, Some(10));

    let t = ScriptedTransport::new();
    let p = connector(&t, config(TiingoEndpoint::DailyEod), CAPTURE_EOD);
    assert_eq!(p.manifest(), &embedded);
}

#[tokio::test(start_paused = true)]
async fn eod_separates_raw_ohlcv_from_dividends_splits_and_reverse_splits() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(EOD_FIXTURE));
    let p = connector(&t, config(TiingoEndpoint::DailyEod), CAPTURE_EOD);

    let req = req_at(CAPTURE_EOD, Some((2026, 12, 1)), Some((2026, 12, 7)));
    let out = p.fetch_eod(&req, &resolver()).await.unwrap();

    assert_eq!(out.figi, synth_figi());
    assert_eq!(out.freshness, FreshnessBadge::DelayedEod);
    assert_eq!(out.freshness.symbol(), "*");

    // Request path and query parameters.
    let seen = &t.requests()[0];
    assert_eq!(seen.url.path(), "/tiingo/daily/SYNTH/prices");
    let query: HashMap<String, String> = seen
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(query.get("format").map(String::as_str), Some("json"));
    assert_eq!(
        query.get("startDate").map(String::as_str),
        Some("2026-12-01")
    );
    assert_eq!(query.get("endDate").map(String::as_str), Some("2026-12-07"));

    // 4 completed days (Dec 2, 3, 4, 5); unfinished Dec 7 row is excluded (no look-ahead).
    assert_eq!(out.bars.len(), 4);
    // Row 0 (Dec 2): raw OHLCV (100/104/99/102, vol 500k) — NEVER adj* (25/26/24.75/25.5)!
    assert_eq!(
        (
            out.bars[0].open,
            out.bars[0].high,
            out.bars[0].low,
            out.bars[0].close,
            out.bars[0].volume,
        ),
        (100.0, 104.0, 99.0, 102.0, 500_000.0)
    );
    assert_eq!(out.bars[1].close, 102.5);
    assert_eq!(out.bars[2].close, 26.0);
    assert_eq!(out.bars[3].close, 262.0);

    // Corporate actions: Dividend (Dec 3), Split 4:1 (Dec 4), ReverseSplit 0.1 (Dec 5).
    // The unfinished Dec 7 row's dividend & split must NOT appear!
    assert_eq!(out.corporate_actions.len(), 3);

    let div = &out.corporate_actions[0];
    assert_eq!(div.kind, CorporateActionKind::Dividend);
    assert_eq!(div.ex_date, date(2026, 12, 3));
    assert_eq!(div.cash_amount, Some(0.25));
    assert_eq!((div.ratio_numerator, div.ratio_denominator), (1.0, 1.0));
    assert_eq!(div.currency.as_str(), "USD");
    assert_eq!(div.known_at, ts(CAPTURE_EOD));
    assert_eq!(div.source_provider.as_str(), "tiingo");

    let split = &out.corporate_actions[1];
    assert_eq!(split.kind, CorporateActionKind::Split);
    assert_eq!(split.ex_date, date(2026, 12, 4));
    assert_eq!((split.ratio_numerator, split.ratio_denominator), (4.0, 1.0));
    assert_eq!(split.cash_amount, None);
    assert_eq!(split.known_at, ts(CAPTURE_EOD));

    let rev = &out.corporate_actions[2];
    assert_eq!(rev.kind, CorporateActionKind::ReverseSplit);
    assert_eq!(rev.ex_date, date(2026, 12, 5));
    assert_eq!((rev.ratio_numerator, rev.ratio_denominator), (0.1, 1.0));
    assert_eq!(rev.cash_amount, None);
    assert_eq!(rev.known_at, ts(CAPTURE_EOD));

    // Verify Rule D3 end-to-end: raw bars + separated actions compute adjusted series cleanly.
    let split_adj = compute_adjusted_ohlcv(
        &out.bars,
        &out.corporate_actions,
        PriceAdjustmentMode::SplitAdjusted,
        ts(CAPTURE_EOD),
    )
    .unwrap();
    assert_eq!(split_adj.len(), 4);
    // Dec 2 raw close 102.0 * (1/4) * (1/0.1) = 102.0 * 2.5 = 255.0.
    assert!((split_adj[0].close - 255.0).abs() < 1e-9);
    // Dec 5 post-actions close stays 262.0.
    assert!((split_adj[3].close - 262.0).abs() < 1e-9);
}

#[tokio::test(start_paused = true)]
async fn eod_corporate_actions_respect_first_capture_known_at_no_backfill_lookahead() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(EOD_FIXTURE));
    // Captured on Dec 7, but caller queries point-in-time as of Dec 6 -> known_at > as_of!
    let p = connector(&t, config(TiingoEndpoint::DailyEod), "2026-12-07T12:00:00Z");
    let req = req_at("2026-12-06T12:00:00Z", None, None);
    let out = p.fetch_eod(&req, &resolver()).await.unwrap();

    // Completed bars through Dec 5 are visible, but backfilled corporate actions captured
    // on Dec 7 have `known_at = Dec 7 > as_of = Dec 6` and are excluded.
    assert_eq!(out.bars.len(), 4);
    assert!(out.corporate_actions.is_empty());
}

#[tokio::test(start_paused = true)]
async fn iex_quote_tags_live_during_market_hours_and_delayed_eod_outside_hours() {
    // 1) During US regular market hours (Mon 2026-12-07 10:30:10 EST == 15:30:10Z),
    // active quote aged 9.5s -> FreshnessBadge::Live (`A`).
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(IEX_LIVE_FIXTURE));
    let live_clock = "2026-12-07T15:30:10Z";
    let p = connector(&t, config(TiingoEndpoint::IexQuote), live_clock);
    let out = p
        .fetch_iex_quote(&req_at(live_clock, None, None), &resolver())
        .await
        .unwrap();

    assert_eq!(t.requests()[0].url.path(), "/iex/SYNTH");
    assert_eq!(out.freshness, FreshnessBadge::Live);
    assert_eq!(out.freshness.symbol(), "A");
    assert_eq!(out.quote.figi, synth_figi());
    assert_eq!(out.quote.bid, 145.49);
    assert_eq!(out.quote.ask, 145.50);
    assert_eq!(out.quote.last, 145.50);
    assert_eq!(out.quote.bid_size, 200.0);
    assert_eq!(out.quote.ask_size, 350.0);
    assert_eq!(out.quote.volume, 1_250_400.0);
    assert_eq!(
        out.quote.timestamp_ns,
        ts("2026-12-07T15:30:00.500000000Z").as_nanosecond() as i64
    );

    // 2) After-hours (Mon 2026-12-07 17:00:00 EST == 22:00:00Z), null book/last falling
    // back to `tngoLast` -> FreshnessBadge::DelayedEod (`*`).
    let t2 = ScriptedTransport::new();
    t2.push(RawResponse::ok(IEX_AFTER_HOURS_FIXTURE));
    let off_clock = "2026-12-07T22:00:00Z";
    let p2 = connector(&t2, config(TiingoEndpoint::IexQuote), off_clock);
    let out2 = p2
        .fetch_iex_quote(&req_at(off_clock, None, None), &resolver())
        .await
        .unwrap();

    assert_eq!(out2.freshness, FreshnessBadge::DelayedEod);
    assert_eq!(out2.freshness.symbol(), "*");
    assert_eq!(out2.quote.last, 146.05);
    assert_eq!((out2.quote.bid, out2.quote.ask), (0.0, 0.0));
    assert_eq!(out2.quote.volume, 2_890_100.0);

    // 3) Quote timestamp strictly after `as_of_date` is rejected (no look-ahead).
    let t3 = ScriptedTransport::new();
    t3.push(RawResponse::ok(IEX_LIVE_FIXTURE));
    let p3 = connector(&t3, config(TiingoEndpoint::IexQuote), live_clock);
    let err = p3
        .fetch_iex_quote(&req_at("2026-12-07T15:00:00Z", None, None), &resolver())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("as_of_date"), "{err}");
}

#[tokio::test(start_paused = true)]
async fn starter_quota_enforces_hourly_daily_and_retry_accounting_with_utc_rollover() {
    // 1) Exact Starter 50 req/hour cap and hourly UTC rollover.
    let t = ScriptedTransport::new();
    for _ in 0..55 {
        t.push(RawResponse::ok(EOD_FIXTURE));
    }
    let clock = Arc::new(SettableClock(Mutex::new(ts("2026-12-07T14:10:00Z"))));
    let mut symbols = HashMap::new();
    symbols.insert(synth_figi(), SYNTH_SYM.to_owned());
    let p = Tiingo::new(
        gateway(&t),
        SecretString::new(TOKEN),
        config(TiingoEndpoint::DailyEod),
        symbols,
    )
    .unwrap()
    .with_clock(clock.clone());

    let req = req_at(CAPTURE_EOD, None, None);
    for _ in 0..STARTER_HOURLY_LIMIT {
        p.fetch_eod(&req, &resolver()).await.unwrap();
    }
    assert_eq!(
        p.quota_usage(),
        TiingoQuotaUsage {
            requests_this_hour: 50,
            requests_today: 50,
            unique_symbols_this_month: 1,
        }
    );
    // 51st request in the same UTC hour is blocked before hitting transport.
    let err = p.fetch_eod(&req, &resolver()).await.unwrap_err();
    assert!(err.to_string().contains("budget"), "{err}");
    assert_eq!(t.requests().len(), 50);

    // Advance clock to next UTC hour: hourly resets, daily keeps 50.
    *clock.0.lock().unwrap() = ts("2026-12-07T15:00:00Z");
    assert_eq!(p.quota_usage().requests_this_hour, 0);
    assert_eq!(p.quota_usage().requests_today, 50);
    p.fetch_eod(&req, &resolver()).await.unwrap();
    assert_eq!(p.quota_usage().requests_this_hour, 1);
    assert_eq!(p.quota_usage().requests_today, 51);

    // 2) Daily cap enforced across hours, then resets on UTC midnight; 429 retries charged.
    let t2 = ScriptedTransport::new();
    t2.push(RawResponse {
        status: 429,
        retry_after: None,
        body: vec![],
    });
    for _ in 0..5 {
        t2.push(RawResponse::ok(EOD_FIXTURE));
    }
    let clock2 = Arc::new(SettableClock(Mutex::new(ts("2026-12-07T22:00:00Z"))));
    let mut cfg2 = config(TiingoEndpoint::DailyEod);
    cfg2.quota = TiingoQuotaLimits {
        max_requests_per_hour: 2,
        max_requests_per_day: 3,
        max_unique_symbols_per_month: STARTER_MONTHLY_UNIQUE_SYMBOLS,
    };
    let mut symbols2 = HashMap::new();
    symbols2.insert(synth_figi(), SYNTH_SYM.to_owned());
    let p2 = Tiingo::new(gateway(&t2), SecretString::new(TOKEN), cfg2, symbols2)
        .unwrap()
        .with_clock(clock2.clone());

    // First call hits 429 + 200 retry = 2 billable attempts (consumes full hourly cap of 2).
    p2.fetch_eod(&req, &resolver()).await.unwrap();
    assert_eq!(p2.quota_usage().requests_this_hour, 2);
    assert_eq!(p2.quota_usage().requests_today, 2);
    assert!(p2.fetch_eod(&req, &resolver()).await.is_err());

    // Next UTC hour (23:00Z): 1 request succeeds -> hits daily cap of 3.
    *clock2.0.lock().unwrap() = ts("2026-12-07T23:00:00Z");
    p2.fetch_eod(&req, &resolver()).await.unwrap();
    assert_eq!(p2.quota_usage().requests_today, 3);
    let err = p2.fetch_eod(&req, &resolver()).await.unwrap_err();
    assert!(err.to_string().contains("daily limit"), "{err}");

    // Next UTC day (2026-12-08T00:00:00Z): daily cap resets.
    *clock2.0.lock().unwrap() = ts("2026-12-08T00:00:00Z");
    p2.fetch_eod(&req, &resolver()).await.unwrap();
    assert_eq!(p2.quota_usage().requests_today, 1);
}

#[tokio::test(start_paused = true)]
async fn starter_quota_enforces_500_unique_symbols_per_month_and_rolls_over() {
    assert_eq!(STARTER_HOURLY_LIMIT, 50);
    assert_eq!(STARTER_DAILY_LIMIT, 1_000);
    assert_eq!(STARTER_MONTHLY_UNIQUE_SYMBOLS, 500);

    let t = ScriptedTransport::new();
    for _ in 0..505 {
        t.push(RawResponse::ok(EOD_FIXTURE));
    }
    let clock = Arc::new(SettableClock(Mutex::new(ts("2026-12-01T00:00:00Z"))));

    let mut symbols = HashMap::new();
    let mut res = StubResolver::default();
    let mut figis = Vec::with_capacity(501);
    for i in 1..=501u32 {
        let f = synthetic_figi(i);
        let sym = format!("SYM{i:03}");
        res = res.with("tiingo", &sym, f.as_str());
        symbols.insert(f.clone(), sym);
        figis.push(f);
    }

    // Use Starter defaults (50/hr, 1000/day, 500 unique symbols/month) and advance hours
    // every 50 calls so we test the real 500-symbol cap end-to-end.
    let p = Tiingo::new(
        gateway(&t),
        SecretString::new(TOKEN),
        config(TiingoEndpoint::DailyEod),
        symbols,
    )
    .unwrap()
    .with_clock(clock.clone());

    for (idx, f) in figis[..500].iter().enumerate() {
        if idx > 0 && idx % 50 == 0 {
            let hour = (idx / 50) as i64;
            let next = ts("2026-12-01T00:00:00Z")
                .checked_add(jiff::Span::new().hours(hour))
                .unwrap();
            *clock.0.lock().unwrap() = next;
        }
        let req = ProviderRequest {
            topic: DataHubTopic::MarketQuote(f.clone()),
            as_of_date: ts(CAPTURE_EOD),
            start: None,
            end: None,
        };
        p.fetch_eod(&req, &res).await.unwrap();
    }
    assert_eq!(p.quota_usage().unique_symbols_this_month, 500);

    // Advance to a fresh hour in the SAME calendar month (December).
    *clock.0.lock().unwrap() = ts("2026-12-15T12:00:00Z");
    // Re-requesting an already-seen symbol (SYM001) MUST succeed.
    let repeat_req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figis[0].clone()),
        as_of_date: ts(CAPTURE_EOD),
        start: None,
        end: None,
    };
    p.fetch_eod(&repeat_req, &res).await.unwrap();
    assert_eq!(p.quota_usage().unique_symbols_this_month, 500);

    // 501st unique symbol in December MUST fail with BudgetExhausted before transport.
    let sent_before = t.requests().len();
    let req_501 = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figis[500].clone()),
        as_of_date: ts(CAPTURE_EOD),
        start: None,
        end: None,
    };
    let err = p.fetch_eod(&req_501, &res).await.unwrap_err();
    assert!(err.to_string().contains("500"), "{err}");
    assert_eq!(t.requests().len(), sent_before, "blocked before transport");

    // Roll over into January: monthly unique-symbol set resets and SYM501 succeeds.
    *clock.0.lock().unwrap() = ts("2027-01-01T00:00:00Z");
    assert_eq!(p.quota_usage().unique_symbols_this_month, 0);
    p.fetch_eod(&req_501, &res).await.unwrap();
    assert_eq!(p.quota_usage().unique_symbols_this_month, 1);
}

#[tokio::test(start_paused = true)]
async fn entity_resolver_enforces_d1_trusted_mappings_only() {
    // 1) Pending (untrusted) mapping is rejected on both EOD and IEX.
    let pending = StubResolver::default().with_pending("tiingo", SYNTH_SYM, FIGI_PETR4);
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(EOD_FIXTURE));
    let p = connector(&t, config(TiingoEndpoint::DailyEod), CAPTURE_EOD);
    let err = p
        .fetch_eod(&req_at(CAPTURE_EOD, None, None), &pending)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("unresolved"), "{err}");

    let t2 = ScriptedTransport::new();
    t2.push(RawResponse::ok(IEX_LIVE_FIXTURE));
    let p2 = connector(
        &t2,
        config(TiingoEndpoint::IexQuote),
        "2026-12-07T15:30:10Z",
    );
    let err2 = p2
        .fetch_iex_quote(&req_at("2026-12-07T15:30:10Z", None, None), &pending)
        .await
        .unwrap_err();
    assert!(err2.to_string().contains("unresolved"), "{err2}");

    // 2) Mapping pointing to a different FIGI is rejected.
    let wrong = StubResolver::default().with("tiingo", SYNTH_SYM, FIGI_VALE3);
    let t3 = ScriptedTransport::new();
    t3.push(RawResponse::ok(EOD_FIXTURE));
    let p3 = connector(&t3, config(TiingoEndpoint::DailyEod), CAPTURE_EOD);
    assert!(p3
        .fetch_eod(&req_at(CAPTURE_EOD, None, None), &wrong)
        .await
        .is_err());

    // 3) Unregistered FIGI and non-MarketQuote topic rejected at transform_query.
    let empty_p = Tiingo::new(
        gateway(&t3),
        SecretString::new(TOKEN),
        config(TiingoEndpoint::DailyEod),
        HashMap::new(),
    )
    .unwrap();
    assert!(empty_p
        .transform_query(&req_at(CAPTURE_EOD, None, None))
        .is_err());
    let macro_req = ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new("fred.CPIAUCSL").unwrap()),
        as_of_date: ts(CAPTURE_EOD),
        start: None,
        end: None,
    };
    assert!(p3.transform_query(&macro_req).is_err());
}

#[tokio::test(start_paused = true)]
async fn data_provider_trait_serves_both_eod_and_iex_modes() {
    // DailyEod mode -> ProviderOutput::OhlcvBars.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(EOD_FIXTURE));
    let eod_provider = connector(&t, config(TiingoEndpoint::DailyEod), CAPTURE_EOD);
    let q = eod_provider
        .transform_query(&req_at(CAPTURE_EOD, None, None))
        .unwrap();
    let raw = eod_provider.extract_raw(&q).await.unwrap();
    let ProviderOutput::OhlcvBars { figi, bars } =
        eod_provider.transform_data(raw, &resolver()).unwrap()
    else {
        panic!("expected OhlcvBars");
    };
    assert_eq!(figi, synth_figi());
    assert_eq!(bars.len(), 4);

    // IexQuote mode -> ProviderOutput::Quote.
    let t2 = ScriptedTransport::new();
    t2.push(RawResponse::ok(IEX_LIVE_FIXTURE));
    let live_ts = "2026-12-07T15:30:10Z";
    let iex_provider = connector(&t2, config(TiingoEndpoint::IexQuote), live_ts);
    let q2 = iex_provider
        .transform_query(&req_at(live_ts, None, None))
        .unwrap();
    let raw2 = iex_provider.extract_raw(&q2).await.unwrap();
    let ProviderOutput::Quote(quote) = iex_provider.transform_data(raw2, &resolver()).unwrap()
    else {
        panic!("expected Quote");
    };
    assert_eq!(quote.figi, synth_figi());
    assert_eq!(quote.last, 145.50);
}

#[tokio::test(start_paused = true)]
async fn authorization_token_header_injected_and_never_leaks_in_logs_debug_or_errors() {
    const SECRET: &str = "TIINGO-LOG-CAPTURE-SECRET-98421";
    let cap = global_log_capture();

    let t = ScriptedTransport::new();
    // 429 triggers warn log, then 200 triggers debug log, then 500 triggers Status error.
    t.push(RawResponse {
        status: 429,
        retry_after: None,
        body: vec![],
    });
    t.push(RawResponse::ok(EOD_FIXTURE));
    t.push(RawResponse {
        status: 500,
        retry_after: None,
        body: vec![],
    });

    let mut symbols = HashMap::new();
    symbols.insert(synth_figi(), SYNTH_SYM.to_owned());
    let mut cfg = config(TiingoEndpoint::DailyEod);
    cfg.quota = TiingoQuotaLimits {
        max_requests_per_hour: 3,
        max_requests_per_day: 3,
        max_unique_symbols_per_month: 5,
    };
    let p = Tiingo::new(gateway(&t), SecretString::new(SECRET), cfg, symbols)
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(CAPTURE_EOD))));

    let req = req_at(CAPTURE_EOD, None, None);
    p.fetch_eod(&req, &resolver()).await.unwrap();
    let status_err = p.fetch_eod(&req, &resolver()).await.unwrap_err();
    let budget_err = p.fetch_eod(&req, &resolver()).await.unwrap_err();

    // 1) Exact `Authorization: Token <secret>` header reached transport, never URL.
    let seen = &t.requests()[0];
    assert!(!seen.url.as_str().contains(SECRET), "secret in URL");
    assert!(
        matches!(
            &seen.auth,
            Auth::Header {
                name: "Authorization",
                value,
            } if value.expose() == format!("Token {SECRET}")
        ),
        "expected Authorization: Token <secret> header"
    );

    // 2) Debug and error strings never contain the secret.
    let dbg = format!("{p:?} {seen:?} {:?}", seen.auth);
    assert!(dbg.contains("[REDACTED]") && !dbg.contains(SECRET), "{dbg}");
    for err_text in [status_err.to_string(), budget_err.to_string()] {
        assert!(
            !err_text.contains(SECRET),
            "secret leaked in error: {err_text}"
        );
    }

    // 3) Captured tracing logs recorded the real Tiingo traffic without leaking the secret.
    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("tiingo"),
        "expected tiingo log entries: {logs}"
    );
    assert!(logs.contains("429"), "expected 429 warning log: {logs}");
    assert!(
        logs.contains("http response"),
        "expected debug response log: {logs}"
    );
    assert!(
        !logs.contains(SECRET),
        "Rule S5 violation: secret leaked into tracing logs: {logs}"
    );
}

#[tokio::test]
async fn loopback_http_server_receives_exact_authorization_token_header_offline() {
    const WIRE_SECRET: &str = "TIINGO-LOOPBACK-WIRE-SECRET-5519";
    let cap = global_log_capture();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured_headers = Arc::new(Mutex::new(String::new()));
    let captured_clone = Arc::clone(&captured_headers);

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let raw_req = String::from_utf8_lossy(&buf[..n]).into_owned();
        *captured_clone.lock().unwrap() = raw_req;

        let body = IEX_LIVE_FIXTURE;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
        let _ = socket.shutdown().await;
    });

    let transport = Arc::new(ReqwestTransport::new(Duration::from_secs(5)).unwrap());
    let gw = Arc::new(HttpGateway::with_transport(
        transport,
        RateLimiter::token_bucket(100, 100.0).unwrap(),
    ));
    let mut symbols = HashMap::new();
    symbols.insert(synth_figi(), SYNTH_SYM.to_owned());
    let cfg = TiingoConfig {
        base_url: format!("http://{addr}"),
        endpoint: TiingoEndpoint::IexQuote,
        quota: TiingoQuotaLimits::default(),
    };
    let live_ts = "2026-12-07T15:30:10Z";
    let tiingo = Tiingo::new(gw, SecretString::new(WIRE_SECRET), cfg, symbols)
        .unwrap()
        .with_clock(Arc::new(FixedClock(ts(live_ts))));

    let out = tiingo
        .fetch_iex_quote(&req_at(live_ts, None, None), &resolver())
        .await
        .unwrap();
    server.await.unwrap();

    assert_eq!(out.freshness, FreshnessBadge::Live);
    assert_eq!(out.quote.last, 145.50);

    let wire = captured_headers.lock().unwrap().clone();
    assert!(wire.starts_with("GET /iex/SYNTH HTTP/1.1"), "{wire}");
    assert!(
        wire.lines().any(|line| {
            line.split_once(':').is_some_and(|(k, v)| {
                k.eq_ignore_ascii_case("authorization")
                    && v.trim() == format!("Token {WIRE_SECRET}")
            })
        }),
        "missing Authorization: Token <secret> header on wire: {wire}"
    );

    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(
        !logs.contains(WIRE_SECRET),
        "Rule S5 violation: wire secret leaked into tracing logs: {logs}"
    );
}

#[tokio::test(start_paused = true)]
async fn incremental_eod_refetch_applies_7_day_overlap_and_blocks_path_traversal_and_parse_leaks() {
    use sentinel_providers::global::tiingo::{
        incremental_start_date, INCREMENTAL_REFETCH_OVERLAP_DAYS,
    };

    assert_eq!(INCREMENTAL_REFETCH_OVERLAP_DAYS, 7);
    assert_eq!(
        incremental_start_date(date(2026, 12, 8)).unwrap(),
        date(2026, 12, 1)
    );

    // 1) Incremental refetch sends `startDate = last_stored_date - 7 days` on the wire.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(EOD_FIXTURE));
    let p = connector(&t, config(TiingoEndpoint::DailyEod), CAPTURE_EOD);
    let out = p
        .fetch_eod_incremental(
            synth_figi(),
            date(2026, 12, 8),
            Some(date(2026, 12, 10)),
            ts(CAPTURE_EOD),
            &resolver(),
        )
        .await
        .unwrap();
    assert_eq!(out.bars.len(), 4);
    let sent = &t.requests()[0];
    let qmap: HashMap<String, String> = sent.url.query_pairs().into_owned().collect();
    assert_eq!(
        qmap.get("startDate").map(String::as_str),
        Some("2026-12-01")
    );

    // 2) Path-traversal symbols (`.` / `..` / leading or trailing dot) are rejected; `BRK.B` is allowed.
    for bad in [".", "..", "A..B", ".AAPL", "AAPL."] {
        let mut syms = HashMap::new();
        syms.insert(synth_figi(), bad.to_owned());
        assert!(
            Tiingo::new(
                gateway(&t),
                SecretString::new(TOKEN),
                config(TiingoEndpoint::DailyEod),
                syms
            )
            .is_err(),
            "symbol `{bad}` should be rejected"
        );
    }
    let mut ok_syms = HashMap::new();
    ok_syms.insert(synth_figi(), "BRK.B".to_owned());
    assert!(Tiingo::new(
        gateway(&t),
        SecretString::new(TOKEN),
        config(TiingoEndpoint::DailyEod),
        ok_syms
    )
    .is_ok());

    // 3) Malformed JSON parse errors never echo body fragments (NB3 / Rule S5).
    let t_bad = ScriptedTransport::new();
    t_bad.push(RawResponse::ok(r#"{"licensed_payload_sentinel": broken}"#));
    let p_bad = connector(&t_bad, config(TiingoEndpoint::DailyEod), CAPTURE_EOD);
    let err = p_bad
        .fetch_eod(&req_at(CAPTURE_EOD, None, None), &resolver())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        !err.contains("licensed_payload_sentinel"),
        "parse error echoed payload fragment: {err}"
    );
}
