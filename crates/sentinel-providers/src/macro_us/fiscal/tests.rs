#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use jiff::civil::date;
use jiff::Timestamp;
use sentinel_core::SeriesId;

use super::*;
use crate::http::{HttpGateway, RawResponse, RetryPolicy, ScriptedTransport};
use crate::macro_us::common::ids::{slug, DtpField, FiscalEndpoint, FiscalKey, Mts1Field};
use crate::macro_us::common::meta::{MetaNote, UsDiagnostics};
use crate::macro_us::common::release::NoReleases;
use crate::official::clock::FixedClock;
use crate::rate_limit::RateLimiter;

const FIXTURE_DTP: &[u8] = include_bytes!("../fixtures/fiscal/dtp_success.json");
const FIXTURE_DTS: &[u8] = include_bytes!("../fixtures/fiscal/dts_labels.json");
const FIXTURE_AIR: &[u8] = include_bytes!("../fixtures/fiscal/air_success.json");
const FIXTURE_MTS: &[u8] = include_bytes!("../fixtures/fiscal/mts_success.json");
const FIXTURE_EMPTY: &[u8] = include_bytes!("../fixtures/fiscal/empty.json");
const FIXTURE_ERROR: &[u8] = include_bytes!("../fixtures/fiscal/error.json");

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
async fn fiscal_request_shape() {
    let cases = [
        (
            "fiscal:dtp/total",
            "record_date",
            "/services/api/fiscal_service/v2/accounting/od/debt_to_penny",
        ),
        (
            "fiscal:dts/tga_close",
            "record_date,account_type",
            "/services/api/fiscal_service/v1/accounting/dts/operating_cash_balance",
        ),
        (
            "fiscal:air/marketable/treasury_bills",
            "record_date,src_line_nbr",
            "/services/api/fiscal_service/v2/accounting/od/avg_interest_rates",
        ),
        (
            "fiscal:mts1/deficit",
            "record_date,src_line_nbr",
            "/services/api/fiscal_service/v1/accounting/mts/mts_table_1",
        ),
    ];

    for (id_str, want_sort, want_path) in cases {
        let transport = Arc::new(ScriptedTransport::new());
        for p in 1..=3_u32 {
            let body = format!(
                r#"{{"data":[],"meta":{{"count":0,"total-count":0,"total-pages":3,"page":{p}}}}}"#
            );
            transport.push(RawResponse {
                status: 200,
                retry_after: None,
                body: body.into_bytes(),
            });
        }
        let fiscal = FiscalData::new(
            fast_gateway(Arc::clone(&transport)),
            Arc::new(NoReleases),
            Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
        )
        .unwrap();
        fiscal
            .fetch_many(
                &[sid(id_str)],
                Some(date(2026, 1, 1)),
                Some(date(2026, 12, 1)),
                ts("2026-12-08T12:00:00Z"),
            )
            .await
            .unwrap();

        let reqs = transport.requests();
        assert_eq!(reqs.len(), 3, "{id_str}");
        for (idx, req) in reqs.iter().enumerate() {
            assert_eq!(req.url.path(), want_path);
            let pairs: Vec<(String, String)> = req
                .url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            assert!(
                !pairs.iter().any(|(k, _)| k == "fields"),
                "must never send fields"
            );
            let expected: Vec<(String, String)> = vec![
                (
                    "filter",
                    "record_date:gte:2026-01-01,record_date:lte:2026-12-01".to_owned(),
                ),
                ("sort", want_sort.to_owned()),
                ("format", "json".to_owned()),
                ("page[number]", (idx + 1).to_string()),
                ("page[size]", "5000".to_owned()),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
            assert_eq!(pairs, expected);
        }
    }

    // total-pages = 1001 (> MAX_PAGES) -> Parse after 1 request.
    let transport_over = Arc::new(ScriptedTransport::new());
    transport_over.push(RawResponse {
        status: 200,
        retry_after: None,
        body: br#"{"data":[],"meta":{"count":0,"total-count":5005000,"total-pages":1001}}"#
            .to_vec(),
    });
    let fiscal = FiscalData::new(
        fast_gateway(Arc::clone(&transport_over)),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let err = fiscal
        .fetch_many(
            &[sid("fiscal:dtp/total")],
            Some(date(2026, 1, 1)),
            Some(date(2026, 12, 1)),
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        ProviderError::Parse {
            provider: "fiscal_data",
            ..
        }
    ));
    assert_eq!(transport_over.requests().len(), 1);
}

#[test]
fn fiscal_tga_labels() {
    let mut d = UsDiagnostics::default();
    let page = parse_page(FIXTURE_DTS, FiscalEndpoint::DtsOperatingCashBalance, &mut d).unwrap();
    assert_eq!(page.rows.len(), 3);
    assert_eq!(page.rows[0].1.observation_date, date(2021, 9, 30));
    assert_eq!(page.rows[0].1.value, Some(215_000.0));
    assert_eq!(page.rows[1].1.observation_date, date(2021, 10, 5));
    assert_eq!(page.rows[1].1.value, Some(180_000.0));
    assert_eq!(page.rows[2].1.observation_date, date(2026, 12, 1));
    assert_eq!(page.rows[2].1.value, Some(805_000.0));

    // Two closing rows on one date -> Parse.
    let dup = br#"{
      "data":[
        {"record_date":"2026-12-01","account_type":"Treasury General Account (TGA)","close_today_bal":"100"},
        {"record_date":"2026-12-01","account_type":"Treasury General Account (TGA) Closing Balance","open_today_bal":"100"}
      ],
      "meta":{"total-pages":1,"total-count":2}
    }"#;
    assert!(matches!(
        parse_page(
            dup,
            FiscalEndpoint::DtsOperatingCashBalance,
            &mut UsDiagnostics::default()
        ),
        Err(ProviderError::Parse {
            provider: "fiscal_data",
            ..
        })
    ));
}

