#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::civil::date;
use jiff::{SignedDuration, Timestamp};
use sentinel_core::SeriesId;

use super::*;
use crate::http::{HttpGateway, RawResponse, RetryPolicy, ScriptedTransport, SecretString};
use crate::macro_us::common::ids::{BeaDataset, BeaFrequency, BeaKey};
use crate::macro_us::common::meta::UsDiagnostics;
use crate::macro_us::common::release::NoReleases;
use crate::official::clock::{Clock, FixedClock};
use crate::rate_limit::RateLimiter;

pub const TEST_BEA_KEY: &str = "00000000-1111-2222-3333-444444444444";

const FIXTURE_SUCCESS: &[u8] = include_bytes!("../fixtures/bea/success.json");
const FIXTURE_EMPTY: &[u8] = include_bytes!("../fixtures/bea/empty.json");
const FIXTURE_REV1: &[u8] = include_bytes!("../fixtures/bea/revision_v1.json");
const FIXTURE_REV2: &[u8] = include_bytes!("../fixtures/bea/revision_v2.json");
const FIXTURE_ERR1: &[u8] = include_bytes!("../fixtures/bea/error_code1.json");
const FIXTURE_ERR7: &[u8] = include_bytes!("../fixtures/bea/error_code7.json");
const FIXTURE_ERR_ARR: &[u8] = include_bytes!("../fixtures/bea/error_results_array.json");
const FIXTURE_DUPLICATES: &[u8] = include_bytes!("../fixtures/bea/duplicates.json");

fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn sid(s: &str) -> SeriesId {
    SeriesId::new(s).unwrap()
}

fn fast_gateway(transport: Arc<ScriptedTransport>) -> Arc<HttpGateway> {
    let limiter = RateLimiter::token_bucket(10_000, 10_000.0).unwrap();
    let retry = RetryPolicy {
        max_retries_throttled: 0,
        max_retries_transient: 0,
        backoff_base: Duration::from_millis(1),
        ..RetryPolicy::default()
    };
    Arc::new(HttpGateway::with_transport(transport, limiter).with_retry_policy(retry))
}

#[derive(Debug)]
struct StepClock(Mutex<Timestamp>);

impl StepClock {
    fn new(t: Timestamp) -> Self {
        Self(Mutex::new(t))
    }
    fn advance(&self, d: SignedDuration) {
        let mut guard = self.0.lock().unwrap();
        *guard = guard.checked_add(d).unwrap();
    }
}

impl Clock for StepClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

fn gdp_key() -> BeaKey {
    BeaKey {
        dataset: BeaDataset::Nipa,
        table_name: "T10101".into(),
        series_code: "A191RL".into(),
        frequency: BeaFrequency::Q,
    }
}

#[tokio::test]
async fn bea_request_shape() {
    let transport = Arc::new(ScriptedTransport::new());
    for _ in 0..3 {
        transport.push(RawResponse {
            status: 200,
            retry_after: None,
            body: FIXTURE_EMPTY.to_vec(),
        });
    }
    let bea = Bea::new(
        fast_gateway(Arc::clone(&transport)),
        SecretString::new(TEST_BEA_KEY),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    bea.fetch_many(
        &[sid("bea:NIPA/T10101/A191RL/Q")],
        Some(date(2000, 1, 1)),
        Some(date(2026, 12, 31)),
        ts("2026-12-08T12:00:00Z"),
    )
    .await
    .unwrap();

    let reqs = transport.requests();
    assert_eq!(reqs.len(), 3);
    let expected_years = [
        "2000,2001,2002,2003,2004,2005,2006,2007,2008,2009",
        "2010,2011,2012,2013,2014,2015,2016,2017,2018,2019",
        "2020,2021,2022,2023,2024,2025,2026",
    ];
    for (req, want_years) in reqs.iter().zip(expected_years) {
        let pairs: BTreeMap<String, String> = req
            .url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(pairs.get("method").map(String::as_str), Some("GetData"));
        assert_eq!(pairs.get("DataSetName").map(String::as_str), Some("NIPA"));
        assert_eq!(pairs.get("TableName").map(String::as_str), Some("T10101"));
        assert_eq!(pairs.get("Frequency").map(String::as_str), Some("Q"));
        assert_eq!(pairs.get("Year").map(String::as_str), Some(want_years));
        assert_eq!(pairs.get("ResultFormat").map(String::as_str), Some("JSON"));
        assert_ne!(pairs.get("Year").map(String::as_str), Some("ALL"));
        assert_ne!(pairs.get("Year").map(String::as_str), Some("X"));
    }
}

#[test]
fn bea_values() {
    let mut d = UsDiagnostics::default();
    let (rows, meta) = parse_response(FIXTURE_SUCCESS, &gdp_key(), &mut d).unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0].value, Some(23_456.7));
    assert_eq!(rows[1].value, Some(-0.5));
    assert_eq!(rows[2].value, None);
    assert_eq!(rows[3].value, None);
    assert_eq!(rows[4].value, None);
    assert_eq!(d.missing.get("NA"), Some(&1));
    assert_eq!(d.missing.get("D"), Some(&1));
    assert_eq!(d.missing.get("---"), Some(&1));
    assert_eq!(meta.unit_mult, Some(6));
    assert_eq!(meta.unit.as_deref(), Some("Percent change"));

    let bad = br#"{"BEAAPI":{"Results":{"Data":[{"SeriesCode":"A191RL","TimePeriod":"2026Q3","DataValue":"1.2.3"}]}}}"#;
    let mut d_bad = UsDiagnostics::default();
    assert!(matches!(
        parse_response(bad, &gdp_key(), &mut d_bad),
        Err(ProviderError::Parse {
            provider: "bea",
            ..
        })
    ));
}

