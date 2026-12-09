#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::date;
use jiff::Timestamp;
use sentinel_core::{DataHubTopic, DataProvider, ProviderOutput, ProviderRequest, SeriesId};
use sonic_rs::JsonContainerTrait;

use super::*;
use crate::http::{Auth, HttpGateway, RawResponse, RequestBudget, RetryPolicy, ScriptedTransport};
use crate::macro_us::common::meta::UsDiagnostics;
use crate::macro_us::common::release::{NoReleases, ReleaseEvent, StaticReleases, BLS_EMPSIT};
use crate::official::clock::FixedClock;
use crate::policy::limits::{windows_for, CredentialState};
use crate::policy::policy;
use crate::rate_limit::RateLimiter;

const FIXTURE_OBJECT: &[u8] = include_bytes!("../fixtures/bls/success_object.json");
const FIXTURE_ARRAY: &[u8] = include_bytes!("../fixtures/bls/success_array.json");
const FIXTURE_EMPTY: &[u8] = include_bytes!("../fixtures/bls/empty.json");
const FIXTURE_REV1: &[u8] = include_bytes!("../fixtures/bls/revision_v1.json");
const FIXTURE_REV2: &[u8] = include_bytes!("../fixtures/bls/revision_v2.json");
const FIXTURE_ERROR: &[u8] = include_bytes!("../fixtures/bls/error_not_processed.json");

fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn sid(s: &str) -> SeriesId {
    SeriesId::new(s).unwrap()
}

fn fast_gateway(transport: Arc<ScriptedTransport>) -> Arc<HttpGateway> {
    let limiter = RateLimiter::token_bucket(10_000, 10_000.0).unwrap();
    let retry = RetryPolicy {
        backoff_base: Duration::from_millis(1),
        ..RetryPolicy::default()
    };
    Arc::new(
        HttpGateway::with_transport(transport, limiter)
            .with_retry_policy(retry)
            .with_rng_seed(7),
    )
}