#[test]
fn fiscal_mts_months() {
    let mut d = UsDiagnostics::default();
    let page = parse_page(FIXTURE_MTS, FiscalEndpoint::MtsTable1, &mut d).unwrap();
    let deficit_rows: Vec<_> = page
        .rows
        .iter()
        .filter(|(k, _)| *k == FiscalKey::Mts1(Mts1Field::Deficit))
        .map(|(_, r)| (r.observation_date, r.period_label.as_str(), r.pub_key))
        .collect();
    // FY 2026 August -> 2026-08-01 (despite record_fiscal_year = 2027);
    // FY 2027 October -> 2026-10-01; FY 2027 March -> 2027-03-01; Year-to-Date (SL) ignored.
    assert_eq!(
        deficit_rows,
        vec![
            (date(2026, 8, 1), "FY 2026|August", Some(date(2026, 10, 31))),
            (
                date(2026, 10, 1),
                "FY 2027|October",
                Some(date(2026, 10, 31))
            ),
            (date(2027, 3, 1), "FY 2027|March", Some(date(2026, 10, 31))),
        ]
    );

    // MTH row whose parent is not an FY header -> Parse.
    let orphan = br#"{
      "data":[
        {"record_date":"2026-10-31","parent_id":"999","classification_id":"101","classification_desc":"October","record_type_cd":"MTH","current_month_dfct_sur_amt":"10"}
      ],
      "meta":{"total-pages":1,"total-count":1}
    }"#;
    assert!(matches!(
        parse_page(
            orphan,
            FiscalEndpoint::MtsTable1,
            &mut UsDiagnostics::default()
        ),
        Err(ProviderError::Parse {
            provider: "fiscal_data",
            ..
        })
    ));
}

