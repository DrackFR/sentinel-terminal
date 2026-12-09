//! SPEC-0026 §0.7 M1 criteria for `provider.trigger_sync` (offline: scripted transports
//! and `OhlcvSource` doubles only). Every test that constructs a `ParquetWriter` (through
//! the host) lives here, under `tests/` (W1 rule 4 erratum, issue #90).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use jiff::SignedDuration;
use sentinel_core::shp1::{ClientRole, HostEvent, ProviderHealthState};
use sentinel_core::Figi;
use sentinel_host::identity::CanonicalPassthroughResolver;
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::ProviderError;
use sentinel_storage::{AnalyticalStore, StateStore};
use serde_json::json;

fn code(err: &sentinel_core::shp1::ErrorPayload) -> &str {
    &err.code
}

async fn stored_bars(t: &TestHost, figi: &str, as_of: &str) -> Vec<sentinel_core::RawOhlcvBar> {
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let as_of_ns = i64::try_from(ts(as_of).as_nanosecond()).unwrap();
    store
        .query_raw_ohlcv_arrow(&Figi::parse(figi).unwrap(), i64::MIN, i64::MAX, as_of_ns)
        .await
        .unwrap()
        .to_ohlcv_bars()
        .unwrap()
}

// ------------------------------------------------------------------------ D1

