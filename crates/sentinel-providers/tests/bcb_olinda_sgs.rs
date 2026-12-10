//! SPEC-0028 §4.5.1–§4.5.2 (M2): SGS catalogue and windowing, Focus `baseCalculo`,
//! Selic auctions and PTAX.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use sentinel_core::{DataHubTopic, DataProvider, ProviderRequest, SeriesId};
use sentinel_providers::error::ProviderError;
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::official::bcb::{
    parse_ptax, parse_selic_auctions, refresh_start, selic_auction_url, sgs_windows, Bcb,
    BcbConfig, BcbSeries, Currency, Frequency, OfferKind, PreliminaryRule, PtaxBulletin,
    PublicBond, SGS_CATALOG,
};
use sentinel_providers::official::clock::FixedClock;
use std::sync::Arc;

fn provider(t: &ScriptedTransport) -> Bcb {
    Bcb::with_endpoints(
        gateway(t),
        BcbConfig::default(),
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap()
    .with_olinda_base("https://example.invalid/olinda")
    .with_clock(Arc::new(FixedClock(ts("2026-12-07T12:00:00Z"))))
}

fn request(series: &str, start: jiff::civil::Date, end: jiff::civil::Date) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: Some(start),
        end: Some(end),
    }
}

fn query_value(t: &ScriptedTransport, i: usize, key: &str) -> String {
    t.requests()[i]
        .url
        .query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .unwrap()
}

// ------------------------------------------------------------------ SGS

#[test]
fn sgs_windows_vector() {
    assert_eq!(
        sgs_windows(date(2000, 1, 1), date(2026, 12, 7)).unwrap(),
        [
            (date(2000, 1, 1), date(2009, 12, 31)),
            (date(2010, 1, 1), date(2019, 12, 31)),
            (date(2020, 1, 1), date(2026, 12, 7)),
        ]
    );
    assert_eq!(
        sgs_windows(date(2026, 1, 1), date(2026, 12, 7)).unwrap(),
        [(date(2026, 1, 1), date(2026, 12, 7))]
    );
}

#[test]
fn refresh_start_vector() {
    assert_eq!(refresh_start(date(2026, 12, 7)).unwrap(), date(2026, 8, 29));
}

