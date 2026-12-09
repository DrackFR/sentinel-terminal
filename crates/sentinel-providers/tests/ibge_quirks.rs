//! SPEC-0028 §4.5.3 (M2): SIDRA missing markers and the IBGE release calendar.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use sentinel_core::{DataHubTopic, DataProvider, ProviderRequest, SeriesId};
use sentinel_providers::error::ProviderError;
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::official::clock::FixedClock;
use sentinel_providers::official::ibge::{
    parse_calendar_page, parse_divulgacao, release_known_at, Ibge, IbgePayload, IbgeRelease,
    CALENDAR_MAX_PAGES, MISSING_MARKERS,
};
use std::sync::Arc;

fn provider(t: &ScriptedTransport) -> Ibge {
    Ibge::with_base_url(gateway(t), "https://example.invalid/agregados")
        .unwrap()
        .with_calendar_url("https://example.invalid/calendario/")
        .with_clock(Arc::new(FixedClock(ts("2026-12-07T12:00:00Z"))))
}

/// A one-series SIDRA body with `values` at consecutive months from 2026-01.
fn payload(p: &Ibge, values: &[&str]) -> IbgePayload {
    let serie: Vec<String> = values
        .iter()
        .enumerate()
        .map(|(i, v)| format!(r#""2026{:02}":"{v}""#, i + 1))
        .collect();
    let body = format!(
        r#"[{{"resultados":[{{"series":[{{"serie":{{{}}}}}]}}]}}]"#,
        serie.join(",")
    );
    let query = p
        .transform_query(&ProviderRequest {
            topic: DataHubTopic::MacroPit(SeriesId::new("ibge.sidra.7060.63").unwrap()),
            as_of_date: ts("2026-12-07T12:00:00Z"),
            start: Some(date(2026, 1, 1)),
            end: Some(date(2026, 12, 1)),
        })
        .unwrap();
    IbgePayload {
        bodies: vec![body.into_bytes()],
        query,
        captured_at: ts("2026-12-07T12:00:00Z"),
    }
}

#[test]
fn sidra_missing_markers_omitted() {
    let t = ScriptedTransport::new();
    let p = provider(&t);
    assert_eq!(MISSING_MARKERS.len(), 7);
    let (obs, stats) = p
        .parse_payload_with_stats(&payload(&p, &MISSING_MARKERS))
        .unwrap();
    assert!(obs.is_empty());
    assert_eq!(stats.missing, 7);

    let (obs, stats) = p
        .parse_payload_with_stats(&payload(&p, &["0.52", "..", " 0.41 ", "X"]))
        .unwrap();
    let values: Vec<f64> = obs.iter().map(|o| o.value).collect();
    assert_eq!(values, [0.52, 0.41]);
    assert_eq!(stats.missing, 2);
}

#[test]
fn sidra_garbage_is_parse_error() {
    let t = ScriptedTransport::new();
    let p = provider(&t);
    for garbage in ["abc", "NaN", "inf"] {
        let err = p
            .parse_payload(&payload(&p, &["0.52", garbage]))
            .unwrap_err();
        assert!(
            matches!(err, ProviderError::Parse { .. }),
            "{garbage}: {err}"
        );
    }
}

#[test]
fn ibge_calendar_time_is_utc() {
    assert_eq!(
        parse_divulgacao("10/12/2026 12:00:00").unwrap(),
        ts("2026-12-10T12:00:00Z")
    );
    // 09:00 BRST (UTC-2).
    assert_eq!(
        parse_divulgacao("11/01/2019 11:00:00").unwrap(),
        ts("2019-01-11T11:00:00Z")
    );
    // A 10:00 BRT release.
    assert_eq!(
        parse_divulgacao("05/03/2025 13:00:00").unwrap(),
        ts("2025-03-05T13:00:00Z")
    );
}

#[test]
fn ibge_calendar_untrusted_time_is_date_only() {
    // 08:00 BRT: before 09:00 local.
    assert_eq!(
        parse_divulgacao("10/01/2020 11:00:00").unwrap(),
        ts("2020-01-11T03:00:00Z")
    );
    // 22:00 BRST on the previous local date.
    assert_eq!(
        parse_divulgacao("10/01/2018 00:00:00").unwrap(),
        ts("2018-01-11T02:00:00Z")
    );
    // 08:59 BRT, a 2024 monthly PNAD placeholder.
    assert_eq!(
        parse_divulgacao("28/06/2024 11:59:00").unwrap(),
        ts("2024-06-29T03:00:00Z")
    );
    for bad in [
        "",
        "10/01/2020",
        "32/01/2020 12:00:00",
        "10-01-2020 12:00:00",
    ] {
        assert!(parse_divulgacao(bad).is_err(), "{bad}");
    }
}

fn page(n: usize) -> Vec<u8> {
    format!(
        r#"{{"count":5000,"page":{n},"totalPages":11,"items":[{{"id":{n},"titulo":"IPCA","data_divulgacao":"10/12/2026 12:00:00","nome_produto":"Índice Nacional de Preços ao Consumidor Amplo","ano_referencia_inicio":2026,"mes_referencia_inicio":11}}]}}"#
    )
    .into_bytes()
}

#[tokio::test(start_paused = true)]
async fn ibge_calendar_stops_at_10_pages() {
    let t = ScriptedTransport::new();
    for n in 1..=11 {
        t.push(RawResponse::ok(page(n)));
    }
    let p = provider(&t);
    let releases = p
        .fetch_release_calendar(date(2026, 1, 1), date(2026, 12, 31))
        .await
        .unwrap();
    assert_eq!(CALENDAR_MAX_PAGES, 10);
    assert_eq!(t.requests().len(), 10);
    assert_eq!(releases.len(), 10);
    let q: Vec<(String, String)> = t.requests()[9]
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        q,
        [
            ("qtd".into(), "500".into()),
            ("page".into(), "10".into()),
            ("de".into(), "01-01-2026".into()),
            ("ate".into(), "12-31-2026".into()),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn ibge_calendar_stops_at_the_first_empty_page() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(page(1)));
    t.push(RawResponse::ok(
        br#"{"page":2,"totalPages":1,"items":[]}"#.to_vec(),
    ));
    let p = provider(&t);
    let releases = p
        .fetch_release_calendar(date(2026, 1, 1), date(2026, 12, 31))
        .await
        .unwrap();
    assert_eq!(t.requests().len(), 2);
    assert_eq!(
        releases,
        [IbgeRelease {
            product: "Índice Nacional de Preços ao Consumidor Amplo".into(),
            ref_start: (2026, Some(11)),
            ref_end: None,
            released_at: ts("2026-12-10T12:00:00Z"),
            printed_date: date(2026, 12, 10),
            time_trusted: true,
        }]
    );
}

#[test]
fn release_known_at_maps_aggregate_to_product() {
    let (releases, items) = parse_calendar_page(&page(1)).unwrap();
    assert_eq!(items, 1);
    assert_eq!(
        release_known_at(&releases, 7060, date(2026, 11, 1)),
        Some(ts("2026-12-10T12:00:00Z"))
    );
    assert_eq!(release_known_at(&releases, 7060, date(2026, 10, 1)), None);
    // An aggregate without a product row has no official instant (basis Fetch).
    assert_eq!(release_known_at(&releases, 9999, date(2026, 11, 1)), None);
}

/// Brief PR2 test (X-31-01 subset): a trusted 09:00 BRT release keeps its printed date
/// and instant; an untrusted time (before 09:00 local) keeps the printed date, is marked
/// `time_trusted = false`, and its `released_at` stays the conservative next-day start.
#[test]
fn calendar_rows_keep_printed_date_and_time_trust() {
    let body = r#"{"items":[
        {"data_divulgacao":"12/01/2027 12:00:00","nome_produto":"Índice Nacional de Preços ao Consumidor Amplo","ano_referencia_inicio":2026,"mes_referencia_inicio":12,"ano_referencia_fim":0,"mes_referencia_fim":0},
        {"data_divulgacao":"02/12/2026 12:00:00","nome_produto":"Sistema de Contas Nacionais Trimestrais","ano_referencia_inicio":2026,"mes_referencia_inicio":7,"ano_referencia_fim":2026,"mes_referencia_fim":9},
        {"data_divulgacao":"15/01/2027 00:00:00","nome_produto":"Pesquisa Mensal de Serviços","ano_referencia_inicio":2026,"mes_referencia_inicio":11}
    ]}"#;
    let (rows, items) = parse_calendar_page(body.as_bytes()).unwrap();
    assert_eq!((rows.len(), items), (3, 3));
    assert_eq!(rows[0].printed_date, date(2027, 1, 12));
    assert!(rows[0].time_trusted);
    assert_eq!(rows[0].released_at, ts("2027-01-12T12:00:00Z"));
    assert_eq!(rows[0].ref_end, None);
    assert_eq!(rows[1].ref_end, Some((2026, Some(9))));
    assert!(!rows[2].time_trusted);
    assert_eq!(rows[2].printed_date, date(2027, 1, 15));
    // Start of 2027-01-16 in São Paulo (UTC−3).
    assert_eq!(rows[2].released_at, ts("2027-01-16T03:00:00Z"));
    // SIDRA 1737 (IPCA since 1979) is released by the IPCA calendar product.
    assert_eq!(
        release_known_at(&rows, 1737, date(2026, 12, 1)),
        Some(ts("2027-01-12T12:00:00Z"))
    );
}

/// GDP 5932 / 6564 is requested with its classification (`11255[90707]`, "PIB a preços
/// de mercado"); without it SIDRA answers only `..`.
#[tokio::test(start_paused = true)]
async fn gdp_requests_carry_the_market_price_classification() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(br#"[]"#.to_vec()));
    t.push(RawResponse::ok(br#"[]"#.to_vec()));
    let p = provider(&t);
    for series in ["ibge.sidra.5932.6564", "ibge.sidra.1737.63"] {
        let req = ProviderRequest {
            topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
            as_of_date: ts("2026-12-07T12:00:00Z"),
            start: Some(date(2026, 1, 1)),
            end: Some(date(2026, 9, 1)),
        };
        let q = p.transform_query(&req).unwrap();
        p.extract_raw(&q).await.unwrap();
    }
    let pairs = |i: usize| -> Vec<(String, String)> {
        t.requests()[i]
            .url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    };
    assert!(pairs(0).contains(&("classificacao".into(), "11255[90707]".into())));
    assert!(!pairs(1).iter().any(|(k, _)| k == "classificacao"));
}
