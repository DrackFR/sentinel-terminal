#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::date;
use jiff::{Span, Timestamp};
use sentinel_core::SeriesId;

use super::*;
use crate::http::{HttpGateway, RawResponse, RetryPolicy, ScriptedTransport};
use crate::macro_us::common::attribution::KnownAtEvidence;
use crate::macro_us::common::fold::evidence_of;
use crate::macro_us::common::ids::{
    CftcCategory, CftcCode, CftcKey, CftcMeasure, CftcReport, CftcSide, CftcVariant,
};
use crate::macro_us::common::meta::{MetaNote, UsDiagnostics};
use crate::macro_us::common::release::NoReleases;
use crate::official::clock::FixedClock;
use crate::rate_limit::RateLimiter;

const FIXTURE_LEGACY: &[u8] = include_bytes!("../fixtures/cftc/legacy_success.json");
const FIXTURE_DISAGG: &[u8] = include_bytes!("../fixtures/cftc/disagg_irregular.json");
const FIXTURE_TFF_PLUS: &[u8] = include_bytes!("../fixtures/cftc/tff_plus.json");
const FIXTURE_NAMES: &[u8] = include_bytes!("../fixtures/cftc/name_history.json");
const FIXTURE_EMPTY: &[u8] = include_bytes!("../fixtures/cftc/empty.json");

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

#[tokio::test]
async fn cftc_query_strings() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_LEGACY.to_vec(),
    });
    let cftc = CftcCot::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    cftc.fetch_many(
        &[sid("cftc:legacy/fo/102741/noncomm_net")],
        Some(date(2020, 1, 1)),
        None,
        ts("2026-12-08T12:00:00Z"),
    )
    .await
    .unwrap();

    let reqs = transport.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url.path(), "/resource/6dca-aqww.json");
    let pairs: BTreeMap<String, String> = reqs[0]
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        pairs.get("$where").map(String::as_str),
        Some("cftc_contract_market_code='102741' AND report_date_as_yyyy_mm_dd >= '2020-01-01T00:00:00.000'")
    );
    assert_eq!(
        pairs.get("$order").map(String::as_str),
        Some("report_date_as_yyyy_mm_dd ASC")
    );
    assert_eq!(pairs.get("$limit").map(String::as_str), Some("5000"));
    let select = pairs.get("$select").expect("$select present");
    assert!(select.contains("noncomm_positions_long_all"));
    assert!(select.contains("noncomm_positions_short_all"));
}

#[tokio::test]
async fn cftc_query_plus_code() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_TFF_PLUS.to_vec(),
    });
    let cftc = CftcCot::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    cftc.fetch_many(
        &[sid("cftc:tff/fo/13874+/lev_money_net")],
        Some(date(2020, 1, 1)),
        None,
        ts("2026-12-08T12:00:00Z"),
    )
    .await
    .unwrap();

    let reqs = transport.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url.path(), "/resource/gpe5-46if.json");
    let decoded_where = reqs[0]
        .url
        .query_pairs()
        .find(|(k, _)| k == "$where")
        .map(|(_, v)| v.into_owned())
        .unwrap();
    assert_eq!(
        decoded_where,
        "cftc_contract_market_code='13874+' AND report_date_as_yyyy_mm_dd >= '2020-01-01T00:00:00.000'"
    );
    let raw_query = reqs[0].url.query().unwrap();
    assert!(raw_query.contains("13874%2B"), "raw query: {raw_query}");
    assert!(!raw_query.contains("13874+"), "raw query: {raw_query}");
}