#[tokio::test]
async fn passthrough_identity_refuses_a_typed_ticker_with_zero_requests() {
    let transport = Arc::new(ScriptedTransport::new());
    let mut setup = Setup::new("2026-03-04T12:00:00Z").transport(transport.clone());
    setup.identity = Arc::new(CanonicalPassthroughResolver);
    let t = setup.boot().await;
    t.unlock_with_key("brapi").await;
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "IDENTITY_UNVERIFIED");
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn listing_check_and_ticker_rules() {
    let transport = Arc::new(ScriptedTransport::new());
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    // (PETR4, B3) maps to FIGI_PETR4, not FIGI_OTHER.
    let err = t
        .sync(sync_req(FIGI_OTHER, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "IDENTITY_UNVERIFIED");
    // A ticker that is a FIGI or an ISIN.
    for ticker in [FIGI_PETR4, "BRPETRACNPR6"] {
        let err = t
            .sync(sync_req(FIGI_PETR4, ticker, "B3"))
            .await
            .unwrap_err();
        assert_eq!(code(&err), "INVALID_ARGUMENT", "{ticker}");
    }
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn unresolved_from_the_producer_fails_with_identity_mismatch_and_writes_nothing() {
    let source = FixedSource::new(FIGI_PETR4, vec![bar(d(2026, 3, 2))]);
    *source.fail.lock().unwrap() = Some(|| ProviderError::Unresolved {
        provider: "brapi",
        symbol: "PETR3".into(),
    });
    let t = Setup::new("2026-03-04T12:00:00Z")
        .source("brapi", source.clone())
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    match wait_job(&mut events, &job_id(&resp)).await {
        HostEvent::JobFailed { code, .. } => assert_eq!(code, "IDENTITY_MISMATCH"),
        other => panic!("{other:?}"),
    }
    assert!(t.parquet_files().is_empty());
}

// ------------------------------------------------------------------------ D3

#[tokio::test]
async fn d3_through_the_brapi_connector() {
    let transport = Arc::new(ScriptedTransport::new());
    let dates = [
        d(2026, 2, 23),
        d(2026, 2, 24),
        d(2026, 2, 25),
        d(2026, 2, 26),
        d(2026, 2, 27),
        d(2026, 3, 2),
    ];
    transport.push(brapi_body("PETR4", &dates, true));
    transport.push(brapi_body("PETR4", &dates, true));
    let mut setup = Setup::new("2026-03-03T02:59:59Z").transport(transport.clone());
    setup.config.ohlcv_sync_cooldown_ms = 0;
    let t = setup.boot().await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let HostEvent::DataReady { row_count, .. } = wait_job(&mut events, &job_id(&resp)).await else {
        panic!("first job failed")
    };
    assert_eq!(
        row_count, 5,
        "the 2026-03-02 bar is not persisted before 03:00Z"
    );
    // The vendor was asked for a window ending at L* = 2026-03-01 (brapi sizes `range`
    // from it); the request carries the key only as a bearer header.
    let first = &transport.requests()[0];
    assert!(!first.url.as_str().contains(CANARY));
    t.clock.set(ts("2026-03-03T03:00:00Z"));
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let HostEvent::DataReady { row_count, .. } = wait_job(&mut events, &job_id(&resp)).await else {
        panic!("second job failed")
    };
    assert_eq!(row_count, 1, "L* = 2026-03-02 at 03:00Z");
    let before = stored_bars(&t, FIGI_PETR4, "2026-03-03T02:59:59.999999999Z").await;
    assert!(before
        .iter()
        .all(|b| b.timestamp_ns != label_ns(d(2026, 3, 2))));
    let after = stored_bars(&t, FIGI_PETR4, "2026-03-03T03:00:00Z").await;
    assert!(after
        .iter()
        .any(|b| b.timestamp_ns == label_ns(d(2026, 3, 2))));
}

#[tokio::test]
async fn host_filter_drops_a_forming_bar_from_a_producer_without_a_guard() {
    let source = FixedSource::new(FIGI_PETR4, vec![bar(d(2026, 2, 27)), bar(d(2026, 3, 2))]);
    let t = Setup::new("2026-03-03T02:59:59Z")
        .source("brapi", source)
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let HostEvent::DataReady { row_count, .. } = wait_job(&mut events, &job_id(&resp)).await else {
        panic!()
    };
    assert_eq!(row_count, 1);
    assert_eq!(t.handle.metrics().forming_dropped, 1);
}

/// A double that steps the host clock back 1 s while it "fetches", so
/// `captured_at = requested_at − 1 s`.
struct Rewind {
    clock: sentinel_host::clock::FakeClock,
    inner: Arc<FixedSource>,
}

impl sentinel_host::ingest::source::OhlcvSource for Rewind {
    fn fetch<'a>(
        &'a self,
        request: &'a sentinel_core::ProviderRequest,
        resolver: &'a (dyn sentinel_core::EntityResolver + Sync),
    ) -> sentinel_host::identity::BoxFuture<'a, Result<sentinel_core::ProviderOutput, ProviderError>>
    {
        Box::pin(async move {
            self.clock.set(ts("2026-03-03T02:59:59Z"));
            self.inner.fetch(request, resolver).await
        })
    }
}

#[tokio::test]
async fn a_backward_clock_step_keeps_the_bound_below_captured_at() {
    let setup = Setup::new("2026-03-03T03:00:00Z");
    let clock = setup.clock.clone();
    let inner = FixedSource::new(FIGI_PETR4, vec![bar(d(2026, 2, 27)), bar(d(2026, 3, 2))]);
    let t = setup
        .source("brapi", Arc::new(Rewind { clock, inner }))
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let HostEvent::DataReady { row_count, .. } = wait_job(&mut events, &job_id(&resp)).await else {
        panic!("the write must succeed")
    };
    assert_eq!(
        row_count, 1,
        "known_at = requested_at > captured_at: dropped"
    );
    assert_eq!(t.handle.metrics().forming_dropped, 1);
}

// ------------------------------------------------------------------ stamps

async fn stamp_case(
    token: &str,
    provider: &'static str,
    ticker: &str,
    figi: &str,
    bad: sentinel_core::RawOhlcvBar,
    start: &str,
    end: &str,
) {
    let source = FixedSource::new(figi, vec![bad]);
    let t = Setup::new("2026-03-04T12:00:00Z")
        .source(provider, source.clone())
        .boot()
        .await;
    t.unlock_with_key(provider).await;
    let mut events = t.handle.events();
    let resp = t
        .sync(sync_range(
            figi,
            ticker,
            token,
            Some(start),
            Some(end),
            false,
        ))
        .await
        .unwrap();
    match wait_job(&mut events, &job_id(&resp)).await {
        HostEvent::JobFailed { code, .. } => assert_eq!(code, "PRODUCER_STAMP"),
        other => panic!("{other:?}"),
    }
    assert!(t.parquet_files().is_empty());
    // A repeat inside the cooldown is refused with no vendor call, force included.
    let calls = source.calls();
    let err = t
        .sync(sync_range(
            figi,
            ticker,
            token,
            Some(start),
            Some(end),
            true,
        ))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "PRODUCER_STAMP");
    assert_eq!(source.calls(), calls);
}

