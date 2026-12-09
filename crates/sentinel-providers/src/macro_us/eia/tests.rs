#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Cursor, Write};
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::date;
use jiff::{SignedDuration, Span, Timestamp};
use sentinel_core::SeriesId;

use super::*;
use crate::http::{HttpGateway, RawResponse, RetryPolicy, ScriptedTransport, SecretString};
use crate::macro_us::common::attribution::KnownAtEvidence;
use crate::macro_us::common::fold::evidence_of;
use crate::macro_us::common::ids::EiaKey;
use crate::macro_us::common::meta::{RedistributionClass, UsDiagnostics};
use crate::macro_us::common::period::UsFrequency;
use crate::macro_us::common::release::{
    NoReleases, ReleaseEvent, ReleaseProgramId, StaticReleases, ALL_PROGRAMS, EIA_GASDIESEL,
    EIA_WPSR,
};
use crate::official::clock::FixedClock;
use crate::rate_limit::RateLimiter;

pub const TEST_EIA_KEY: &str = "EIATESTKEY0123456789";

const FIXTURE_SUCCESS: &[u8] = include_bytes!("../fixtures/eia/success.json");
const FIXTURE_ERROR_RATE: &[u8] = include_bytes!("../fixtures/eia/error_rate_limit.json");
const FIXTURE_RESTRICTED: &[u8] = include_bytes!("../fixtures/eia/restricted_spot.json");
const FIXTURE_MANIFEST: &[u8] = include_bytes!("../fixtures/eia/bulk_manifest.json");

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