#[tokio::test]
async fn cftc_paging() {
    let make_page = |start: Date, count: usize| -> Vec<u8> {
        let mut s = String::with_capacity(count * 120 + 2);
        s.push('[');
        for i in 0..count {
            if i > 0 {
                s.push(',');
            }
            let d = start.checked_add(Span::new().days((i as i64) * 7)).unwrap();
            s.push_str(&format!(
                r#"{{"report_date_as_yyyy_mm_dd":"{d}T00:00:00.000","market_and_exchange_names":"SYNTH","contract_units":"C","open_interest_all":"1000"}}"#
            ));
        }
        s.push(']');
        s.into_bytes()
    };

    let base = date(1800, 1, 7);
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: make_page(base, 5000),
    });
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: make_page(base.checked_add(Span::new().days(5000 * 7)).unwrap(), 5000),
    });
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: make_page(base.checked_add(Span::new().days(10_000 * 7)).unwrap(), 12),
    });

    let cftc = CftcCot::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let out = cftc
        .fetch_many(
            &[sid("cftc:legacy/fo/102741/oi")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(out.observations.len(), 10_012);

    let reqs = transport.requests();
    assert_eq!(reqs.len(), 3);
    for (req, want_offset) in reqs.iter().zip(["0", "5000", "10000"]) {
        assert_eq!(req.url.path(), "/resource/6dca-aqww.json");
        assert!(!req.url.path().contains("/api/views/"));
        let off = req
            .url
            .query_pairs()
            .find(|(k, _)| k == "$offset")
            .map(|(_, v)| v.into_owned());
        assert_eq!(off.as_deref(), Some(want_offset));
    }
}

#[tokio::test]
async fn cftc_without_calendar_uses_capture() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_LEGACY.to_vec(),
    });
    let cap_time = ts("2026-12-04T20:31:00Z");
    let cftc = CftcCot::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(cap_time)),
    )
    .unwrap();
    let out = cftc
        .fetch_many(
            &[sid("cftc:legacy/fo/102741/noncomm_net")],
            None,
            None,
            cap_time,
        )
        .await
        .unwrap();
    assert_eq!(out.observations.len(), 1);
    assert_eq!(out.observations[0].known_at, cap_time);
    assert!(out.observations[0]
        .vintage_id
        .as_str()
        .starts_with("cftc_cot.c-20261204T203100Z-"));
    for r in transport.requests() {
        assert!(!r.url.path().contains("/api/views/"));
    }

    let deltas = fold_us_capture(
        &[],
        &out.capture,
        &EvidenceCtx {
            provider_id: "cftc_cot",
            class: RevisionClass::FrozenPerPublication,
            programs: &CFTC_PROGRAMS,
            releases: &[],
            pending: &[],
            max_gap: jiff::SignedDuration::from_hours(72),
        },
        &mut UsDiagnostics::default(),
    )
    .unwrap();
    assert_eq!(evidence_of(&deltas[0]), Some(KnownAtEvidence::Capture));
}

