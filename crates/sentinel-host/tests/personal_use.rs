//! Personal-use sources in the host (owner decision 2026-12-09): the Yahoo route is off by
//! default, BYOK providers keep priority, and with the setting on a ticker works without
//! a brapi / Tiingo key. Synthetic Yahoo payloads only (never real captures).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::*;
use jiff::civil::Date;
use sentinel_core::shp1::{ClientRole, HostEvent};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_storage::AnalyticalStore;
use serde_json::json;

fn code(err: &sentinel_core::shp1::ErrorPayload) -> &str {
    &err.code
}

/// A synthetic Yahoo daily chart: one row per `(date, split-adjusted close)` at 13:00Z,
/// a `split` event (numerator, denominator) at 13:00Z of its date.
fn yahoo_body(
    symbol: &str,
    gmtoffset: i64,
    rows: &[(Date, f64)],
    split: Option<(Date, f64, f64)>,
) -> RawResponse {
    let epoch = |date: Date| {
        date.to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second()
            + 13 * 3_600
    };
    let timestamps: Vec<i64> = rows.iter().map(|(d, _)| epoch(*d)).collect();
    let closes: Vec<f64> = rows.iter().map(|(_, c)| *c).collect();
    let opens: Vec<f64> = closes.iter().map(|c| c - 0.5).collect();
    let highs: Vec<f64> = closes.iter().map(|c| c + 1.0).collect();
    let lows: Vec<f64> = closes.iter().map(|c| c - 1.0).collect();
    let volumes: Vec<f64> = rows.iter().map(|_| 2_000.0).collect();
    let mut events = json!({});
    if let Some((date, num, den)) = split {
        let at = epoch(date);
        events = json!({ "splits": { at.to_string(): {
            "date": at, "numerator": num, "denominator": den, "splitRatio": format!("{num}:{den}")
        } } });
    }
    let body = json!({ "chart": { "result": [{
        "meta": { "currency": "BRL", "symbol": symbol, "gmtoffset": gmtoffset,
                  "exchangeTimezoneName": "America/Sao_Paulo", "instrumentType": "EQUITY" },
        "timestamp": timestamps,
        "events": events,
        "indicators": {
            "quote": [{ "open": opens, "high": highs, "low": lows, "close": closes, "volume": volumes }],
            "adjclose": [{ "adjclose": closes }]
        }
    }], "error": null } });
    RawResponse::ok(serde_json::to_vec(&body).unwrap())
}

async fn closes(t: &TestHost, figi: &str) -> Vec<(i64, f64, f64)> {
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let as_of_ns = i64::try_from(ts("2026-03-04T12:00:00Z").as_nanosecond()).unwrap();
    store
        .query_raw_ohlcv_arrow(
            &sentinel_core::Figi::parse(figi).unwrap(),
            i64::MIN,
            i64::MAX,
            as_of_ns,
        )
        .await
        .unwrap()
        .to_ohlcv_bars()
        .unwrap()
        .into_iter()
        .map(|b| (b.timestamp_ns, b.close, b.volume))
        .collect()
}

fn ready_provider(event: &HostEvent) -> &str {
    match event {
        HostEvent::DataReady { provider_id, .. } => provider_id.as_str(),
        HostEvent::JobFailed { code, .. } => panic!("job failed: {code}"),
        other => panic!("unexpected event {other:?}"),
    }
}

#[tokio::test]
async fn personal_use_is_off_by_default_and_never_calls_yahoo() {
    let transport = Arc::new(ScriptedTransport::new());
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot()
        .await;
    t.unlock().await;
    // No brapi key and the setting off: the brapi refusal, never a Yahoo fallback.
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "MISSING_CREDENTIAL");
    let err = t
        .sync(sync_req(FIGI_OTHER, "AAPL", "US"))
        .await
        .unwrap_err();
    assert_ne!(code(&err), "", "US without a Tiingo key is refused");
    assert!(
        transport.requests().is_empty(),
        "zero network calls while personal use is off"
    );
}