#[test]
fn sgs_catalog_has_exactly_the_40_codes() {
    let expected: [u32; 40] = [
        432, 11, 1178, 4389, 433, 13522, 189, 1, 21619, 13621, 24363, 24364, 4380, 7326, 11428,
        4449, 10844, 4466, 188, 190, 7478, 4189, 256, 20714, 20539, 21082, 24369, 22707, 22701,
        23079, 22885, 4513, 13762, 5793, 5727, 28503, 1455, 28553, 28763, 22109,
    ];
    let codes: Vec<u32> = SGS_CATALOG.iter().map(|e| e.code).collect();
    assert_eq!(codes, expected);
    let future_dated: Vec<u32> = SGS_CATALOG
        .iter()
        .filter(|e| e.preliminary == PreliminaryRule::FutureDated)
        .map(|e| e.code)
        .collect();
    assert_eq!(future_dated, [432, 4389]);
    for e in &SGS_CATALOG {
        assert!(!e.name.is_empty() && !e.unit.is_empty(), "{}", e.code);
        if e.frequency == Frequency::Daily && !matches!(e.code, 432 | 4389) {
            assert_eq!(e.preliminary, PreliminaryRule::Never, "{}", e.code);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn daily_sgs_is_fetched_in_10_year_windows() {
    let t = ScriptedTransport::new();
    for _ in 0..3 {
        t.push(RawResponse::ok(b"[]".to_vec()));
    }
    let p = provider(&t);
    let q = p
        .transform_query(&request("bcb.sgs.432", date(2000, 1, 1), date(2026, 12, 7)))
        .unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    assert_eq!(raw.bodies.len(), 3);
    let windows: Vec<(String, String)> = (0..3)
        .map(|i| {
            (
                query_value(&t, i, "dataInicial"),
                query_value(&t, i, "dataFinal"),
            )
        })
        .collect();
    assert_eq!(
        windows,
        [
            ("01/01/2000".into(), "31/12/2009".into()),
            ("01/01/2010".into(), "31/12/2019".into()),
            ("01/01/2020".into(), "07/12/2026".into()),
        ]
    );
}

// ------------------------------------------------------------------ Focus

const FOCUS_B0: &str = r#"{"value":[{"Indicador":"IPCA","Data":"2026-12-04","DataReferencia":"12/2026","Mediana":0.52,"baseCalculo":0}]}"#;
const FOCUS_B1: &str = r#"{"value":[{"Indicador":"IPCA","Data":"2026-12-04","DataReferencia":"12/2026","Mediana":0.5,"baseCalculo":1}]}"#;

async fn focus(series: &str, body: &str) -> (Result<usize, String>, ScriptedTransport) {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(body.as_bytes().to_vec()));
    let p = provider(&t);
    let q = p
        .transform_query(&request(series, date(2026, 8, 1), date(2026, 12, 7)))
        .unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    let parsed = p
        .parse_payload(&raw)
        .map(|o| o.len())
        .map_err(|e| e.to_string());
    (parsed, t)
}

#[tokio::test(start_paused = true)]
async fn focus_request_has_basecalculo_0() {
    let (parsed, t) = focus("bcb.focus.IPCA", FOCUS_B0).await;
    assert_eq!(parsed, Ok(1));
    assert_eq!(t.requests()[0].url.path(), "/focus");
    assert_eq!(
        query_value(&t, 0, "$filter"),
        "Indicador eq 'IPCA' and baseCalculo eq 0 and Data ge '2026-08-01' and Data le '2026-12-07'"
    );
    assert!(query_value(&t, 0, "$select").contains("baseCalculo"));
}

#[tokio::test(start_paused = true)]
async fn focus_b1_suffix_selects_basecalculo_1() {
    let (parsed, t) = focus("bcb.focus.IPCA:b1", FOCUS_B1).await;
    assert_eq!(parsed, Ok(1));
    assert!(query_value(&t, 0, "$filter").contains("Indicador eq 'IPCA' and baseCalculo eq 1"));

    let (_, t) = focus("bcb.focus.anuais.IPCA", r#"{"value":[]}"#).await;
    assert_eq!(
        t.requests()[0].url.path(),
        "/olinda/Expectativas/versao/v1/odata/ExpectativasMercadoAnuais"
    );
    assert!(query_value(&t, 0, "$filter").contains("baseCalculo eq 0"));

    let (_, t) = focus("bcb.focus.selic.2027r1:b1", r#"{"value":[]}"#).await;
    assert_eq!(
        t.requests()[0].url.path(),
        "/olinda/Expectativas/versao/v1/odata/ExpectativasMercadoSelic"
    );
    assert!(query_value(&t, 0, "$filter")
        .starts_with("Indicador eq 'Selic' and baseCalculo eq 1 and Reuniao eq 'R1/2027'"));
}

#[tokio::test(start_paused = true)]
async fn focus_basecalculo_mismatch_is_parse_error() {
    let (parsed, _) = focus("bcb.focus.IPCA", FOCUS_B1).await;
    let err = parsed.unwrap_err();
    assert!(err.contains("baseCalculo"), "{err}");
    let (parsed, _) = focus("bcb.focus.IPCA:b1", FOCUS_B0).await;
    assert!(parsed.is_err());
}

#[tokio::test(start_paused = true)]
async fn focus_selic_observation_date_is_the_survey_date() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(
        br#"{"value":[{"Indicador":"Selic","Data":"2026-12-04","Reuniao":"R1/2027","Mediana":14.25,"baseCalculo":0}]}"#
            .to_vec(),
    ));
    let p = provider(&t);
    let q = p
        .transform_query(&request(
            "bcb.focus.selic.2027r1",
            date(2026, 8, 1),
            date(2026, 12, 7),
        ))
        .unwrap();
    let obs = p.parse_payload(&p.extract_raw(&q).await.unwrap()).unwrap();
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].observation_date, date(2026, 12, 4));
    assert_eq!(obs[0].known_at, ts("2026-12-07T12:00:00Z"));
}

#[test]
fn bad_focus_series_ids_are_unsupported() {
    for id in [
        "bcb.focus.selic.2027r9",
        "bcb.focus.selic.x",
        "bcb.focus.anuais.",
        "bcb.focus.I-PCA",
    ] {
        let err = BcbSeries::from_series_id(id).unwrap_err();
        assert!(matches!(err, ProviderError::Unsupported(_)), "{id}: {err}");
    }
}

// ------------------------------------------------------------------ Selic auctions