fn make_empty_body(series_ids: &[String]) -> Vec<u8> {
    let items: Vec<String> = series_ids
        .iter()
        .map(|s| format!(r#"{{"seriesID":"{s}","data":[]}}"#))
        .collect();
    format!(
        r#"{{"status":"REQUEST_SUCCEEDED","message":[],"Results":{{"series":[{}]}}}}"#,
        items.join(",")
    )
    .into_bytes()
}

#[tokio::test]
async fn bls_plan_vectors() {
    let sixty: Vec<String> = (0..60).map(|i| format!("CUUR0000S{i:02}")).collect();

    let reg = bls_plan(&sixty, 1990, 2026, &REGISTERED);
    assert_eq!(reg.len(), 4);
    assert_eq!(
        (reg[0].start_year, reg[0].end_year, reg[0].series.len()),
        (1990, 2009, 50)
    );
    assert_eq!(
        (reg[1].start_year, reg[1].end_year, reg[1].series.len()),
        (1990, 2009, 10)
    );
    assert_eq!(
        (reg[2].start_year, reg[2].end_year, reg[2].series.len()),
        (2010, 2026, 50)
    );
    assert_eq!(
        (reg[3].start_year, reg[3].end_year, reg[3].series.len()),
        (2010, 2026, 10)
    );

    let keyless = bls_plan(&sixty, 1990, 2026, &KEYLESS);
    assert_eq!(keyless.len(), 12);
    let expected_windows = [(1990, 1999), (2000, 2009), (2010, 2019), (2020, 2026)];
    let expected_chunks = [25, 25, 10];
    for (idx, call) in keyless.iter().enumerate() {
        let (ws, we) = expected_windows[idx / 3];
        let cl = expected_chunks[idx % 3];
        assert_eq!(
            (call.start_year, call.end_year, call.series.len()),
            (ws, we, cl)
        );
    }

    // Verify Bls::fetch_many plans exactly those 12 keyless calls.
    let transport = Arc::new(ScriptedTransport::new());
    for call in &keyless {
        transport.push(RawResponse {
            status: 200,
            retry_after: None,
            body: make_empty_body(&call.series),
        });
    }
    let bls = Bls::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let ids: Vec<SeriesId> = sixty.iter().map(|s| sid(&format!("bls:{s}"))).collect();
    let out = bls
        .fetch_many(
            &ids,
            Some(date(1990, 1, 1)),
            Some(date(2026, 12, 31)),
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(transport.requests().len(), 12);
    assert_eq!(out.meta.len(), 60);
}

#[tokio::test]
async fn bls_budget_refuses_whole_plan() {
    let transport = Arc::new(ScriptedTransport::new());
    let bls = Bls::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    // Consume 14 of 25 calls, leaving 11.
    for _ in 0..14 {
        bls.budget.charge().unwrap();
    }
    assert_eq!(bls.budget.remaining(), 11);

    let sixty: Vec<SeriesId> = (0..60)
        .map(|i| sid(&format!("bls:CUUR0000S{i:02}")))
        .collect();
    let err = bls
        .fetch_many(
            &sixty,
            Some(date(1990, 1, 1)),
            Some(date(2026, 12, 31)),
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::BudgetExhausted(_)), "{err:?}");
    assert_eq!(transport.requests().len(), 0);
}

#[tokio::test]
async fn bls_request_shape() {
    let transport = Arc::new(ScriptedTransport::new());
    // Scripted 503 then 200 proves with_idempotent(true).
    transport.push(RawResponse {
        status: 503,
        retry_after: None,
        body: Vec::new(),
    });
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_OBJECT.to_vec(),
    });
    let bls = Bls::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let out = bls
        .fetch_many(
            &[sid("bls:CUUR0000SA0")],
            Some(date(2025, 1, 1)),
            Some(date(2026, 12, 31)),
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(out.observations.len(), 2);

    let reqs = transport.requests();
    assert_eq!(reqs.len(), 2, "503 then 200 must retry idempotent POST");
    let r = &reqs[0];
    assert_eq!(r.method, "POST");
    assert_eq!(r.url.path(), "/publicAPI/v1/timeseries/data/");
    assert!(r.url.query().is_none());
    assert!(matches!(r.auth, Auth::None));
    let body = r.body.as_ref().expect("POST body present");
    let val: sonic_rs::Value = sonic_rs::from_slice(body).unwrap();
    let obj = val.as_object().unwrap();
    let keys: BTreeSet<&str> = obj.iter().map(|(k, _)| k).collect();
    let expected: BTreeSet<&str> = ["seriesid", "startyear", "endyear"].into_iter().collect();
    assert_eq!(keys, expected);
    for forbidden in [
        "registrationkey",
        "catalog",
        "annualaverage",
        "calculations",
        "aspects",
    ] {
        assert!(!keys.contains(forbidden), "unexpected member {forbidden}");
    }
}

#[tokio::test]
async fn bls_aavg_unsupported() {
    let transport = Arc::new(ScriptedTransport::new());
    let bls = Bls::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let err1 = bls
        .fetch_many(
            &[sid("bls:CUUR0000SA0/AAVG")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err1, ProviderError::Unsupported(_)));
    let err2 = bls
        .fetch_many(
            &[sid("bls:CUUR0000SA0"), sid("bls:CUUR0000SA0/AAVG")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err2, ProviderError::Unsupported(_)));
    assert_eq!(transport.requests().len(), 0);
}

#[tokio::test(start_paused = true)]
async fn bls_limits_rows_do_not_space_calls() {
    let manifest = parse_manifest(PROVIDER_TOML).unwrap();
    let pol = policy().unwrap();
    let row = pol.row("bls").expect("bls row in policy/providers.toml");
    let windows = windows_for(row, CredentialState::None).unwrap();
    assert!(!windows.is_empty());
    let limiter = RateLimiter::from_profile_with_windows(&manifest.rate_limit, &windows).unwrap();

    let sixty: Vec<String> = (0..60).map(|i| format!("CUUR0000S{i:02}")).collect();
    let plan = bls_plan(&sixty, 1990, 2026, &KEYLESS);
    assert_eq!(plan.len(), 12);

    let transport = Arc::new(ScriptedTransport::new());
    for call in &plan {
        transport.push(RawResponse {
            status: 200,
            retry_after: None,
            body: make_empty_body(&call.series),
        });
    }
    let gateway = Arc::new(HttpGateway::with_transport(transport.clone(), limiter));
    let bls = Bls::new(
        gateway,
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let ids: Vec<SeriesId> = sixty.iter().map(|s| sid(&format!("bls:{s}"))).collect();

    let t0 = tokio::time::Instant::now();
    bls.fetch_many(
        &ids,
        Some(date(1990, 1, 1)),
        Some(date(2026, 12, 31)),
        ts("2026-12-08T12:00:00Z"),
    )
    .await
    .unwrap();
    let elapsed = t0.elapsed();
    assert_eq!(transport.requests().len(), 12);
    assert!(
        elapsed <= Duration::from_secs(3),
        "12 keyless calls took {elapsed:?} > 3s"
    );
}

#[test]
fn bls_periods() {
    let key = BlsKey {
        series_id: "CUUR0000SA0".into(),
        annual_average: false,
    };
    let mut d = UsDiagnostics::default();
    let rows = parse_response(FIXTURE_ARRAY, std::slice::from_ref(&key), &mut d).unwrap();
    let dates: Vec<Date> = rows.iter().map(|(_, r)| r.observation_date).collect();
    assert_eq!(
        dates,
        vec![date(2026, 7, 1), date(2025, 7, 1), date(2025, 1, 1)]
    );
    // M13 was dropped and counted in non_fatal_messages.
    assert_eq!(d.non_fatal_messages, 1);

    // Also test M01, Q05, S03, and invalid M14.
    let extra = br#"{
      "status":"REQUEST_SUCCEEDED",
      "Results":{"series":[{"seriesID":"CUUR0000SA0","data":[
        {"year":"2026","period":"M01","value":"1.0","footnotes":[{}]},
        {"year":"2025","period":"Q05","value":"2.0","footnotes":[{}]},
        {"year":"2025","period":"S03","value":"3.0","footnotes":[{}]}
      ]}]}
    }"#;
    let mut d2 = UsDiagnostics::default();
    let rows2 = parse_response(extra, std::slice::from_ref(&key), &mut d2).unwrap();
    assert_eq!(rows2.len(), 1);
    assert_eq!(rows2[0].1.observation_date, date(2026, 1, 1));
    assert_eq!(d2.non_fatal_messages, 2);

    let bad = br#"{
      "status":"REQUEST_SUCCEEDED",
      "Results":{"series":[{"seriesID":"CUUR0000SA0","data":[
        {"year":"2026","period":"M14","value":"1.0","footnotes":[{}]}
      ]}]}
    }"#;
    let mut d3 = UsDiagnostics::default();
    assert!(matches!(
        parse_response(bad, &[key], &mut d3),
        Err(ProviderError::Parse {
            provider: "bls",
            ..
        })
    ));
}