fn make_zip(content: &[u8]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("PET.txt", opts).unwrap();
        writer.write_all(content).unwrap();
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

fn build_synthetic_weekly_page(
    start_day: Date,
    count: usize,
    total: u64,
    route: Option<&str>,
    bad_process_at: Option<usize>,
) -> Vec<u8> {
    let mut out = String::with_capacity(count * 120 + 256);
    out.push_str(r#"{"request":{"command":"/v2/seriesid/PET.WCESTUS1.W","params":{"api_key":"EIATESTKEY0123456789"}"#);
    if let Some(r) = route {
        out.push_str(&format!(r#","route":"{r}""#));
    }
    out.push_str(&format!(
        r#"}},"response":{{"total":{total},"frequency":"weekly","data":["#
    ));
    for i in 0..count {
        if i > 0 {
            out.push(',');
        }
        let d = start_day
            .checked_add(Span::new().days((i as i64) * 7))
            .unwrap();
        let proc_val = if bad_process_at == Some(i) {
            "SAE"
        } else {
            "SAX"
        };
        let val = 400_000 + i;
        out.push_str(&format!(
            r#"{{"period":"{d}","duoarea":"NUS","product":"EPC0","process":"{proc_val}","series":"WCESTUS1","value":"{val}","units":"MBBL"}}"#
        ));
    }
    out.push_str("]}}");
    out.into_bytes()
}

#[tokio::test]
async fn eia_single_call() {
    let mut rows_json = String::new();
    let base = date(2020, 1, 3);
    // 300 weekly rows in DESCENDING period order.
    for i in (0..300_usize).rev() {
        if !rows_json.is_empty() {
            rows_json.push(',');
        }
        let d = base.checked_add(Span::new().days((i as i64) * 7)).unwrap();
        rows_json.push_str(&format!(
            r#"{{"period":"{d}","value":"{}","units":"MBBL"}}"#,
            1000 + i
        ));
    }
    let body = format!(
        r#"{{"request":{{"command":"/v2/seriesid/PET.WCESTUS1.W","params":{{"api_key":"{TEST_EIA_KEY}"}},"route":"petroleum/sum/sndw"}},"response":{{"total":300,"frequency":"weekly","data":[{rows_json}]}}}}"#
    );

    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: body.into_bytes(),
    });
    let eia = Eia::new(
        fast_gateway(Arc::clone(&transport)),
        EiaConfig {
            api_key: Some(SecretString::new(TEST_EIA_KEY)),
            allow_bulk: false,
        },
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();

    let start_filter = date(2024, 1, 1);
    let out = eia
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            Some(start_filter),
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();

    let reqs = transport.requests();
    assert_eq!(reqs.len(), 1);
    let keys: Vec<String> = reqs[0]
        .url
        .query_pairs()
        .map(|(k, _)| k.into_owned())
        .collect();
    assert_eq!(keys, vec!["api_key"]);
    assert!(!out.observations.is_empty());
    assert!(out.observations.len() < 300);
    for w in out.observations.windows(2) {
        assert!(w[0].observation_date < w[1].observation_date);
    }
    assert!(out
        .observations
        .iter()
        .all(|o| o.observation_date >= start_filter));
}

#[tokio::test]
async fn eia_paging() {
    let start_day = date(1800, 1, 3);
    let call1 =
        build_synthetic_weekly_page(start_day, 5000, 12_001, Some("petroleum/sum/sndw"), None);
    let call2 = br#"{"response":{"facets":[{"id":"duoarea"},{"id":"product"},{"id":"process"},{"id":"series"}]}}"#.to_vec();
    let call3 =
        build_synthetic_weekly_page(start_day, 5000, 12_001, Some("petroleum/sum/sndw"), None);
    let call4 = build_synthetic_weekly_page(
        start_day.checked_add(Span::new().days(5000 * 7)).unwrap(),
        5000,
        12_001,
        Some("petroleum/sum/sndw"),
        None,
    );
    let call5 = build_synthetic_weekly_page(
        start_day.checked_add(Span::new().days(10_000 * 7)).unwrap(),
        2001,
        12_001,
        Some("petroleum/sum/sndw"),
        None,
    );

    let transport = Arc::new(ScriptedTransport::new());
    for body in [call1, call2, call3, call4, call5] {
        transport.push(RawResponse {
            status: 200,
            retry_after: None,
            body,
        });
    }
    let eia = Eia::new(
        fast_gateway(Arc::clone(&transport)),
        EiaConfig {
            api_key: Some(SecretString::new(TEST_EIA_KEY)),
            allow_bulk: false,
        },
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();

    let out = eia
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();

    assert_eq!(out.observations.len(), 12_001);
    let reqs = transport.requests();
    assert_eq!(reqs.len(), 5);
    assert_eq!(reqs[0].url.path(), "/v2/seriesid/PET.WCESTUS1.W");
    assert_eq!(reqs[1].url.path(), "/v2/petroleum/sum/sndw/");

    for (idx, offset) in [(2, "0"), (3, "5000"), (4, "10000")] {
        assert_eq!(reqs[idx].url.path(), "/v2/petroleum/sum/sndw/data/");
        let pairs: Vec<(String, String)> = reqs[idx]
            .url
            .query_pairs()
            .filter(|(k, _)| k != "api_key")
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let expected: Vec<(String, String)> = vec![
            ("frequency", "weekly"),
            ("data[0]", "value"),
            ("facets[duoarea][]", "NUS"),
            ("facets[product][]", "EPC0"),
            ("facets[process][]", "SAX"),
            ("facets[series][]", "WCESTUS1"),
            ("sort[0][column]", "period"),
            ("sort[0][direction]", "asc"),
            ("offset", offset),
            ("length", "5000"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        assert_eq!(pairs, expected);
    }
}

#[tokio::test]
async fn eia_paging_fails_closed() {
    let start_day = date(2000, 1, 7);

    // (a) No request.route -> Parse after 1 request.
    let t_a = Arc::new(ScriptedTransport::new());
    t_a.push(RawResponse {
        status: 200,
        retry_after: None,
        body: build_synthetic_weekly_page(start_day, 5, 12_001, None, None),
    });
    let eia_a = Eia::new(
        fast_gateway(Arc::clone(&t_a)),
        EiaConfig {
            api_key: Some(SecretString::new(TEST_EIA_KEY)),
            allow_bulk: false,
        },
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let err_a = eia_a
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err_a,
        ProviderError::Parse {
            provider: "eia",
            ..
        }
    ));
    assert_eq!(t_a.requests().len(), 1);

    // (b) One call-1 row has process="SAE" -> Parse naming `process` after 2 requests.
    let t_b = Arc::new(ScriptedTransport::new());
    t_b.push(RawResponse {
        status: 200,
        retry_after: None,
        body: build_synthetic_weekly_page(
            start_day,
            5,
            12_001,
            Some("petroleum/sum/sndw"),
            Some(2),
        ),
    });
    t_b.push(RawResponse {
        status: 200,
        retry_after: None,
        body: br#"{"response":{"facets":[{"id":"duoarea"},{"id":"product"},{"id":"process"},{"id":"series"}]}}"#.to_vec(),
    });
    let eia_b = Eia::new(
        fast_gateway(Arc::clone(&t_b)),
        EiaConfig {
            api_key: Some(SecretString::new(TEST_EIA_KEY)),
            allow_bulk: false,
        },
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let err_b = eia_b
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err_b,
        ProviderError::Parse {
            provider: "eia",
            ..
        }
    ));
    assert!(err_b.to_string().contains("process"));
    assert_eq!(t_b.requests().len(), 2);

    // (c) Data route reports total=12000 != 12001 -> Parse("eia: facet resolution mismatch").
    let t_c = Arc::new(ScriptedTransport::new());
    t_c.push(RawResponse {
        status: 200,
        retry_after: None,
        body: build_synthetic_weekly_page(start_day, 5, 12_001, Some("petroleum/sum/sndw"), None),
    });
    t_c.push(RawResponse {
        status: 200,
        retry_after: None,
        body: br#"{"response":{"facets":[{"id":"duoarea"},{"id":"product"},{"id":"process"},{"id":"series"}]}}"#.to_vec(),
    });
    t_c.push(RawResponse {
        status: 200,
        retry_after: None,
        body: build_synthetic_weekly_page(start_day, 5, 12_000, Some("petroleum/sum/sndw"), None),
    });
    let eia_c = Eia::new(
        fast_gateway(Arc::clone(&t_c)),
        EiaConfig {
            api_key: Some(SecretString::new(TEST_EIA_KEY)),
            allow_bulk: false,
        },
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let err_c = eia_c
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err_c,
        ProviderError::Parse {
            provider: "eia",
            ..
        }
    ));
    assert!(err_c.to_string().contains("eia: facet resolution mismatch"));
}

#[tokio::test]
async fn eia_error_codes() {
    let key = EiaKey {
        series_id: "PET.WCESTUS1.W".into(),
        frequency: UsFrequency::W,
    };
    let err_rl = parse_page(FIXTURE_ERROR_RATE, &key, &mut UsDiagnostics::default()).unwrap_err();
    assert!(matches!(err_rl, ProviderError::Throttled { .. }));
    assert!(!err_rl.to_string().contains(TEST_EIA_KEY));

    // HTTP 429 through gateway also returns Throttled without leaking message/key.
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 429,
        retry_after: Some(Duration::from_secs(60)),
        body: FIXTURE_ERROR_RATE.to_vec(),
    });
    let eia = Eia::new(
        fast_gateway(Arc::clone(&transport)),
        EiaConfig {
            api_key: Some(SecretString::new(TEST_EIA_KEY)),
            allow_bulk: false,
        },
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let err_429 = eia
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err_429, ProviderError::Throttled { .. }));
    assert!(!err_429.to_string().contains(TEST_EIA_KEY));

    let invalid_key_body =
        format!(r#"{{"error":{{"code":"API_KEY_INVALID","message":"bad key {TEST_EIA_KEY}"}}}}"#);
    let err_inv = parse_page(
        invalid_key_body.as_bytes(),
        &key,
        &mut UsDiagnostics::default(),
    )
    .unwrap_err();
    assert!(matches!(err_inv, ProviderError::InvalidConfig(_)));
    assert!(!err_inv.to_string().contains(TEST_EIA_KEY));

    let x1_body =
        format!(r#"{{"error":{{"code":"X1","message":"secret message {TEST_EIA_KEY}"}}}}"#);
    let err_x1 = parse_page(x1_body.as_bytes(), &key, &mut UsDiagnostics::default()).unwrap_err();
    assert!(matches!(
        err_x1,
        ProviderError::Parse {
            provider: "eia",
            ..
        }
    ));
    assert!(err_x1.to_string().contains("eia error X1"));
    assert!(!err_x1.to_string().contains("secret message"));
    assert!(!err_x1.to_string().contains(TEST_EIA_KEY));
}

#[test]
fn eia_values_and_periods() {
    let m_key = EiaKey {
        series_id: "PET.TEST.M".into(),
        frequency: UsFrequency::M,
    };
    let body = br#"{
      "response":{
        "total":6,
        "frequency":"monthly",
        "data":[
          {"period":"2026-10","value":"7.28","units":"USD"},
          {"period":"2026-09","value":7.28,"units":"USD"},
          {"period":"2026-08","value":null,"units":"USD"},
          {"period":"2026-07","value":"NA","units":"USD"},
          {"period":"2026-06","value":"W","units":"USD"},
          {"period":"2026-05","value":"--","units":"USD"}
        ]
      }
    }"#;
    let mut d = UsDiagnostics::default();
    let page = parse_page(body, &m_key, &mut d).unwrap();
    assert_eq!(page.rows[0].observation_date, date(2026, 10, 1));
    assert_eq!(page.rows[0].value, Some(7.28));
    assert_eq!(page.rows[1].value, Some(7.28));
    assert_eq!(page.rows[2].value, None);
    assert_eq!(page.rows[3].value, None);
    assert_eq!(page.rows[4].value, None);
    assert_eq!(page.rows[5].value, None);
    assert_eq!(d.missing.get("null"), Some(&1));
    assert_eq!(d.missing.get("NA"), Some(&1));
    assert_eq!(d.missing.get("W"), Some(&1));
    assert_eq!(d.missing.get("--"), Some(&1));

    // Non-numeric "x" -> Parse.
    let bad_val = br#"{"response":{"total":1,"frequency":"monthly","data":[{"period":"2026-10","value":"x"}]}}"#;
    assert!(matches!(
        parse_page(bad_val, &m_key, &mut UsDiagnostics::default()),
        Err(ProviderError::Parse {
            provider: "eia",
            ..
        })
    ));

    // Weekly 2026-11-27 -> Monday 2026-11-23, verbatim period_label.
    let w_key = EiaKey {
        series_id: "PET.WCESTUS1.W".into(),
        frequency: UsFrequency::W,
    };
    let w_page = parse_page(FIXTURE_SUCCESS, &w_key, &mut UsDiagnostics::default()).unwrap();
    assert_eq!(w_page.rows[0].observation_date, date(2026, 11, 23));
    assert_eq!(w_page.rows[0].period_label, "2026-11-27");

    // Two weekly rows in one ISO week -> Parse.
    let dup_week = br#"{"response":{"total":2,"frequency":"weekly","data":[
      {"period":"2026-11-27","value":"1.0"},
      {"period":"2026-11-25","value":"2.0"}
    ]}}"#;
    assert!(matches!(
        parse_page(dup_week, &w_key, &mut UsDiagnostics::default()),
        Err(ProviderError::Parse {
            provider: "eia",
            ..
        })
    ));

    // Frequency weekly under .M id -> Parse.
    assert!(matches!(
        parse_page(FIXTURE_SUCCESS, &m_key, &mut UsDiagnostics::default()),
        Err(ProviderError::Parse {
            provider: "eia",
            ..
        })
    ));
}