#[tokio::test]
async fn cftc_derived() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_LEGACY.to_vec(),
    });
    let cftc = CftcCot::new(
        fast_gateway(transport),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let out = cftc
        .fetch_many(
            &[
                sid("cftc:legacy/fo/102741/noncomm_net"),
                sid("cftc:legacy/fo/102741/noncomm_net_pct_oi"),
            ],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(out.observations.len(), 2);
    assert_eq!(out.observations[0].value, 400.0);
    assert_eq!(out.observations[1].value, 40.0);
    assert!(out.meta[0].derived);
    assert!(out.meta[1].derived);
    assert!(out.meta[0].attribution.ends_with(" Derived by Sentinel."));

    // OI == 0 -> net_pct_oi missing.
    let zero_oi = br#"[{"report_date_as_yyyy_mm_dd":"2026-12-01T00:00:00.000","open_interest_all":"0","noncomm_positions_long_all":"600","noncomm_positions_short_all":"200"}]"#;
    let key_pct = CftcKey {
        report: CftcReport::Legacy,
        variant: CftcVariant::Fo,
        code: CftcCode::new("102741").unwrap(),
        measure: CftcMeasure::Category {
            category: CftcCategory::Noncomm,
            side: CftcSide::NetPctOi,
        },
    };
    let rows_zero = parse_and_derive(zero_oi, &key_pct, &mut UsDiagnostics::default()).unwrap();
    let pct_row = rows_zero.iter().find(|(k, _)| k == &key_pct).unwrap();
    assert_eq!(pct_row.1.value, None);

    // Short absent -> net missing.
    let no_short = br#"[{"report_date_as_yyyy_mm_dd":"2026-12-01T00:00:00.000","open_interest_all":"1000","noncomm_positions_long_all":"600"}]"#;
    let key_net = CftcKey {
        measure: CftcMeasure::Category {
            category: CftcCategory::Noncomm,
            side: CftcSide::Net,
        },
        ..key_pct
    };
    let rows_ns = parse_and_derive(no_short, &key_net, &mut UsDiagnostics::default()).unwrap();
    let net_row = rows_ns.iter().find(|(k, _)| k == &key_net).unwrap();
    assert_eq!(net_row.1.value, None);
}

#[test]
fn cftc_irregular_columns() {
    let disagg_key = CftcKey {
        report: CftcReport::Disagg,
        variant: CftcVariant::Fo,
        code: CftcCode::new("067651").unwrap(),
        measure: CftcMeasure::Category {
            category: CftcCategory::Swap,
            side: CftcSide::Short,
        },
    };
    let disagg_rows =
        parse_and_derive(FIXTURE_DISAGG, &disagg_key, &mut UsDiagnostics::default()).unwrap();
    let swap_short = disagg_rows.iter().find(|(k, _)| k == &disagg_key).unwrap();
    assert_eq!(swap_short.1.value, Some(350.0));

    let legacy_spread_key = CftcKey {
        report: CftcReport::Legacy,
        variant: CftcVariant::Fo,
        code: CftcCode::new("102741").unwrap(),
        measure: CftcMeasure::Category {
            category: CftcCategory::Noncomm,
            side: CftcSide::Spread,
        },
    };
    let legacy_rows = parse_and_derive(
        FIXTURE_LEGACY,
        &legacy_spread_key,
        &mut UsDiagnostics::default(),
    )
    .unwrap();
    let spread = legacy_rows
        .iter()
        .find(|(k, _)| k == &legacy_spread_key)
        .unwrap();
    assert_eq!(spread.1.value, Some(50.0));

    // Empty fixture succeeds with 0 rows.
    assert!(parse_and_derive(
        FIXTURE_EMPTY,
        &legacy_spread_key,
        &mut UsDiagnostics::default()
    )
    .unwrap()
    .is_empty());
}

#[tokio::test]
async fn cftc_name_history() {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_NAMES.to_vec(),
    });
    let cftc = CftcCot::new(
        fast_gateway(transport),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let id = sid("cftc:legacy/fo/102741/noncomm_net");
    let out = cftc
        .fetch_many(
            std::slice::from_ref(&id),
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(out.meta[0].series_id, id);
    assert_eq!(out.meta[0].label, "NAME B");
    let name_notes: Vec<_> = out.meta[0]
        .notes
        .iter()
        .filter(|n| matches!(n, MetaNote::CftcContractName { .. }))
        .collect();
    assert_eq!(name_notes.len(), 2);
}

#[tokio::test]
async fn cftc_paging_max_pages_fails_closed() {
    let make_page = |start: Date, count: usize| -> Vec<u8> {
        let mut s = String::with_capacity(count * 110 + 2);
        s.push('[');
        for i in 0..count {
            if i > 0 {
                s.push(',');
            }
            let d = start.checked_add(Span::new().days((i as i64) * 7)).unwrap();
            s.push_str(&format!(
                r#"{{"report_date_as_yyyy_mm_dd":"{d}T00:00:00.000","open_interest_all":"1000"}}"#
            ));
        }
        s.push(']');
        s.into_bytes()
    };

    let base = date(1800, 1, 7);
    let page1 = make_page(base, PAGE_LIMIT);
    let page2 = make_page(
        base.checked_add(Span::new().days((PAGE_LIMIT as i64) * 7))
            .unwrap(),
        PAGE_LIMIT,
    );

    // 1. fetch_many fails closed after hitting max_pages = 2 without issuing a 3rd request.
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: page1.clone(),
    });
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: page2.clone(),
    });
    let mut cftc = CftcCot::new(
        fast_gateway(Arc::clone(&transport)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    cftc.max_pages = 2;

    let err = cftc
        .fetch_many(
            &[sid("cftc:legacy/fo/102741/oi")],
            None,
            None,
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, ProviderError::Parse { .. }),
        "expected Parse on MAX_PAGES overflow, got {err:?}"
    );
    assert_eq!(transport.requests().len(), 2);

    // 2. DataProvider::extract_raw also fails closed after hitting max_pages = 2.
    let transport2 = Arc::new(ScriptedTransport::new());
    transport2.push(RawResponse {
        status: 200,
        retry_after: None,
        body: page1,
    });
    transport2.push(RawResponse {
        status: 200,
        retry_after: None,
        body: page2,
    });
    let mut cftc2 = CftcCot::new(
        fast_gateway(Arc::clone(&transport2)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    cftc2.max_pages = 2;

    let req = sentinel_core::ProviderRequest {
        topic: sentinel_core::DataHubTopic::MacroPit(sid("cftc:legacy/fo/102741/oi")),
        as_of_date: ts("2026-12-08T12:00:00Z"),
        start: None,
        end: None,
    };
    let query = cftc2.transform_query(&req).unwrap();
    let err2 = cftc2.extract_raw(&query).await.unwrap_err();
    assert!(
        err2.to_string().contains("MAX_PAGES"),
        "expected MAX_PAGES error, got {err2:?}"
    );
    assert_eq!(transport2.requests().len(), 2);
}