#[test]
fn bea_periods() {
    let q_body = br#"{"BEAAPI":{"Results":{"Data":[{"SeriesCode":"A191RL","TimePeriod":"2026Q3","DataValue":"1.0"}]}}}"#;
    let (q_rows, _) = parse_response(q_body, &gdp_key(), &mut UsDiagnostics::default()).unwrap();
    assert_eq!(q_rows[0].observation_date, date(2026, 7, 1));

    let m_key = BeaKey {
        dataset: BeaDataset::NiUnderlyingDetail,
        table_name: "U20405".into(),
        series_code: "DPCERG".into(),
        frequency: BeaFrequency::M,
    };
    let m_body = br#"{"BEAAPI":{"Results":{"Data":[
        {"SeriesCode":"DPCERG","TimePeriod":"2026M1","DataValue":"100.0"},
        {"SeriesCode":"DPCERG","TimePeriod":"2026M01","DataValue":"100.0"},
        {"SeriesCode":"DPCERG","TimePeriod":"2026M10","DataValue":"102.0"}
    ]}}}"#;
    let mut dm = UsDiagnostics::default();
    let (m_rows, m_meta) = parse_response(m_body, &m_key, &mut dm).unwrap();
    assert_eq!(m_rows.len(), 2);
    assert_eq!(m_rows[0].observation_date, date(2026, 1, 1));
    assert_eq!(m_rows[1].observation_date, date(2026, 10, 1));
    assert!(m_meta
        .notes
        .contains(&MetaNote::UnderlyingDetailLowerQuality));

    let a_key = BeaKey {
        frequency: BeaFrequency::A,
        ..gdp_key()
    };
    let a_body = br#"{"BEAAPI":{"Results":{"Data":[{"SeriesCode":"A191RL","TimePeriod":"2025","DataValue":"2.0"}]}}}"#;
    let (a_rows, _) = parse_response(a_body, &a_key, &mut UsDiagnostics::default()).unwrap();
    assert_eq!(a_rows[0].observation_date, date(2025, 1, 1));

    let bad_q = br#"{"BEAAPI":{"Results":{"Data":[{"SeriesCode":"A191RL","TimePeriod":"2026Q5","DataValue":"1.0"}]}}}"#;
    assert!(matches!(
        parse_response(bad_q, &gdp_key(), &mut UsDiagnostics::default()),
        Err(ProviderError::Parse {
            provider: "bea",
            ..
        })
    ));

    // Q row under an M key -> Parse error.
    let q_under_m = br#"{"BEAAPI":{"Results":{"Data":[{"SeriesCode":"DPCERG","TimePeriod":"2026Q3","DataValue":"1.0"}]}}}"#;
    assert!(matches!(
        parse_response(q_under_m, &m_key, &mut UsDiagnostics::default()),
        Err(ProviderError::Parse {
            provider: "bea",
            ..
        })
    ));
}

#[test]
fn bea_duplicate_seriescode() {
    let mut d = UsDiagnostics::default();
    let (rows, _) = parse_response(FIXTURE_DUPLICATES, &gdp_key(), &mut d).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(d.duplicates_collapsed, 1);

    let conflict = br#"{"BEAAPI":{"Results":{"Data":[
        {"SeriesCode":"A191RL","TimePeriod":"2026Q3","DataValue":"2.4"},
        {"SeriesCode":"A191RL","TimePeriod":"2026Q3","DataValue":"2.9"}
    ]}}}"#;
    let err = parse_response(conflict, &gdp_key(), &mut UsDiagnostics::default()).unwrap_err();
    assert!(matches!(
        err,
        ProviderError::Parse {
            provider: "bea",
            ..
        }
    ));
    assert!(err.to_string().contains("A191RL"));
}