#[test]
fn bls_values_and_flags() {
    let key = BlsKey {
        series_id: "CUUR0000SA0".into(),
        annual_average: false,
    };
    let mut d = UsDiagnostics::default();
    let rows = parse_response(FIXTURE_OBJECT, std::slice::from_ref(&key), &mut d).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].1.value, Some(315.20));
    assert!(rows[0].1.is_preliminary);
    assert_eq!(rows[1].1.value, Some(314.80));
    assert!(!rows[1].1.is_preliminary);
    assert_eq!(rows[2].1.value, None);
    assert!(!rows[2].1.is_preliminary);
    assert_eq!(d.missing.get("-"), Some(&1));

    // Empty fixture succeeds with 0 rows.
    let mut d_empty = UsDiagnostics::default();
    assert!(
        parse_response(FIXTURE_EMPTY, std::slice::from_ref(&key), &mut d_empty)
            .unwrap()
            .is_empty()
    );

    // Array Results parses.
    let mut d_arr = UsDiagnostics::default();
    assert_eq!(
        parse_response(FIXTURE_ARRAY, std::slice::from_ref(&key), &mut d_arr)
            .unwrap()
            .len(),
        3
    );

    // Commas and non-numeric strings fail closed.
    for bad_val in ["1,2", "abc"] {
        let payload = format!(
            r#"{{"status":"REQUEST_SUCCEEDED","Results":{{"series":[{{"seriesID":"CUUR0000SA0","data":[{{"year":"2026","period":"M01","value":"{bad_val}","footnotes":[{{}}]}}]}}]}}}}"#
        );
        let mut d_bad = UsDiagnostics::default();
        assert!(matches!(
            parse_response(payload.as_bytes(), std::slice::from_ref(&key), &mut d_bad),
            Err(ProviderError::Parse {
                provider: "bls",
                ..
            })
        ));
    }

    // REQUEST_NOT_PROCESSED carries status only, never body bytes.
    let mut d_err = UsDiagnostics::default();
    let err = parse_response(FIXTURE_ERROR, &[key], &mut d_err).unwrap_err();
    assert!(matches!(
        err,
        ProviderError::Parse {
            provider: "bls",
            ..
        }
    ));
    let msg = err.to_string();
    assert!(msg.contains("REQUEST_NOT_PROCESSED"));
    assert!(!msg.contains("SENTINEL_BODY_TOKEN_NEVER_ECHO"));
}