#[tokio::test]
async fn eia_redistribution() {
    async fn run_one(id_str: &str, body: Vec<u8>) -> RedistributionClass {
        let transport = Arc::new(ScriptedTransport::new());
        transport.push(RawResponse {
            status: 200,
            retry_after: None,
            body,
        });
        let eia = Eia::new(
            fast_gateway(transport),
            EiaConfig {
                api_key: Some(SecretString::new(TEST_EIA_KEY)),
                allow_bulk: false,
            },
            Arc::new(NoReleases),
            Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
        )
        .unwrap();
        let out = eia
            .fetch_many(&[sid(id_str)], None, None, ts("2026-12-08T12:00:00Z"))
            .await
            .unwrap();
        out.meta[0].redistribution
    }

    // Unlisted id with restricted route -> ThirdPartyRestricted.
    assert_eq!(
        run_one(
            "eia:PET.EER_EPMRU_PF4_Y35NY_DPG.D",
            FIXTURE_RESTRICTED.to_vec()
        )
        .await,
        RedistributionClass::ThirdPartyRestricted
    );

    // PET.RWTC.D without route -> ThirdPartyRestricted via RESTRICTED_IDS.
    let no_route_rwtc = br#"{"request":{"command":"/v2/seriesid/PET.RWTC.D"},"response":{"total":1,"frequency":"daily","data":[{"period":"2026-11-27","value":"70.0"}]}}"#.to_vec();
    assert_eq!(
        run_one("eia:PET.RWTC.D", no_route_rwtc).await,
        RedistributionClass::ThirdPartyRestricted
    );

    // Command present, route absent, unlisted id -> Unverified.
    let no_route_other = br#"{"request":{"command":"/v2/seriesid/PET.WCESTUS1.W"},"response":{"total":1,"frequency":"weekly","data":[{"period":"2026-11-27","value":"420.0"}]}}"#.to_vec();
    assert_eq!(
        run_one("eia:PET.WCESTUS1.W", no_route_other).await,
        RedistributionClass::Unverified
    );

    // Public route -> PublicDomainAttribution.
    let pub_route = br#"{"request":{"command":"/v2/seriesid/PET.WCESTUS1.W","route":"petroleum/stoc/wstk"},"response":{"total":1,"frequency":"weekly","data":[{"period":"2026-11-27","value":"420.0"}]}}"#.to_vec();
    assert_eq!(
        run_one("eia:PET.WCESTUS1.W", pub_route).await,
        RedistributionClass::PublicDomainAttribution
    );
}