#[test]
fn selic_auction_url_has_all_8_aliases() {
    assert_eq!(
        selic_auction_url("https://olinda.bcb.gov.br/olinda/servico", date(2026, 11, 3), date(2026, 11, 6)),
        "https://olinda.bcb.gov.br/olinda/servico/leiloes_selic/versao/v1/odata/leiloesTitulosPublicos(dataMovimentoInicio=@dataMovimentoInicio,dataMovimentoFim=@dataMovimentoFim,dataLiquidacao=@dataLiquidacao,codigoTitulo=@codigoTitulo,dataVencimento=@dataVencimento,edital=@edital,tipoPublico=@tipoPublico,tipoOferta=@tipoOferta)?@dataMovimentoInicio='2026-11-03'&@dataMovimentoFim='2026-11-06'&@dataLiquidacao=''&@codigoTitulo=''&@dataVencimento=''&@edital=''&@tipoPublico=''&@tipoOferta=''&$format=json"
    );
}

const AUCTIONS: &str = r#"{"value":[
 {"dataMovimento":"2026-11-05","dataLiquidacao":"2026-11-06","codigoTitulo":100000,"dataVencimento":"2029-01-01","edital":"123","tipoOferta":"Venda","quantidadeOfertada":1000000,"quantidadeAceita":0,"taxaMedia":13.2,"cotacaoMedia":700.5},
 {"dataMovimento":"2026-11-05","dataLiquidacao":"2026-11-06","codigoTitulo":"760199","dataVencimento":"2035-05-15","edital":124,"tipoOferta":"Compra","quantidadeOfertada":0,"quantidadeAceita":0,"taxaMedia":null,"cotacaoMedia":null},
 {"dataMovimento":"2026-11-05T00:00:00","dataLiquidacao":"2026-11-06","codigoTitulo":210100,"dataVencimento":"2032-03-01","edital":"125","tipoOferta":"Troca","quantidadeOfertada":500,"quantidadeAceita":250,"taxaMedia":0.05,"cotacaoMedia":17000.25}
]}"#;

#[test]
fn selic_auction_none_when_nothing_accepted() {
    let rows = parse_selic_auctions(AUCTIONS.as_bytes()).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!((rows[0].avg_rate, rows[0].avg_pu), (None, None));
    assert_eq!(rows[0].accept_ratio, Some(0.0));
    assert_eq!(rows[0].offer, OfferKind::Sale);
    assert_eq!(rows[0].edital, "123");
    assert_eq!(
        (rows[1].avg_rate, rows[1].avg_pu, rows[1].accept_ratio),
        (None, None, None)
    );
    assert_eq!(rows[1].offer, OfferKind::Buyback);
    assert_eq!(rows[1].edital, "124");
    assert_eq!(rows[2].avg_rate, Some(0.05));
    assert_eq!(rows[2].avg_pu, Some(17000.25));
    assert_eq!(rows[2].accept_ratio, Some(0.5));
    assert_eq!(rows[2].offer, OfferKind::Exchange);
    assert_eq!(rows[2].movement_date, date(2026, 11, 5));
    assert_eq!(rows[2].settlement_date, date(2026, 11, 6));
    assert_eq!(rows[2].maturity, date(2032, 3, 1));
    assert!(parse_selic_auctions(AUCTIONS.replace("Troca", "Leilao").as_bytes()).is_err());
}

#[test]
fn selic_title_code_mapping() {
    assert_eq!(PublicBond::from_code(100_000), PublicBond::Ltn);
    assert_eq!(PublicBond::from_code(950_199), PublicBond::NtnF);
    assert_eq!(PublicBond::from_code(760_199), PublicBond::NtnB);
    assert_eq!(PublicBond::from_code(210_100), PublicBond::Lft);
    assert_eq!(PublicBond::from_code(450_000), PublicBond::Other(450_000));
    let rows = parse_selic_auctions(AUCTIONS.as_bytes()).unwrap();
    let titles: Vec<PublicBond> = rows.iter().map(|r| r.title).collect();
    assert_eq!(titles, [PublicBond::Ltn, PublicBond::NtnB, PublicBond::Lft]);
}