#[tokio::test]
async fn producer_stamp_and_session_checks() {
    let at_13 = bar_ns(i64::try_from(ts("2026-03-02T13:00:00Z").as_nanosecond()).unwrap());
    stamp_case(
        "B3",
        "brapi",
        "PETR4",
        FIGI_PETR4,
        at_13,
        "2026-02-23",
        "2026-03-03",
    )
    .await;
    stamp_case(
        "B3",
        "brapi",
        "PETR4",
        FIGI_PETR4,
        bar(d(2026, 3, 1)),
        "2026-02-23",
        "2026-03-03",
    )
    .await;
    stamp_case(
        "B3",
        "brapi",
        "PETR4",
        FIGI_PETR4,
        bar(d(2026, 2, 17)),
        "2026-02-09",
        "2026-03-03",
    )
    .await;
    stamp_case(
        "US",
        "tiingo",
        "AAPL",
        FIGI_OTHER,
        bar(d(2026, 1, 19)),
        "2026-01-12",
        "2026-01-23",
    )
    .await;
    stamp_case(
        "US",
        "tiingo",
        "AAPL",
        FIGI_OTHER,
        bar(d(1997, 1, 19)),
        "1997-01-13",
        "1997-01-24",
    )
    .await;
    stamp_case(
        "B3",
        "brapi",
        "PETR4",
        FIGI_PETR4,
        bar(d(1997, 1, 19)),
        "1997-01-13",
        "1997-01-24",
    )
    .await;
}

#[tokio::test]
async fn us_floor_keeps_a_pre_1998_mlk_session_and_counts_it() {
    let source = FixedSource::new(FIGI_OTHER, vec![bar(d(1997, 1, 20)), bar(d(2026, 2, 8))]);
    let t = Setup::new("2026-03-04T12:00:00Z")
        .source("tiingo", source)
        .boot()
        .await;
    t.unlock_with_key("tiingo").await;
    let mut events = t.handle.events();
    let resp = t
        .sync(sync_range(
            FIGI_OTHER,
            "AAPL",
            "US",
            Some("1997-01-13"),
            Some("1997-01-24"),
            false,
        ))
        .await
        .unwrap();
    let HostEvent::DataReady { row_count, .. } = wait_job(&mut events, &job_id(&resp)).await else {
        panic!()
    };
    assert_eq!(row_count, 1);
    assert_eq!(t.handle.metrics().calendar_unchecked, 1);
}

// --------------------------------------------------------------- price basis

#[tokio::test]
async fn reconstructed_brapi_bars_fail_with_producer_basis_and_mark_the_plan() {
    let transport = Arc::new(ScriptedTransport::new());
    let dates = [d(2026, 2, 26), d(2026, 2, 27), d(2026, 3, 2)];
    transport.push(RawResponse {
        status: 400,
        retry_after: None,
        body: b"{\"error\":true}".to_vec(),
    });
    transport.push(brapi_body("PETR4", &dates, false));
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let mut health_events = 0;
    loop {
        match events.recv().await.unwrap() {
            HostEvent::ProviderHealthChanged { detail, state, .. } => {
                assert_eq!(state, ProviderHealthState::Degraded);
                assert_eq!(detail.as_deref(), Some("plan_lacks_include_raw"));
                health_events += 1;
            }
            HostEvent::JobFailed { code, job_id, .. } if job_id == job_id_of(&resp) => {
                assert_eq!(code, "PRODUCER_BASIS");
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(t.parquet_files().is_empty());
    assert_eq!(
        transport.requests().len(),
        2,
        "includeRaw, then the refusal retry"
    );
    // No COTAHIST route in this build: the B3 route refuses with zero requests.
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "PROVIDER_PLAN_UNSUPPORTED");
    assert_eq!(transport.requests().len(), 2);
    while let Ok(event) = events.try_recv() {
        if matches!(event, HostEvent::ProviderHealthChanged { .. }) {
            health_events += 1;
        }
    }
    assert_eq!(health_events, 1, "exactly one plan_lacks_include_raw push");
    // A new brapi key clears the mark.
    t.put_key("brapi", "ANOTHER-KEY").await;
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(
        code(&err),
        "PRODUCER_BASIS",
        "the failure cooldown still applies"
    );
}

fn job_id_of(resp: &serde_json::Value) -> String {
    job_id(resp)
}

#[tokio::test]
async fn vendor_raw_brapi_bars_are_persisted() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(brapi_body("PETR4", &[d(2026, 2, 27), d(2026, 3, 2)], true));
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport)
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let HostEvent::DataReady {
        row_count,
        provider_id,
        dataset,
        ..
    } = wait_job(&mut events, &job_id(&resp)).await
    else {
        panic!()
    };
    assert_eq!(
        (row_count, provider_id.as_str(), dataset.as_str()),
        (2, "brapi", "ohlcv_daily")
    );
}