struct NoopResolver;
impl sentinel_core::EntityResolver for NoopResolver {
    fn resolve_vendor_ticker(
        &self,
        _: &sentinel_core::ProviderId,
        _: &str,
    ) -> Result<Option<sentinel_core::VendorTickerMapping>, sentinel_core::CoreError> {
        Ok(None)
    }
    fn entity_by_lei(
        &self,
        _: &sentinel_core::Lei,
    ) -> Result<Option<sentinel_core::EntityNode>, sentinel_core::CoreError> {
        Ok(None)
    }
    fn instrument(
        &self,
        _: &sentinel_core::Figi,
    ) -> Result<Option<sentinel_core::InstrumentNode>, sentinel_core::CoreError> {
        Ok(None)
    }
}

#[tokio::test]
async fn bls_tet_data_provider_and_revisions() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_REV1.to_vec(),
    });
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_REV2.to_vec(),
    });
    let rel1 = ts("2026-02-06T13:30:00Z");
    let rel2 = ts("2026-03-06T13:30:00Z");
    let releases = Arc::new(StaticReleases(vec![
        ReleaseEvent {
            program: BLS_EMPSIT,
            released_at: rel1,
            reference: None,
            label: None,
        },
        ReleaseEvent {
            program: BLS_EMPSIT,
            released_at: rel2,
            reference: None,
            label: None,
        },
    ]));
    let bls = Bls::new(
        fast_gateway(Arc::clone(&transport)),
        releases,
        Arc::new(FixedClock(ts("2026-02-06T14:00:00Z"))),
    )
    .unwrap();
    let req = ProviderRequest {
        topic: DataHubTopic::MacroPit(sid("bls:CES0000000001")),
        as_of_date: ts("2026-02-06T14:00:00Z"),
        start: Some(date(2026, 1, 1)),
        end: Some(date(2026, 1, 31)),
    };
    let q = bls.transform_query(&req).unwrap();
    let raw = bls.extract_raw(&q).await.unwrap();
    let ProviderOutput::MacroObservations(obs) = bls.transform_data(raw, &NoopResolver).unwrap()
    else {
        panic!("expected MacroObservations");
    };
    assert_eq!(obs.len(), 1);
    assert!(obs[0].is_preliminary);
    assert_eq!(obs[0].known_at, rel1);
    assert_eq!(obs[0].value, 159_000.0);
}