#[tokio::test(start_paused = true)]
async fn fetch_selic_auctions_uses_the_alias_url() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(AUCTIONS.as_bytes().to_vec()));
    let p = provider(&t);
    let rows = p
        .fetch_selic_auctions(date(2026, 11, 3), date(2026, 11, 6))
        .await
        .unwrap();
    assert_eq!(rows.len(), 3);
    let url = t.requests()[0].url.to_string();
    assert!(
        url.contains("leiloesTitulosPublicos(dataMovimentoInicio=@dataMovimentoInicio"),
        "{url}"
    );
    assert!(url.contains("tipoOferta=@tipoOferta)"), "{url}");
}

// ------------------------------------------------------------------ PTAX

const PTAX: &str = r#"{"value":[
 {"paridadeCompra":1.0,"paridadeVenda":1.0,"cotacaoCompra":5.3311,"cotacaoVenda":5.3317,"dataHoraCotacao":"2026-10-27 13:05:26.521898","tipoBoletim":"Fechamento"},
 {"paridadeCompra":1.0,"paridadeVenda":1.0,"cotacaoCompra":5.3201,"cotacaoVenda":5.3207,"dataHoraCotacao":"2026-10-27 10:04:13.112","tipoBoletim":"Abertura"},
 {"paridadeCompra":1.0,"paridadeVenda":1.0,"cotacaoCompra":5.3250,"cotacaoVenda":5.3256,"dataHoraCotacao":"2026-10-27 11:03:40.877","tipoBoletim":"Intermediário"}
]}"#;

#[test]
fn ptax_parses_brasilia_wall_time_to_utc() {
    let quotes = parse_ptax(Currency::Usd, PTAX.as_bytes()).unwrap();
    let close = quotes
        .iter()
        .find(|q| q.bulletin == PtaxBulletin::Close)
        .unwrap();
    assert_eq!(close.quoted_at, ts("2026-10-27T16:05:26.521898Z"));
    assert_eq!((close.bid, close.ask), (5.3311, 5.3317));
    assert_eq!(close.currency, Currency::Usd);
    // Sorted by instant.
    assert!(quotes.windows(2).all(|w| w[0].quoted_at <= w[1].quoted_at));
}

#[test]
fn ptax_bulletin_mapping() {
    assert_eq!(PtaxBulletin::parse("Abertura").unwrap(), PtaxBulletin::Open);
    assert_eq!(
        PtaxBulletin::parse("Intermediário").unwrap(),
        PtaxBulletin::Mid
    );
    assert_eq!(
        PtaxBulletin::parse("Fechamento").unwrap(),
        PtaxBulletin::Close
    );
    assert!(matches!(
        PtaxBulletin::parse("Extra"),
        Err(ProviderError::Parse { .. })
    ));
    let kinds: Vec<PtaxBulletin> = parse_ptax(Currency::Usd, PTAX.as_bytes())
        .unwrap()
        .iter()
        .map(|q| q.bulletin)
        .collect();
    assert_eq!(
        kinds,
        [PtaxBulletin::Open, PtaxBulletin::Mid, PtaxBulletin::Close]
    );
    assert_eq!(Currency::ALL.len(), 10);
    assert_eq!(Currency::parse("EUR").unwrap(), Currency::Eur);
    assert!(Currency::parse("BRL").is_err());
}

#[tokio::test(start_paused = true)]
async fn fetch_ptax_requests_the_period_with_quoted_olinda_dates() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(PTAX.as_bytes().to_vec()));
    let p = provider(&t);
    let quotes = p
        .fetch_ptax(Currency::Usd, date(2026, 10, 27), date(2026, 10, 27), true)
        .await
        .unwrap();
    assert_eq!(quotes.len(), 3);
    let req = &t.requests()[0].url;
    assert_eq!(
        req.path(),
        "/olinda/PTAX/versao/v1/odata/CotacaoMoedaPeriodo(moeda=@moeda,dataInicial=@dataInicial,dataFinalCotacao=@dataFinalCotacao)"
    );
    let pairs: Vec<(String, String)> = req
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert!(pairs.contains(&("@moeda".into(), "'USD'".into())));
    assert!(pairs.contains(&("@dataInicial".into(), "'10-27-2026'".into())));
    assert!(pairs.contains(&("@dataFinalCotacao".into(), "'10-27-2026'".into())));
    assert!(pairs.contains(&("$filter".into(), "tipoBoletim eq 'Fechamento'".into())));
}