#[test]
fn fiscal_values() {
    let mut d = UsDiagnostics::default();
    let page = parse_page(FIXTURE_DTP, FiscalEndpoint::DebtToPenny, &mut d).unwrap();
    let mut tot_1993 = None;
    let mut pub_1993 = None;
    let mut intra_1993 = None;
    for (k, r) in &page.rows {
        if r.observation_date == date(1993, 4, 1) {
            match k {
                FiscalKey::Dtp(DtpField::Total) => tot_1993 = Some(r.value),
                FiscalKey::Dtp(DtpField::Public) => pub_1993 = Some(r.value),
                FiscalKey::Dtp(DtpField::Intragov) => intra_1993 = Some(r.value),
                _ => {}
            }
        }
    }
    // 0.00 in tot_pub_debt_out_amt stays 0.0; 0.00 in debt_held_public_amt -> None (zero_placeholder);
    // "null" in intragov_hold_amt -> None (null).
    assert_eq!(tot_1993, Some(Some(0.0)));
    assert_eq!(pub_1993, Some(None));
    assert_eq!(intra_1993, Some(None));
    assert_eq!(d.missing.get("zero_placeholder"), Some(&1));
    assert_eq!(d.missing.get("null"), Some(&1));

    // Empty string "" -> Parse.
    let empty_str = br#"{"data":[{"record_date":"2026-12-01","tot_pub_debt_out_amt":""}],"meta":{"total-pages":1,"total-count":1}}"#;
    assert!(matches!(
        parse_page(
            empty_str,
            FiscalEndpoint::DebtToPenny,
            &mut UsDiagnostics::default()
        ),
        Err(ProviderError::Parse {
            provider: "fiscal_data",
            ..
        })
    ));

    // Empty fixture succeeds; error fixture returns Parse.
    assert!(parse_page(
        FIXTURE_EMPTY,
        FiscalEndpoint::DebtToPenny,
        &mut UsDiagnostics::default()
    )
    .unwrap()
    .rows
    .is_empty());
    let err = parse_page(
        FIXTURE_ERROR,
        FiscalEndpoint::DebtToPenny,
        &mut UsDiagnostics::default(),
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ProviderError::Parse {
            provider: "fiscal_data",
            ..
        }
    ));
    assert!(err.to_string().contains("fiscal_data Invalid Query Param"));
}

#[tokio::test]
async fn fiscal_air_slug() {
    assert_eq!(slug("Marketable"), "marketable");
    assert_eq!(slug("Treasury Bills"), "treasury_bills");

    let transport = Arc::new(ScriptedTransport::new());
    transport.push(RawResponse {
        status: 200,
        retry_after: None,
        body: FIXTURE_AIR.to_vec(),
    });
    let fiscal = FiscalData::new(
        fast_gateway(transport),
        Arc::new(NoReleases),
        Arc::new(FixedClock(ts("2026-12-08T12:00:00Z"))),
    )
    .unwrap();
    let out = fiscal
        .fetch_many(
            &[
                sid("fiscal:air/marketable/treasury_bills"),
                sid("fiscal:air/marketable/total_marketable"),
            ],
            Some(date(2026, 1, 1)),
            Some(date(2026, 12, 1)),
            ts("2026-12-08T12:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(out.observations.len(), 2);
    assert_eq!(
        out.observations[0].series_id.as_str(),
        "fiscal:air/marketable/treasury_bills"
    );
    assert_eq!(out.observations[0].observation_date, date(2026, 10, 1));
    assert_eq!(out.observations[0].value, 4.65);
    assert!(out.meta[1].notes.contains(&MetaNote::TotalsExcludeTipsFrn));

    // Two different security_desc of one type with the same slug -> Parse.
    let collide = br#"{
      "data":[
        {"record_date":"2026-10-31","security_type_desc":"Marketable","security_desc":"Treasury-Bills","avg_interest_rate_amt":"4.5"},
        {"record_date":"2026-10-31","security_type_desc":"Marketable","security_desc":"Treasury Bills","avg_interest_rate_amt":"4.6"}
      ],
      "meta":{"total-pages":1,"total-count":2}
    }"#;
    let err = parse_page(
        collide,
        FiscalEndpoint::AvgInterestRates,
        &mut UsDiagnostics::default(),
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ProviderError::Parse {
            provider: "fiscal_data",
            ..
        }
    ));
    assert!(err.to_string().contains("marketable"));
    assert!(err.to_string().contains("treasury_bills"));
}