#[test]
fn eia_demo_key_refused() {
    let transport = Arc::new(ScriptedTransport::new());
    for bad in ["DEMO_KEY", "demo_key"] {
        let res = Eia::new(
            fast_gateway(Arc::clone(&transport)),
            EiaConfig {
                api_key: Some(SecretString::new(bad)),
                allow_bulk: false,
            },
            Arc::new(NoReleases),
            Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
        );
        assert!(matches!(res, Err(ProviderError::InvalidConfig(_))));
    }
    assert_eq!(transport.requests().len(), 0);
}

#[tokio::test]
async fn eia_bulk_skip_and_filter() {
    // 1. Unchanged manifest last_updated gives 0 zip requests on second call.
    let bulk_lines = concat!(
        r#"{"category_id":1,"name":"Petroleum"}"#,
        "\n",
        r#"{"series_id":"PET.WCESTUS1.W","name":"Crude Stocks","units":"MBBL","f":"W","copyright":"None","last_updated":"2026-12-08T15:00:00-05:00","data":[["20261127",425100],["20261120",424000]]}"#,
        "\n",
        r#"{"series_id":"PET.W_EPDM10_VUA_NUS_2.4","name":"Four Week Avg","units":"MBBL/D","f":"4","data":[["20261127",10]]}"#,
        "\n",
        r#"{"series_id":"PET.THIRD.D","name":"Third Party Spot","units":"$/BBL","f":"D","copyright":"Refinitiv","data":[["20261201",71.5]]}"#,
        "\n",
        r#"{"category_id":2,"name":"Subcat"}"#,
        "\n",
    );
    let zip_bytes = make_zip(bulk_lines.as_bytes());

    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_MANIFEST.to_vec(),
    });
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: zip_bytes.clone(),
    });
    // Second fetch of the SAME series returns the same manifest -> 0 zip requests,
    // and still serves the real cached observations (even under a different date filter).
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_MANIFEST.to_vec(),
    });
    // Third fetch requests a DIFFERENT series on the same dataset PET while manifest
    // last_updated is unchanged -> cache misses and re-downloads the zip.
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_MANIFEST.to_vec(),
    });
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: zip_bytes.clone(),
    });

    let eia = Eia::new(
        fast_gateway(Arc::clone(&transport)),
        EiaConfig {
            api_key: None,
            allow_bulk: true,
        },
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T21:00:00Z"))),
    )
    .unwrap();

    let out1 = eia
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            None,
            None,
            ts("2026-12-08T21:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(transport.requests().len(), 2);
    assert_eq!(out1.observations.len(), 2);
    assert_eq!(out1.observations[0].observation_date, date(2026, 11, 16));
    assert_eq!(out1.observations[1].observation_date, date(2026, 11, 23));
    assert_eq!(out1.capture.rows[1].period_label, "20261127");
    assert_eq!(
        out1.meta[0].attribution,
        "Source: U.S. Energy Information Administration (Dec 2026)."
    );

    let out2 = eia
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            Some(date(2026, 11, 20)),
            None,
            ts("2026-12-08T22:00:00Z"),
        )
        .await
        .unwrap();
    // Only 1 more request (manifest), 0 zip requests, AND real observation served from cache!
    assert_eq!(transport.requests().len(), 3);
    assert_eq!(out2.observations.len(), 1);
    assert_eq!(out2.observations[0].observation_date, date(2026, 11, 23));
    assert_eq!(out2.observations[0].value, 425_100.0);
    assert_eq!(out2.meta[0].label, "Crude Stocks");

    // Different series on the same dataset re-reads the zip instead of returning empty!
    let out3 = eia
        .fetch_many(
            &[sid("eia:PET.THIRD.D")],
            None,
            None,
            ts("2026-12-08T22:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(transport.requests().len(), 5);
    assert_eq!(out3.observations.len(), 1);
    assert_eq!(out3.observations[0].observation_date, date(2026, 12, 1));
    assert_eq!(out3.observations[0].value, 71.5);
    assert_eq!(
        out3.meta[0].redistribution,
        RedistributionClass::ThirdPartyRestricted
    );

    // 2. Requested .4 id -> Unsupported with 0 extra requests.
    let err_4 = eia
        .fetch_many(
            &[sid("eia:PET.W_EPDM10_VUA_NUS_2.4")],
            None,
            None,
            ts("2026-12-08T22:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err_4, ProviderError::Unsupported(_)));
    assert_eq!(transport.requests().len(), 5);

    // 3. Direct bulk zip unit checks: copyright -> ThirdPartyRestricted, D/M/A periods,
    //    dashed API form rejected, Q rejected, f mismatch rejected, line > BULK_MAX_LINE rejected.
    let third_key = EiaKey {
        series_id: "PET.THIRD.D".into(),
        frequency: UsFrequency::D,
    };
    let parsed_third = parse_bulk_zip(
        &zip_bytes,
        &[third_key],
        None,
        &mut UsDiagnostics::default(),
    )
    .unwrap();
    let (rows_d, meta_d) = parsed_third.get("PET.THIRD.D").unwrap();
    assert_eq!(rows_d[0].observation_date, date(2026, 12, 1));
    assert_eq!(
        meta_d.redistribution,
        RedistributionClass::ThirdPartyRestricted
    );

    let ma_zip = make_zip(
        concat!(
            r#"{"series_id":"PET.MON.M","f":"M","data":[["202611",12.0]]}"#,
            "\n",
            r#"{"series_id":"PET.ANN.A","f":"A","data":[["2025",34.0]]}"#,
            "\n",
        )
        .as_bytes(),
    );
    let ma_keys = vec![
        EiaKey {
            series_id: "PET.MON.M".into(),
            frequency: UsFrequency::M,
        },
        EiaKey {
            series_id: "PET.ANN.A".into(),
            frequency: UsFrequency::A,
        },
    ];
    let parsed_ma = parse_bulk_zip(&ma_zip, &ma_keys, None, &mut UsDiagnostics::default()).unwrap();
    assert_eq!(
        parsed_ma["PET.MON.M"].0[0].observation_date,
        date(2026, 11, 1)
    );
    assert_eq!(
        parsed_ma["PET.ANN.A"].0[0].observation_date,
        date(2025, 1, 1)
    );

    // Dashed API form under bulk .W -> Parse.
    let dashed_zip = make_zip(br#"{"series_id":"PET.BAD.W","f":"W","data":[["2026-11-27",1.0]]}"#);
    assert!(matches!(
        parse_bulk_zip(
            &dashed_zip,
            &[EiaKey {
                series_id: "PET.BAD.W".into(),
                frequency: UsFrequency::W
            }],
            None,
            &mut UsDiagnostics::default()
        ),
        Err(ProviderError::Parse {
            provider: "eia",
            ..
        })
    ));

    // Quarterly bulk -> Parse.
    let q_zip = make_zip(br#"{"series_id":"PET.BAD.Q","f":"Q","data":[["2026Q1",1.0]]}"#);
    assert!(matches!(
        parse_bulk_zip(
            &q_zip,
            &[EiaKey {
                series_id: "PET.BAD.Q".into(),
                frequency: UsFrequency::Q
            }],
            None,
            &mut UsDiagnostics::default()
        ),
        Err(ProviderError::Parse {
            provider: "eia",
            ..
        })
    ));

    // f differs from id suffix -> Parse.
    let f_zip = make_zip(br#"{"series_id":"PET.BAD.W","f":"M","data":[["202611",1.0]]}"#);
    assert!(matches!(
        parse_bulk_zip(
            &f_zip,
            &[EiaKey {
                series_id: "PET.BAD.W".into(),
                frequency: UsFrequency::W
            }],
            None,
            &mut UsDiagnostics::default()
        ),
        Err(ProviderError::Parse {
            provider: "eia",
            ..
        })
    ));

    // Line longer than BULK_MAX_LINE -> Parse.
    let mut long_line = vec![b' '; BULK_MAX_LINE + 16];
    long_line.push(b'\n');
    let long_zip = make_zip(&long_line);
    assert!(matches!(
        parse_bulk_zip(
            &long_zip,
            &[EiaKey {
                series_id: "PET.WCESTUS1.W".into(),
                frequency: UsFrequency::W
            }],
            None,
            &mut UsDiagnostics::default()
        ),
        Err(ProviderError::Parse {
            provider: "eia",
            ..
        })
    ));
}

#[tokio::test]
async fn eia_bulk_disabled_by_default() {
    let transport = Arc::new(ScriptedTransport::new());
    let eia_off = Eia::new(
        fast_gateway(Arc::clone(&transport)),
        EiaConfig::default(),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let err_off = eia_off
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err_off, ProviderError::Unsupported(_)));
    assert_eq!(transport.requests().len(), 0);

    // With allow_bulk = true, disallowed datasets fail with Unsupported and 0 requests.
    let eia_on = Eia::new(
        fast_gateway(Arc::clone(&transport)),
        EiaConfig {
            api_key: None,
            allow_bulk: true,
        },
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    for ds_id in [
        "eia:ELEC.SALES.CO-RES.A",
        "eia:COAL.SHIPMENTS.US.A",
        "eia:TOTAL.TETCBUS.M",
        "eia:INTL.57-1-USA-TBPD.M",
    ] {
        let err = eia_on
            .fetch_many(&[sid(ds_id)], None, None, ts("2026-12-08T12:00:00Z"))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Unsupported(_)), "{ds_id}");
    }
    assert_eq!(transport.requests().len(), 0);

    // Manifest entry with tampered accessURL -> Parse with no zip request.
    let bad_manifest = br#"{"dataset":{"PET":{"identifier":"PET","accessURL":"https://evil.invalid/PET.zip","last_updated":"2026-12-08"}}}"#;
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: bad_manifest.to_vec(),
    });
    let err_url = eia_on
        .fetch_many(
            &[sid("eia:PET.WCESTUS1.W")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err_url,
        ProviderError::Parse {
            provider: "eia",
            ..
        }
    ));
    assert_eq!(transport.requests().len(), 1);
}

#[test]
fn eia_bulk_streams_lines() {
    // Build an uncompressed entry > 2 * BULK_MAX_LINE (> 32 MiB) made of short lines,
    // which compresses tiny with Deflate while proving BufRead streaming works cleanly.
    let line = br#"{"category_id":1,"name":"Synthetic padding category line for streaming test 0123456789abcdef"}"#;
    let target_line = br#"{"series_id":"PET.WCESTUS1.W","name":"Crude Stocks","units":"MBBL","f":"W","data":[["20261127",420000]]}"#;
    let repeats = (2 * BULK_MAX_LINE) / (line.len() + 1) + 100;

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("PET.txt", opts).unwrap();
        for _ in 0..repeats {
            writer.write_all(line).unwrap();
            writer.write_all(b"\n").unwrap();
        }
        writer.write_all(target_line).unwrap();
        writer.write_all(b"\n").unwrap();
        writer.finish().unwrap();
    }
    let zip_bytes = cursor.into_inner();
    let key = EiaKey {
        series_id: "PET.WCESTUS1.W".into(),
        frequency: UsFrequency::W,
    };
    let parsed = parse_bulk_zip(&zip_bytes, &[key], None, &mut UsDiagnostics::default()).unwrap();
    assert_eq!(parsed["PET.WCESTUS1.W"].0.len(), 1);
    assert_eq!(parsed["PET.WCESTUS1.W"].0[0].value, Some(420_000.0));
}

#[tokio::test]
async fn eia_wngsr_has_no_program() {
    for &(_, prog) in &catalog::EIA_CATALOG {
        assert!(prog == EIA_WPSR || prog == EIA_GASDIESEL);
    }
    assert!(!ALL_PROGRAMS.contains(&ReleaseProgramId("eia.wngsr")));

    let rel = ts("2026-12-03T15:30:00Z");
    let c = rel.checked_add(SignedDuration::from_hours(1)).unwrap();
    let releases = Arc::new(StaticReleases(vec![
        ReleaseEvent {
            program: EIA_WPSR,
            released_at: rel,
            reference: None,
            label: None,
        },
        ReleaseEvent {
            program: EIA_GASDIESEL,
            released_at: rel,
            reference: None,
            label: None,
        },
    ]));
    let body = br#"{"request":{"command":"/v2/seriesid/NG.NW2_EPG0_SWO_R48_BCF.W","route":"natural-gas/stor/wkly"},"response":{"total":1,"frequency":"weekly","data":[{"period":"2026-11-27","value":"3900","units":"BCF"}]}}"#;
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: body.to_vec(),
    });
    let eia = Eia::new(
        fast_gateway(transport),
        EiaConfig {
            api_key: Some(SecretString::new(TEST_EIA_KEY)),
            allow_bulk: false,
        },
        releases,
        Arc::new(FixedClock(c)),
    )
    .unwrap();
    let out = eia
        .fetch_many(&[sid("eia:NG.NW2_EPG0_SWO_R48_BCF.W")], None, None, c)
        .await
        .unwrap();
    assert_eq!(out.observations.len(), 1);
    assert_eq!(out.observations[0].known_at, c);
    assert!(out.observations[0]
        .vintage_id
        .as_str()
        .starts_with("eia.c-"));
    assert!(out.meta[0].programs.is_empty());

    let deltas = fold_us_capture(
        &[],
        &out.capture,
        &EvidenceCtx {
            provider_id: "eia",
            class: RevisionClass::Revisable,
            programs: &[],
            releases: &[],
            pending: &[],
            max_gap: SignedDuration::ZERO,
        },
        &mut UsDiagnostics::default(),
    )
    .unwrap();
    assert_eq!(evidence_of(&deltas[0]), Some(KnownAtEvidence::Capture));
}