// ------------------------------------------------------- overlap, year split

#[tokio::test]
async fn overlapping_syncs_store_each_label_once() {
    let source = FixedSource::new(FIGI_PETR4, vec![bar(d(2026, 2, 26)), bar(d(2026, 2, 27))]);
    let mut setup = Setup::new("2026-03-02T12:00:00Z").source("brapi", source.clone());
    setup.config.ohlcv_sync_cooldown_ms = 0;
    let t = setup.boot().await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    wait_job(&mut events, &job_id(&resp)).await;
    *source.bars.lock().unwrap() =
        vec![bar(d(2026, 2, 26)), bar(d(2026, 2, 27)), bar(d(2026, 3, 2))];
    t.clock.set(ts("2026-03-04T12:00:00Z"));
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let HostEvent::DataReady { row_count, .. } = wait_job(&mut events, &job_id(&resp)).await else {
        panic!()
    };
    assert_eq!(row_count, 1, "only the new label");
    let bars = stored_bars(&t, FIGI_PETR4, "2026-03-05T00:00:00Z").await;
    assert_eq!(bars.len(), 3);
    assert!(bars
        .windows(2)
        .all(|w| w[0].timestamp_ns < w[1].timestamp_ns));
}

#[tokio::test]
async fn a_window_across_new_year_writes_two_partitions() {
    let source = FixedSource::new(
        FIGI_PETR4,
        vec![
            bar(d(2025, 12, 29)),
            bar(d(2025, 12, 30)),
            bar(d(2026, 1, 2)),
            bar(d(2026, 1, 5)),
        ],
    );
    let t = Setup::new("2026-03-04T12:00:00Z")
        .source("brapi", source)
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2025-12-29"),
            Some("2026-01-05"),
            false,
        ))
        .await
        .unwrap();
    let HostEvent::DataReady {
        partition_paths,
        row_count,
        ..
    } = wait_job(&mut events, &job_id(&resp)).await
    else {
        panic!()
    };
    assert_eq!(row_count, 4);
    assert_eq!(partition_paths.len(), 2, "{partition_paths:?}");
    assert_eq!(t.parquet_files().len(), 2);
    assert!(partition_paths
        .iter()
        .all(|p| !p.contains('\\') && !p.starts_with('/')));
}

// ------------------------------------------- single-flight, cooldown, freshness