#[tokio::test]
async fn personal_use_on_routes_b3_to_yahoo_without_a_key_and_stores_raw_prices() {
    let transport = Arc::new(ScriptedTransport::new());
    // 2:1 split effective 2026-03-02: Yahoo reports the earlier closes halved.
    transport.push(yahoo_body(
        "PETR4.SA",
        -10_800,
        &[
            (d(2026, 2, 26), 20.0),
            (d(2026, 2, 27), 20.5),
            (d(2026, 3, 2), 21.0),
            (d(2026, 3, 3), 21.5),
        ],
        Some((d(2026, 3, 2), 2.0, 1.0)),
    ));
    let mut setup = Setup::new("2026-03-04T12:00:00Z").transport(transport.clone());
    setup.config.personal_use_sources_enabled = true;
    let t = setup.boot().await;
    // The vault is unlocked and holds no brapi key: Yahoo needs none. (A locked vault
    // never falls through: see `locked_vault_with_a_stored_key_never_falls_back_to_yahoo`.)
    t.unlock().await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let event = wait_job(&mut events, &job_id(&resp)).await;
    assert_eq!(ready_provider(&event), "yahoo");
    let urls: Vec<String> = transport
        .requests()
        .iter()
        .map(|r| r.url.as_str().to_owned())
        .collect();
    assert_eq!(urls.len(), 1, "{urls:?}");
    assert!(urls[0].contains("/v8/finance/chart/PETR4.SA?"), "{urls:?}");
    assert!(urls[0].contains("events=div%2Csplits"), "{urls:?}");
    let stored = closes(&t, FIGI_PETR4).await;
    let close_by_date: Vec<(i64, f64, f64)> = stored;
    let want = [
        (label_ns(d(2026, 2, 26)), 40.0, 1_000.0),
        (label_ns(d(2026, 2, 27)), 41.0, 1_000.0),
        (label_ns(d(2026, 3, 2)), 21.0, 2_000.0),
        (label_ns(d(2026, 3, 3)), 21.5, 2_000.0),
    ];
    assert_eq!(close_by_date.len(), want.len(), "{close_by_date:?}");
    for (got, want) in close_by_date.iter().zip(want.iter()) {
        assert_eq!(got.0, want.0);
        assert!((got.1 - want.1).abs() < 1e-9, "{got:?} vs {want:?}");
        assert!((got.2 - want.2).abs() < 1e-9, "{got:?} vs {want:?}");
    }
}

#[tokio::test]
async fn personal_use_on_maps_a_us_ticker_to_its_yahoo_symbol() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(yahoo_body(
        "AAPL",
        -18_000,
        &[(d(2026, 3, 2), 230.0), (d(2026, 3, 3), 231.0)],
        None,
    ));
    let mut setup = Setup::new("2026-03-04T12:00:00Z").transport(transport.clone());
    setup.config.personal_use_sources_enabled = true;
    let t = setup.boot().await;
    t.unlock().await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_OTHER, "AAPL", "US")).await.unwrap();
    let event = wait_job(&mut events, &job_id(&resp)).await;
    assert_eq!(ready_provider(&event), "yahoo");
    let urls: Vec<String> = transport
        .requests()
        .iter()
        .map(|r| r.url.as_str().to_owned())
        .collect();
    assert!(urls[0].contains("/v8/finance/chart/AAPL?"), "{urls:?}");
}

#[tokio::test]
async fn byok_keeps_priority_when_personal_use_is_on() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(brapi_body("PETR4", &[d(2026, 2, 27), d(2026, 3, 2)], true));
    let mut setup = Setup::new("2026-03-04T12:00:00Z").transport(transport.clone());
    setup.config.personal_use_sources_enabled = true;
    let t = setup.boot().await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let event = wait_job(&mut events, &job_id(&resp)).await;
    assert_eq!(ready_provider(&event), "brapi");
    assert!(transport
        .requests()
        .iter()
        .all(|r| !r.url.as_str().contains("yahoo")));
}

#[tokio::test]
async fn locked_vault_with_a_stored_key_never_falls_back_to_yahoo() {
    let transport = Arc::new(ScriptedTransport::new());
    let mut setup = Setup::new("2026-03-04T12:00:00Z").transport(transport.clone());
    setup.config.personal_use_sources_enabled = true;
    let t = setup.boot().await;
    // A brapi key is stored, then the vault is locked again (as at a fresh start).
    t.unlock_with_key("brapi").await;
    t.handle
        .call(ClientRole::Desktop, "vault.lock", json!({}))
        .await
        .unwrap();
    // Whether a key exists is unknown while locked: refuse rather than let a Yahoo
    // backfill shadow brapi for good (storage keeps the first bar captured per date).
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "VAULT_LOCKED");
    assert!(
        transport.requests().is_empty(),
        "zero Yahoo calls while the vault is locked: {:?}",
        transport
            .requests()
            .iter()
            .map(|r| r.url.as_str().to_owned())
            .collect::<Vec<_>>()
    );
}