/// Brief PR2 test: the Focus indicator alias map round-trips (id token ↔ Olinda
/// `Indicador`), every catalog token parses as a pinned id, and a token outside the map
/// is refused as `Unsupported`, never guessed.
#[test]
fn focus_indicator_alias_map_round_trips() {
    use sentinel_core::macro_catalog::{focus_annual_series, FOCUS_ANNUAL_INDICATORS};
    use sentinel_providers::official::bcb::{
        focus_indicator_name, focus_indicator_token, FocusEntity,
    };
    let pairs = [
        ("IPCA", "IPCA"),
        ("PIB_Total", "PIB Total"),
        ("Cambio", "Câmbio"),
        ("Selic", "Selic"),
        ("IGP_M", "IGP-M"),
    ];
    assert_eq!(pairs.len(), FOCUS_ANNUAL_INDICATORS.len());
    for (token, name) in pairs {
        assert_eq!(focus_indicator_name(token), Some(name), "{token}");
        assert_eq!(focus_indicator_token(name), Some(token), "{name}");
    }
    for id in focus_annual_series(2026).unwrap() {
        let BcbSeries::Focus(focus) = BcbSeries::from_series_id(id.as_str()).unwrap() else {
            panic!("{id} is not a Focus series");
        };
        assert_eq!(focus.entity, FocusEntity::Annual);
        assert!((2026..=2028).contains(&focus.reference_year.unwrap()));
        assert_eq!(
            focus_indicator_token(&focus.indicator),
            Some(focus.token.as_str())
        );
    }
    for bad in [
        "bcb.focus.anuais.PIB Total.2027",
        "bcb.focus.anuais.IGP-M.2027",
        "bcb.focus.anuais.Divida.2027",
        "bcb.focus.anuais.IPCA.27",
        "bcb.focus.anuais.IPCA.1899",
        "bcb.focus.anuais.IPCA.",
    ] {
        let err = BcbSeries::from_series_id(bad).unwrap_err();
        assert!(matches!(err, ProviderError::Unsupported(_)), "{bad}: {err}");
    }
    // The pre-existing unpinned annual id keeps its meaning.
    let BcbSeries::Focus(old) = BcbSeries::from_series_id("bcb.focus.anuais.IPCA").unwrap() else {
        panic!("not Focus");
    };
    assert_eq!(old.reference_year, None);
}

/// SGS answers HTTP 404 ("Value(s) not found") for a window without any observation (for
/// example a window before the series starts): it is an empty window, never a failure.
#[tokio::test(start_paused = true)]
async fn sgs_404_window_is_empty() {
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 404,
        retry_after: None,
        body: br#"{"erro":{"statusCode":404,"detail":"br.gov.bcb.pec.sgs.comum.excecoes.SGSNegocioException: Value(s) not found"}}"#.to_vec(),
    });
    t.push(RawResponse::ok(
        br#"[{"data":"05/03/1999","valor":"45.00"}]"#.to_vec(),
    ));
    let p = provider(&t);
    let q = p
        .transform_query(&request("bcb.sgs.432", date(1989, 1, 1), date(1999, 3, 5)))
        .unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    assert_eq!(raw.bodies.len(), 2);
    let obs = p.parse_payload(&raw).unwrap();
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].observation_date, date(1999, 3, 5));
}

/// Issue #90: an HTTP 404 whose body does not explicitly say `Value(s) not found` is an
/// upstream error, never an empty window (a transient 404 must not leave a permanent gap).
#[tokio::test(start_paused = true)]
async fn sgs_404_without_not_found_body_is_an_error() {
    for body in [
        b"".as_slice(),
        b"<html><body>404 Not Found</body></html>",
        br#"{"erro":{"statusCode":404,"detail":"Endpoint not found"}}"#,
        br#"{"erro":{"statusCode":404,"detail":"br.gov.bcb.pec.sgs.comum.excecoes.SGSNegocioException: Series does not exist"}}"#,
        br#"{"message":"not found"}"#,
    ] {
        let t = ScriptedTransport::new();
        t.push(RawResponse {
            status: 404,
            retry_after: None,
            body: body.to_vec(),
        });
        let p = provider(&t);
        let q = p
            .transform_query(&request("bcb.sgs.432", date(1999, 3, 1), date(1999, 3, 5)))
            .unwrap();
        let err = p.extract_raw(&q).await.unwrap_err();
        assert!(
            err.to_string().contains("404"),
            "unexpected error for body {:?}: {err}",
            String::from_utf8_lossy(body)
        );
    }
}