#[tokio::test]
async fn eight_concurrent_calls_make_one_job_and_the_cooldown_answers_fresh() {
    // Vendor lag: the last bar is one session before S* (S* = 2026-03-03).
    let source = FixedSource::slow(
        FIGI_PETR4,
        vec![bar(d(2026, 2, 27)), bar(d(2026, 3, 2))],
        Duration::from_millis(300),
    );
    let t = Setup::new("2026-03-04T12:00:00Z")
        .source("brapi", source.clone())
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let mut calls = Vec::new();
    for _ in 0..8 {
        let h = t.handle.clone();
        calls.push(tokio::spawn(async move {
            h.call(
                ClientRole::Desktop,
                "provider.trigger_sync",
                sync_req(FIGI_PETR4, "PETR4", "B3"),
            )
            .await
            .unwrap()
        }));
    }
    let mut states = Vec::new();
    for c in calls {
        states.push(c.await.unwrap());
    }
    let accepted = states.iter().filter(|r| state(r) == "accepted").count();
    let joined = states.iter().filter(|r| state(r) == "joined").count();
    assert_eq!((accepted, joined), (1, 7));
    let id = job_id(&states[0]);
    assert!(states.iter().all(|r| job_id(r) == id));
    wait_job(&mut events, &id).await;
    assert_eq!(source.calls(), 1);
    // Inside the cooldown: Fresh with zero requests although max < S*.
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    assert_eq!(state(&resp), "fresh");
    assert_eq!(resp["job_id"], "");
    assert_eq!(source.calls(), 1);
    // force = true starts a new job.
    let resp = t
        .sync(sync_range(FIGI_PETR4, "PETR4", "B3", None, None, true))
        .await
        .unwrap();
    assert_eq!(state(&resp), "accepted");
    wait_job(&mut events, &job_id(&resp)).await;
    assert_eq!(source.calls(), 2);
}

#[tokio::test]
async fn freshness_over_a_weekend_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let source = FixedSource::new(FIGI_PETR4, vec![bar(d(2026, 3, 5)), bar(d(2026, 3, 6))]);
    let t = Setup::new("2026-03-07T12:00:00Z")
        .source("brapi", source.clone())
        .boot_in(dir)
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-05"),
            None,
            false,
        ))
        .await
        .unwrap();
    wait_job(&mut events, &job_id(&resp)).await;
    // Monday 2026-03-09T12:00Z: L* = 03-08, S* = 03-06 = max.
    t.clock.set(ts("2026-03-09T12:00:00Z"));
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-05"),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(state(&resp), "fresh");
    let TestHost { host, dir, .. } = t;
    host.teardown().await;
    drop(host);
    let _keep = path;
    let source2 = FixedSource::new(FIGI_PETR4, vec![]);
    let t = Setup::new("2026-03-09T12:00:00Z")
        .source("brapi", source2.clone())
        .boot_in(dir)
        .await;
    t.unlock().await;
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-05"),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(state(&resp), "fresh");
    assert_eq!(source2.calls(), 0);
}

#[tokio::test]
async fn backfill_is_accepted_inside_the_cooldown_and_stores_only_older_labels() {
    let source = FixedSource::new(FIGI_PETR4, vec![bar(d(2026, 3, 5)), bar(d(2026, 3, 6))]);
    let t = Setup::new("2026-03-09T12:00:00Z")
        .source("brapi", source.clone())
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-05"),
            None,
            false,
        ))
        .await
        .unwrap();
    wait_job(&mut events, &job_id(&resp)).await;
    *source.bars.lock().unwrap() = vec![bar(d(2026, 3, 2)), bar(d(2026, 3, 3)), bar(d(2026, 3, 6))];
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-02"),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(state(&resp), "accepted");
    let HostEvent::DataReady { row_count, .. } = wait_job(&mut events, &job_id(&resp)).await else {
        panic!()
    };
    assert_eq!(row_count, 2);
}

#[tokio::test]
async fn a_request_with_an_earlier_start_follows_a_running_catch_up() {
    let source = FixedSource::slow(
        FIGI_PETR4,
        vec![bar(d(2026, 3, 5)), bar(d(2026, 3, 6))],
        Duration::from_millis(300),
    );
    let t = Setup::new("2026-03-09T12:00:00Z")
        .source("brapi", source.clone())
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let first = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-05"),
            None,
            false,
        ))
        .await
        .unwrap();
    *source.bars.lock().unwrap() = vec![bar(d(2026, 3, 2)), bar(d(2026, 3, 5)), bar(d(2026, 3, 6))];
    let second = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-02"),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(state(&second), "accepted");
    assert_ne!(job_id(&first), job_id(&second));
    wait_job(&mut events, &job_id(&first)).await;
    wait_job(&mut events, &job_id(&second)).await;
    let bars = stored_bars(&t, FIGI_PETR4, "2026-03-10T00:00:00Z").await;
    assert_eq!(bars.first().unwrap().timestamp_ns, label_ns(d(2026, 3, 2)));
}