#[test]
fn bea_errors() {
    let err1 = parse_response(FIXTURE_ERR1, &gdp_key(), &mut UsDiagnostics::default()).unwrap_err();
    assert!(matches!(err1, ProviderError::InvalidConfig(_)));
    assert!(!err1.to_string().contains(TEST_BEA_KEY));

    let err7 = parse_response(FIXTURE_ERR7, &gdp_key(), &mut UsDiagnostics::default()).unwrap_err();
    assert!(matches!(
        err7,
        ProviderError::Throttled { retry_after, .. } if retry_after == Duration::from_secs(60)
    ));
    assert!(!err7.to_string().contains(TEST_BEA_KEY));

    let err_arr =
        parse_response(FIXTURE_ERR_ARR, &gdp_key(), &mut UsDiagnostics::default()).unwrap_err();
    assert!(matches!(
        err_arr,
        ProviderError::Parse {
            provider: "bea",
            ..
        }
    ));
    assert!(err_arr.to_string().contains("34"));
    assert!(!err_arr.to_string().contains(TEST_BEA_KEY));
}

#[tokio::test]
async fn bea_guard_errors() {
    let transport = Arc::new(ScriptedTransport::new());
    for _ in 0..10 {
        transport.push(RawResponse {
            status: 200,
            retry_after: None,
            body: FIXTURE_ERR_ARR.to_vec(),
        });
    }
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_REV1.to_vec(),
    });
    let clock = Arc::new(StepClock::new(ts("2026-12-08T12:00:00Z")));
    let bea = Bea::new(
        fast_gateway(Arc::clone(&transport)),
        SecretString::new(TEST_BEA_KEY),
        Arc::new(NoReleases),
        clock.clone(),
    )
    .unwrap();
    let id = [sid("bea:NIPA/T10101/A191RL/Q")];
    for _ in 0..10 {
        let _ = bea
            .fetch_many(
                &id,
                Some(date(2026, 1, 1)),
                Some(date(2026, 12, 31)),
                clock.now(),
            )
            .await
            .unwrap_err();
    }
    assert_eq!(transport.requests().len(), 10);

    // 11th call within 60 s returns Throttled with 0 extra transport calls.
    let err11 = bea
        .fetch_many(
            &id,
            Some(date(2026, 1, 1)),
            Some(date(2026, 12, 31)),
            clock.now(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err11, ProviderError::Throttled { .. }));
    assert_eq!(transport.requests().len(), 10);

    // At +60 s it proceeds.
    clock.advance(SignedDuration::from_secs(60));
    let out = bea
        .fetch_many(
            &id,
            Some(date(2026, 1, 1)),
            Some(date(2026, 12, 31)),
            clock.now(),
        )
        .await
        .unwrap();
    assert_eq!(transport.requests().len(), 11);
    assert_eq!(out.observations.len(), 1);
}

#[tokio::test]
async fn bea_guard_bytes() {
    let transport = Arc::new(ScriptedTransport::new());
    let clock = Arc::new(FixedClock(ts("2026-12-08T12:00:00Z")));
    let bea = Bea::new(
        fast_gateway(Arc::clone(&transport)),
        SecretString::new(TEST_BEA_KEY),
        Arc::new(NoReleases),
        clock,
    )
    .unwrap();
    bea.guard.record_bytes(BEA_MAX_BYTES_PER_MIN);

    let err = bea
        .fetch_many(
            &[sid("bea:NIPA/T10101/A191RL/Q")],
            Some(date(2026, 1, 1)),
            Some(date(2026, 12, 31)),
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Throttled { .. }));
    assert_eq!(transport.requests().len(), 0);
}

#[tokio::test]
async fn bea_echo_not_retained() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_SUCCESS.to_vec(),
    });
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_REV2.to_vec(),
    });
    let bea = Bea::new(
        fast_gateway(Arc::clone(&transport)),
        SecretString::new(TEST_BEA_KEY),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let out = bea
        .fetch_many(
            &[sid("bea:NIPA/T10101/A191RL/Q")],
            Some(date(2025, 1, 1)),
            Some(date(2026, 12, 31)),
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();
    let dbg_out = format!("{out:?}");
    assert!(
        !dbg_out.contains(TEST_BEA_KEY),
        "BEA test key leaked into UsFetchOutput Debug"
    );
}