#[test]
fn eia_bulk_hardening_guards() {
    let key = EiaKey {
        series_id: "PET.WCESTUS1.W".into(),
        frequency: UsFrequency::W,
    };

    // 1. Duplicate series line in archive -> Parse error.
    let dup_lines = concat!(
        r#"{"series_id":"PET.WCESTUS1.W","f":"W","data":[["20261127",100]]}"#,
        "\n",
        r#"{"series_id":"PET.WCESTUS1.W","f":"W","data":[["20261120",200]]}"#,
        "\n",
    );
    let dup_zip = make_zip(dup_lines.as_bytes());
    let err_dup = parse_bulk_zip(
        &dup_zip,
        std::slice::from_ref(&key),
        None,
        &mut UsDiagnostics::default(),
    )
    .unwrap_err();
    assert!(matches!(
        err_dup,
        ProviderError::Parse {
            provider: "eia",
            ..
        }
    ));

    // 2. Multi-entry archive -> Parse error.
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("a.txt", opts).unwrap();
        writer.write_all(b"{}\n").unwrap();
        writer.start_file("b.txt", opts).unwrap();
        writer.write_all(b"{}\n").unwrap();
        writer.finish().unwrap();
    }
    let multi_zip = cursor.into_inner();
    let err_multi = parse_bulk_zip(
        &multi_zip,
        std::slice::from_ref(&key),
        None,
        &mut UsDiagnostics::default(),
    )
    .unwrap_err();
    assert!(matches!(
        err_multi,
        ProviderError::Parse {
            provider: "eia",
            ..
        }
    ));

    // 3. Decompressed-byte ceiling enforced (zip-bomb guard).
    let padded = make_zip(&vec![b' '; 2048]);
    let err_limit =
        bulk::parse_bulk_zip_with_limit(&padded, &[key], None, 512, &mut UsDiagnostics::default())
            .unwrap_err();
    assert!(matches!(
        err_limit,
        ProviderError::Parse {
            provider: "eia",
            ..
        }
    ));
    assert!(err_limit.to_string().contains("maximum decompressed size"));
}

#[test]
fn eia_invalid_command_is_dropped() {
    let key = EiaKey {
        series_id: "PET.WCESTUS1.W".into(),
        frequency: UsFrequency::W,
    };
    let bad_commands = [
        format!("/v2/seriesid/PET.WCESTUS1.W?api_key={TEST_EIA_KEY}"),
        "https://evil.invalid/v2/seriesid/PET.WCESTUS1.W".to_owned(),
        format!("/v2/{}", "a".repeat(300)),
        "/v2/seriesid/PET.WCESTUS1.W&extra=1".to_owned(),
    ];
    for cmd in bad_commands {
        let body = format!(
            r#"{{"request":{{"command":"{cmd}","route":"petroleum/sum/sndw"}},"response":{{"total":1,"frequency":"weekly","data":[{{"period":"2026-11-27","value":"1.0"}}]}}}}"#
        );
        let page = parse_page(body.as_bytes(), &key, &mut UsDiagnostics::default()).unwrap();
        assert!(page.command.is_none(), "bad command was not dropped: {cmd}");
    }
}