#[tokio::test]
async fn history_floor_satisfies_backfill_until_ttl_or_force() {
    let source = FixedSource::new(FIGI_PETR4, vec![bar(d(2017, 3, 1)), bar(d(2017, 3, 2))]);
    let mut setup = Setup::new("2026-03-09T12:00:00Z").source("brapi", source.clone());
    setup.config.ohlcv_force_min_interval_ms = 10_000;
    let t = setup.boot().await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let req = || {
        sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2015-01-01"),
            Some("2017-03-02"),
            false,
        )
    };
    let resp = t.sync(req()).await.unwrap();
    wait_job(&mut events, &job_id(&resp)).await;
    let bars = stored_bars(&t, FIGI_PETR4, "2026-03-10T00:00:00Z").await;
    assert_eq!(bars.first().unwrap().timestamp_ns, label_ns(d(2017, 3, 1)));
    // Below the floor: Fresh, zero requests.
    assert_eq!(state(&t.sync(req()).await.unwrap()), "fresh");
    assert_eq!(source.calls(), 1);
    // force probes again (one request).
    let forced = sync_range(
        FIGI_PETR4,
        "PETR4",
        "B3",
        Some("2015-01-01"),
        Some("2017-03-02"),
        true,
    );
    let resp = t.sync(forced).await.unwrap();
    wait_job(&mut events, &job_id(&resp)).await;
    assert_eq!(source.calls(), 2);
    // After the floor TTL: a non-forced request probes again, once.
    t.clock.advance(SignedDuration::from_hours(24 * 7 + 1));
    let resp = t.sync(req()).await.unwrap();
    assert_eq!(state(&resp), "accepted");
    wait_job(&mut events, &job_id(&resp)).await;
    assert_eq!(source.calls(), 3);
}

#[tokio::test]
async fn a_zero_bar_first_window_records_a_floor_past_end_label() {
    let source = FixedSource::new(FIGI_PETR4, vec![]);
    let mut setup = Setup::new("2026-03-04T12:00:00Z").source("brapi", source.clone());
    setup.config.ohlcv_sync_cooldown_ms = 0;
    let t = setup.boot().await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    let HostEvent::DataReady {
        row_count,
        partition_paths,
        ..
    } = wait_job(&mut events, &job_id(&resp)).await
    else {
        panic!()
    };
    assert_eq!((row_count, partition_paths.len()), (0, 0));
    assert_eq!(
        state(&t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap()),
        "fresh"
    );
    assert_eq!(source.calls(), 1);
    // The next session moves L*: exactly one more probe.
    t.clock.set(ts("2026-03-05T12:00:00Z"));
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    wait_job(&mut events, &job_id(&resp)).await;
    assert_eq!(source.calls(), 2);
}

#[tokio::test]
async fn force_with_an_empty_need_is_fresh_and_force_bounds_apply() {
    let source = FixedSource::new(FIGI_PETR4, vec![bar(d(2026, 3, 6))]);
    let t = Setup::new("2026-03-09T12:00:00Z")
        .source("brapi", source.clone())
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-06"),
            None,
            true,
        ))
        .await
        .unwrap();
    wait_job(&mut events, &job_id(&resp)).await;
    t.clock.advance(SignedDuration::from_secs(61));
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-06"),
            None,
            true,
        ))
        .await
        .unwrap();
    assert_eq!(state(&resp), "fresh");
    assert_eq!(source.calls(), 1);
    let err = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-06"),
            None,
            true,
        ))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "FORCE_TOO_SOON");
}

// ------------------------------------------- routing, credentials, opt-in

#[tokio::test]
async fn routing_and_credentials() {
    let transport = Arc::new(ScriptedTransport::new());
    let t = Setup::new("2026-03-04T12:00:00Z")
        .transport(transport.clone())
        .boot()
        .await;
    let mut events = t.handle.events();
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "VAULT_LOCKED");
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "VAULT_LOCKED");
    let mut health = 0;
    while let Ok(event) = events.try_recv() {
        if let HostEvent::ProviderHealthChanged { state, .. } = event {
            assert_eq!(state, ProviderHealthState::VaultLocked);
            health += 1;
        }
    }
    assert_eq!(health, 1, "one push per transition, no retry loop");
    t.unlock().await;
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "MISSING_CREDENTIAL");
    let err = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "XLON"))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "NO_ROUTE");
    let err = t
        .sync(json!({"dataset": "ohlcv_intraday", "figi": FIGI_PETR4, "ticker": "PETR4", "exchange": "B3", "start": null, "end": null, "force": false}))
        .await
        .unwrap_err();
    assert_eq!(code(&err), "INVALID_ARGUMENT");
    for provider in ["brapi", "kalshi"] {
        let err = t
            .handle
            .call(
                ClientRole::Desktop,
                "provider.set_enabled",
                json!({"provider_id": provider, "enabled": true}),
            )
            .await
            .unwrap_err();
        assert_eq!(code(&err), "INVALID_ARGUMENT", "{provider}");
    }
    t.handle
        .call(
            ClientRole::Desktop,
            "provider.set_enabled",
            json!({"provider_id": "b3_cotahist", "enabled": true}),
        )
        .await
        .unwrap();
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn kalshi_opt_in_rows_are_ignored_and_counted_at_boot() {
    let dir = tempfile::tempdir().unwrap();
    {
        let state = StateStore::open(&storage(dir.path())).await.unwrap();
        let kalshi = sentinel_core::ProviderId::new("kalshi").unwrap();
        state
            .put_provider_entitlement(&kalshi, "fetch_opt_in", true)
            .await
            .unwrap();
    }
    let t = Setup::new("2026-03-04T12:00:00Z").boot_in(dir).await;
    assert_eq!(t.handle.metrics().opt_in_rows_ignored, 1);
}

// ------------------------------------------------------- bookkeeping, restart

#[tokio::test]
async fn bookkeeping_restart_sweep_and_second_host_lock() {
    let dir = tempfile::tempdir().unwrap();
    {
        let state = StateStore::open(&storage(dir.path())).await.unwrap();
        state
            .put_ingestion_job(sentinel_storage::state::IngestionJob {
                job_id: "0".repeat(32),
                provider_id: sentinel_core::ProviderId::new("brapi").unwrap(),
                status: "running".into(),
                updated_at: ts("2026-03-01T00:00:00Z"),
            })
            .await
            .unwrap();
    }
    let source = FixedSource::new(FIGI_PETR4, vec![bar(d(2026, 3, 2))]);
    let t = Setup::new("2026-03-04T12:00:00Z")
        .source("brapi", source)
        .boot_in(dir)
        .await;
    // A second host on the same data root is refused (exit 3).
    let second = sentinel_host::HostRuntimeBuilder::new(storage(t.dir.path()), Default::default())
        .build()
        .await;
    assert!(matches!(
        second,
        Err(sentinel_host::error::HostError::AlreadyRunning)
    ));
    let state = StateStore::open(&storage(t.dir.path())).await.unwrap();
    let swept = state.ingestion_job(&"0".repeat(32)).await.unwrap().unwrap();
    assert_eq!(swept.status, "failed:HOST_RESTARTED");
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    wait_job(&mut events, &job_id(&resp)).await;
    let row = state.ingestion_job(&job_id(&resp)).await.unwrap().unwrap();
    assert_eq!(row.status, "completed");
}

#[tokio::test]
async fn shutdown_fails_an_in_flight_job_and_leaves_no_partial_file() {
    let source = FixedSource::slow(FIGI_PETR4, vec![bar(d(2026, 3, 2))], Duration::from_secs(5));
    let t = Setup::new("2026-03-04T12:00:00Z")
        .source("brapi", source)
        .boot()
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    t.host.teardown().await;
    match wait_job(&mut events, &job_id(&resp)).await {
        HostEvent::JobFailed { code, .. } => assert_eq!(code, "HOST_SHUTTING_DOWN"),
        other => panic!("{other:?}"),
    }
    assert!(t
        .parquet_files()
        .iter()
        .all(|p| p.extension().is_some_and(|e| e == "parquet")));
}

// ------------------------------------------- v0.1 command integration (G, DES, KEYS)
//
// The backend path the `G` chart and the `DES` price card use: the desktop sends
// `provider.trigger_sync`, the host fetches through the brapi connector and persists, and
// the widget re-reads with the same `query_raw_ohlcv_arrow` call `fetch_ohlcv_arrow` makes.
// A restart then answers `fresh` from disk with no vendor request (SPEC-0026 §0.9).

/// Syncs PETR4 through the scripted brapi connector, reads the bars back and restarts the
/// host on the same data root. Returns the stored bars and the restart's sync state.
async fn daily_bars_round_trip() -> (Vec<sentinel_core::RawOhlcvBar>, String, usize) {
    let dates = [d(2026, 3, 4), d(2026, 3, 5), d(2026, 3, 6)];
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(brapi_body("PETR4", &dates, true));
    let dir = tempfile::tempdir().unwrap();
    let t = Setup::new("2026-03-07T12:00:00Z")
        .transport(transport.clone())
        .boot_in(dir)
        .await;
    t.unlock_with_key("brapi").await;
    let mut events = t.handle.events();
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-04"),
            None,
            false,
        ))
        .await
        .unwrap();
    let HostEvent::DataReady { row_count, .. } = wait_job(&mut events, &job_id(&resp)).await else {
        panic!("the sync did not complete")
    };
    assert_eq!(row_count, 3);
    let bars = stored_bars(&t, FIGI_PETR4, "2026-03-07T12:00:00Z").await;
    let sent = transport.requests().len();
    let TestHost { host, dir, .. } = t;
    host.teardown().await;
    drop(host);
    let restarted = Arc::new(ScriptedTransport::new());
    let t = Setup::new("2026-03-07T13:00:00Z")
        .transport(restarted.clone())
        .boot_in(dir)
        .await;
    t.unlock().await;
    let resp = t
        .sync(sync_range(
            FIGI_PETR4,
            "PETR4",
            "B3",
            Some("2026-03-04"),
            None,
            false,
        ))
        .await
        .unwrap();
    assert!(sent > 0);
    (bars, state(&resp), restarted.requests().len())
}

#[tokio::test]
async fn cmd_g_daily_bars_sync_read_back_and_stay_fresh_after_restart() {
    let (bars, after_restart, requests) = daily_bars_round_trip().await;
    let labels: Vec<i64> = bars.iter().map(|b| b.timestamp_ns).collect();
    assert_eq!(
        labels,
        vec![
            label_ns(d(2026, 3, 4)),
            label_ns(d(2026, 3, 5)),
            label_ns(d(2026, 3, 6))
        ]
    );
    assert_eq!((after_restart.as_str(), requests), ("fresh", 0));
}

#[tokio::test]
async fn cmd_des_last_close_comes_from_the_synced_daily_bars() {
    let (bars, _, _) = daily_bars_round_trip().await;
    let last = bars.last().unwrap();
    assert_eq!(last.timestamp_ns, label_ns(d(2026, 3, 6)));
    assert!((last.close - 30.5).abs() < f64::EPSILON);
}

#[tokio::test]
async fn cmd_keys_unlock_and_key_entry_clear_the_credential_refusal() {
    let t = Setup::new("2026-03-07T12:00:00Z").boot().await;
    let locked = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&locked), "VAULT_LOCKED");
    t.unlock().await;
    let missing = t
        .sync(sync_req(FIGI_PETR4, "PETR4", "B3"))
        .await
        .unwrap_err();
    assert_eq!(code(&missing), "MISSING_CREDENTIAL");
    t.put_key("brapi", CANARY).await;
    let meta = t
        .handle
        .call(ClientRole::Desktop, "vault.list_metadata", json!({}))
        .await
        .unwrap()
        .to_string();
    assert!(meta.contains("brapi") && meta.contains("api_key"), "{meta}");
    assert!(!meta.contains(CANARY), "{meta}");
    // The credential step now passes: the request reaches the vendor (scripted, empty).
    let next = t.sync(sync_req(FIGI_PETR4, "PETR4", "B3")).await;
    if let Err(err) = &next {
        assert!(
            !matches!(code(err), "VAULT_LOCKED" | "MISSING_CREDENTIAL"),
            "{}",
            code(err)
        );
    }
}
