//! PersonalBB parity batch N through the real host path (`market.board`): `ATTN`,
//! `BANKS`, `CO2`, `SETOR`, `GOVC`, `RATG` and `MNA`, with keys in the vault or not and
//! the Rule D3 `as_of` cutoff. Synthetic payloads only (fictitious issuers and figures,
//! never real vendor captures), served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "cvm_fixtures/mod.rs"]
mod cvm_fixtures;

use std::sync::{Arc, Mutex};

use common::*;
use cvm_fixtures::{alfa, fca_zip, win1252, zip, CNPJ_ALFA, ON, PN};
use sentinel_core::shp1::{BinarySecretReq, ClientRole};
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Thursday 2026-12-10, 18:00 UTC.
const NOW: &str = "2026-12-10T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-10T17:00:00Z";

#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
}

impl Router {
    fn urls(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn count(&self, needle: &str) -> usize {
        self.urls().iter().filter(|u| u.contains(needle)).count()
    }
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        self.seen.lock().unwrap().push(url.to_string());
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body: Vec<u8> = match host.as_str() {
            "wikimedia.org" => pageviews(&path),
            "www3.bcb.gov.br" => ifdata(&path, query("nomeArquivo")),
            "api.climatetrace.org" => climate(&path),
            "pncp.gov.br" => PNCP.as_bytes().to_vec(),
            "dados.cvm.gov.br" => cvm(&path),
            "sistemaswebb3-listados.b3.com.br" => b3_portfolio(&path),
            "brapi.dev" if path.starts_with("/api/quote/") => {
                brapi_quotes(path.trim_start_matches("/api/quote/"))
            }
            _ => Vec::new(),
        };
        Box::pin(async move {
            if body.is_empty() {
                Ok(RawResponse {
                    status: 404,
                    retry_after: None,
                    body: b"{}".to_vec(),
                })
            } else {
                Ok(RawResponse::ok(body))
            }
        })
    }
}

// ------------------------------------------------------------- synthetic payloads

/// 100 views a day, 400 over the last 7 days of the window (a spike).
fn pageviews(path: &str) -> Vec<u8> {
    let parts: Vec<&str> = path.rsplit('/').take(2).collect();
    let day = |s: &str| {
        jiff::civil::Date::new(
            s[..4].parse().unwrap(),
            s[4..6].parse().unwrap(),
            s[6..8].parse().unwrap(),
        )
        .unwrap()
    };
    let (start, end) = (day(parts[1]), day(parts[0]));
    let mut items = Vec::new();
    let mut d = start;
    while d <= end {
        let late = (end - d).get_days() < 7;
        items.push(json!({
            "timestamp": format!("{:04}{:02}{:02}00", d.year(), d.month(), d.day()),
            "views": if late { 400 } else { 100 },
        }));
        d = d.tomorrow().unwrap();
    }
    serde_json::to_vec(&json!({ "items": items })).unwrap()
}

/// One quarter (2025-06) of the 2025–2030 era; Itaú's prudential conglomerate only.
fn ifdata(path: &str, file: Option<String>) -> Vec<u8> {
    if path.ends_with("/relatorios2025a2030") {
        return br#"[{"dt":202506,"files":[{"f":"x/dados202506_1.json"},{"f":"x/dados202506_3.json"},{"f":"x/dados202506_5.json"}]}]"#.to_vec();
    }
    if path.ends_with("/relatorios2000a2024") {
        return b"[]".to_vec();
    }
    match file.as_deref() {
        Some("x/dados202506_1.json") => serde_json::to_vec(&json!({ "values": [
            { "e": 1_000_080_099_i64, "v": [
                { "i": 140_220, "v": 3_000_000_000.0 }, { "i": 141_873, "v": 1_200_000_000.0 },
                { "i": 140_246, "v": 200_000_000.0 }, { "i": 141_870, "v": 20_000_000.0 },
                { "i": 79664, "v": 0.15 }, { "i": 24454, "v": 1_000.0 }, { "i": 148_834, "v": 30.0 } ] } ] }))
        .unwrap(),
        Some(_) => br#"{"values":[]}"#.to_vec(),
        None => Vec::new(),
    }
}

/// Vale's reviewed owner holds two assets; 2024 is their latest year.
fn climate(path: &str) -> Vec<u8> {
    let v = match path {
        "/v6/search/results/owner/E100001000480" => json!([11, 12]),
        "/v6/assets/11" => json!({ "Id": 11, "Name": "Mina Sintética", "Country": "BRA",
            "Sector": "iron-mining", "Owners": [{ "CompanyId": "E100001000480", "CompanyName": "Vale SA" }],
            "EmissionsDetails": [{ "Gas": "co2e_100yr", "Year": 2024, "EmissionsQuantity": 3_000_000.0 }] }),
        "/v6/assets/12" => json!({ "Id": 12, "Name": "Pelotização Sintética", "Country": "CAN",
            "Sector": "steel", "Owners": [{ "CompanyId": "E100001000480", "CompanyName": "Vale SA" }],
            "EmissionsDetails": [{ "Gas": "co2e_100yr", "Year": 2024, "EmissionsQuantity": 1_000_000.0 }] }),
        _ => return Vec::new(),
    };
    serde_json::to_vec(&v).unwrap()
}

/// Two contracts of ALFA's root (one in force) and one of another supplier.
const PNCP: &str = r#"{"total":3,"items":[
 {"numero_controle_pncp":"C1","fornecedor_ni":"90000000000184","orgao_nome":"Ministério Sintético","esfera_nome":"Federal","uf":"DF",
  "description":"Serviços sintéticos","valor_global":1500000000,"data_assinatura":"2026-06-01T00:00:00","data_fim_vigencia":"2027-06-01","item_url":"/contratos/C1"},
 {"numero_controle_pncp":"C2","fornecedor_ni":"90000000000265","orgao_nome":"Prefeitura Sintética","esfera_nome":"Municipal","uf":"RJ",
  "description":"Obra sintética","valor_global":500000000,"data_assinatura":"2024-01-10T00:00:00","data_fim_vigencia":"2025-01-10"},
 {"numero_controle_pncp":"C3","fornecedor_ni":"11111111000191","orgao_nome":"Outro","valor_global":9}]}"#;

const IPE_HEADER: &str = "CNPJ_Companhia;Nome_Companhia;Codigo_CVM;Data_Referencia;Categoria;Tipo;Especie;Assunto;Data_Entrega;Tipo_Apresentacao;Protocolo_Entrega;Versao;Link_Download\r\n";

/// ALFA's IPE of 2026: a rating report, a rating press release, an OPA and a rating
/// report delivered after `NOW` (never shown).
fn ipe_2026() -> Vec<u8> {
    let row = |cat: &str, tipo: &str, assunto: &str, day: &str, proto: &str| {
        format!(
            "90.000.000/0001-84;SINTETICA ALFA S.A.;99901;{day};{cat};{tipo};;{assunto};{day};AP - Apresentação;{proto};1;https://synthetic.example/ipe/{proto}\r\n"
        )
    };
    let mut csv = IPE_HEADER.to_owned();
    csv.push_str(&row(
        "Relatório de Agência de Rating",
        "",
        "Relatório Fitch Ratings",
        "2026-11-20",
        "P1",
    ));
    csv.push_str(&row(
        "Comunicado ao Mercado",
        "Outros Comunicados",
        "Moody's eleva a nota de crédito",
        "2026-10-02",
        "P2",
    ));
    csv.push_str(&row(
        "Fato Relevante",
        "",
        "Oferta pública de aquisição de ações da Sintética Beta",
        "2026-12-01",
        "P3",
    ));
    csv.push_str(&row(
        "Relatório de Agência de Rating",
        "",
        "Relatório S&P",
        "2026-12-11",
        "P4",
    ));
    zip(&[("ipe_cia_aberta_2026.csv".to_owned(), win1252(&csv))])
}

fn cvm(path: &str) -> Vec<u8> {
    match path {
        "/dados/CIA_ABERTA/DOC/FCA/DADOS/fca_cia_aberta_2026.zip" => fca_zip(
            2026,
            &[alfa("2026-04-17", vec![(ON, "PETR3"), (PN, "PETR4")])],
        ),
        "/dados/CIA_ABERTA/DOC/IPE/DADOS/ipe_cia_aberta_2026.zip" => ipe_2026(),
        _ => Vec::new(),
    }
}

/// IBrA of the day: two banks (AAAA in two classes), an insurer and a utility.
fn b3_portfolio(path: &str) -> Vec<u8> {
    assert!(path.contains("/GetPortfolioDay/"));
    serde_json::to_vec(&json!({ "page": { "totalPages": 1 }, "results": [
        { "cod": "AAAA3", "asset": "BANCO ALFA", "part": "0,500", "segment": "Financ e Outros/Bancos" },
        { "cod": "AAAA4", "asset": "BANCO ALFA", "part": "2,000", "segment": "Financ e Outros/Bancos" },
        { "cod": "BBBB3", "asset": "BANCO BETA", "part": "1,000", "segment": "Financ e Outros/Bancos" },
        { "cod": "CCCC3", "asset": "SEGUROS GAMA", "part": "0,800", "segment": "Financ e Outros/Seguros" },
        { "cod": "DDDD3", "asset": "ENERGIA DELTA", "part": "1,200", "segment": "Utilidade Públ./Energia" } ] }))
    .unwrap()
}

/// P/E, P/VP and ROE of each asked ticker (cheap to expensive: AAAA4, BBBB3, CCCC3).
fn brapi_quotes(list: &str) -> Vec<u8> {
    let rows: Vec<Value> = list
        .split(',')
        .filter_map(|t| {
            let (pe, pvp, roe) = match t {
                "AAAA4" => (5.0, 1.0, 0.20),
                "BBBB3" => (10.0, 2.0, 0.15),
                "CCCC3" => (20.0, 3.5, 0.10),
                "DDDD3" => (8.0, 1.2, 0.12),
                _ => return None,
            };
            Some(json!({ "symbol": t, "longName": format!("{t} Sintética"), "regularMarketPrice": 10.0,
                "marketCap": 50_000_000_000.0, "priceEarnings": pe,
                "defaultKeyStatistics": { "priceToBook": pvp, "dividendYield": 4.0 },
                "financialData": { "returnOnEquity": roe } }))
        })
        .collect();
    serde_json::to_vec(&json!({ "results": rows })).unwrap()
}

// --------------------------------------------------------------------- host helpers

async fn boot(router: &Arc<Router>, brapi_key: bool) -> TestHost {
    let t = Setup::new(NOW).transport(router.clone()).boot().await;
    if brapi_key {
        t.unlock_with_key("brapi").await;
    }
    t
}

async fn call(t: &TestHost, op: &str, body: Value) -> Value {
    t.handle.call(ClientRole::Desktop, op, body).await.unwrap()
}

/// Asks until the background refreshes are over (virtual time).
async fn settled(t: &TestHost, body: Value) -> Value {
    for _ in 0..600 {
        let resp = call(t, "market.board", body.clone()).await;
        if resp["refreshing"] == json!(false) && resp["source"]["state"] != "pending" {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("market.board never settled: {body}");
}

fn board(name: &str, key: &str, params: Value, as_of: &str) -> Value {
    json!({ "board": name, "key": key, "params": params, "as_of": as_of })
}

async fn get(t: &TestHost, name: &str, key: &str, params: Value) -> Value {
    settled(t, board(name, key, params, NOW)).await
}

fn table<'a>(resp: &'a Value, name: &str) -> &'a Value {
    resp["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("no table {name} in {resp}"))
}

fn col<'a>(resp: &'a Value, name: &str, col: &str) -> &'a Vec<Value> {
    let c = table(resp, name)["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == col)
        .unwrap_or_else(|| panic!("no column {col} in {name}"));
    c.get("num")
        .or_else(|| c.get("text"))
        .and_then(Value::as_array)
        .unwrap()
}

fn row_of(resp: &Value, name: &str, key_col: &str, key: &str) -> usize {
    col(resp, name, key_col)
        .iter()
        .position(|v| v == key)
        .unwrap_or_else(|| panic!("no {key} in {name}"))
}

fn close(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() < 1e-6)
}

// -------------------------------------------------------------------------- ATTN

#[tokio::test(start_paused = true)]
async fn cmd_attn_views_of_a_curated_article_flag_a_spike() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = get(&t, "attn", "PETR4", json!({ "days": "60" })).await;
    assert_eq!(resp["source"]["source"], "wikimedia");
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["notes"]["article"], "Petrobras");
    assert_eq!(resp["notes"]["mapping"], "curated");
    assert_eq!(resp["notes"]["spike"], "YES");
    let views = col(&resp, "views", "views");
    assert_eq!(views.len(), 60);
    assert!(close(views.last().unwrap(), 400.0));
    // The last day is yesterday (UTC).
    assert_eq!(col(&resp, "views", "day").last().unwrap(), "2026-12-09");
    assert!(router.count("/en.wikipedia/all-access/user/Petrobras/daily/") >= 1);
}

#[tokio::test(start_paused = true)]
async fn cmd_attn_unmapped_ticker_is_not_covered_and_the_basket_ranks() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let none = call(&t, "market.board", board("attn", "ZZZZ3", json!({}), NOW)).await;
    assert_eq!(none["source"]["reason"], "NOT_COVERED");
    assert_eq!(router.count("wikimedia.org"), 0);
    let rank = get(&t, "attn", "*", json!({})).await;
    assert!(col(&rank, "rank", "ticker").len() >= 5);
    assert!(col(&rank, "rank", "spike").iter().all(|s| s == "SPIKE"));
}

// ------------------------------------------------------------------------- BANKS

#[tokio::test(start_paused = true)]
async fn cmd_banks_latest_quarter_ratios_from_ifdata() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = get(&t, "banks", "*", json!({})).await;
    assert_eq!(resp["source"]["source"], "bcb_ifdata");
    assert_eq!(resp["notes"]["period"], "202506");
    let i = row_of(&resp, "banks", "ticker", "ITUB4");
    assert!(close(&col(&resp, "banks", "assets")[i], 3.0));
    assert!(close(&col(&resp, "banks", "npl_proxy")[i], 3.0));
    assert!(close(&col(&resp, "banks", "basel")[i], 15.0));
    let one = get(&t, "banks", "ITUB4", json!({})).await;
    assert_eq!(one["notes"]["name"], "Itaú");
    let other = call(&t, "market.board", board("banks", "PETR4", json!({}), NOW)).await;
    assert_eq!(other["source"]["reason"], "NOT_COVERED");
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("banks", "*", json!({ "period": "202505" }), NOW),
        )
        .await;
    assert!(bad.is_err());
}

// --------------------------------------------------------------------------- CO2

#[tokio::test(start_paused = true)]
async fn cmd_co2_reviewed_owner_assets_by_sector_and_country() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = get(&t, "co2", "VALE3", json!({})).await;
    assert_eq!(resp["source"]["source"], "climate_trace");
    assert_eq!(resp["source"]["state"], "live");
    let names = col(&resp, "assets", "asset");
    assert_eq!(names.len(), 2);
    assert!(names.contains(&json!("Mina Sintética")));
    assert!(router.count("/search/results/owner/E100001000480") >= 1);
    // A root outside the reviewed table is never guessed.
    let none = call(&t, "market.board", board("co2", "ZZZZ3", json!({}), NOW)).await;
    assert_ne!(none["source"]["state"], "live");
    assert_eq!(router.count("/search?"), 0);
}

// ------------------------------------------------------------------------- SETOR

#[tokio::test(start_paused = true)]
async fn cmd_setor_sector_multiples_ranking_and_fit() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let list = get(&t, "setor", "*", json!({})).await;
    assert_eq!(list["source"]["source"], "b3_index");
    let fin = row_of(&list, "sectors", "id", "fin");
    // One class per company: AAAA4 (larger weight) stands for AAAA.
    assert!(close(&col(&list, "sectors", "count")[fin], 3.0));
    let resp = get(&t, "setor", "BBBB3", json!({})).await;
    assert_eq!(resp["source"]["source"], "brapi");
    assert_eq!(resp["notes"]["sector_id"], "fin");
    assert_eq!(resp["notes"]["highlight"], "BBBB3");
    assert_eq!(
        *col(&resp, "members", "ticker"),
        vec![json!("AAAA4"), json!("BBBB3"), json!("CCCC3")]
    );
    let a = row_of(&resp, "members", "ticker", "AAAA4");
    assert!(close(&col(&resp, "members", "rank")[a], 1.0));
    assert!(close(&col(&resp, "members", "roe")[a], 20.0));
    assert_eq!(
        col(&resp, "members", "highlight")[row_of(&resp, "members", "ticker", "BBBB3")],
        "YES"
    );
    let med = row_of(&resp, "boxes", "multiple", "pe");
    assert!(close(&col(&resp, "boxes", "median")[med], 10.0));
    assert_eq!(resp["notes"]["fit_n"], "3");
    assert_eq!(router.count("/api/quote/AAAA4,BBBB3,CCCC3"), 1);
    // By sector name too.
    let util = get(&t, "setor", "utilities", json!({})).await;
    assert_eq!(*col(&util, "members", "ticker"), vec![json!("DDDD3")]);
    let unknown = get(&t, "setor", "ZZZZ9", json!({})).await;
    assert_eq!(unknown["source"]["reason"], "NOT_LISTED");
}

#[tokio::test(start_paused = true)]
async fn cmd_setor_without_the_brapi_key_lists_members_only() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = get(&t, "setor", "fin", json!({})).await;
    assert_eq!(resp["source"]["state"], "unavailable");
    assert_eq!(col(&resp, "members", "ticker").len(), 3);
    assert!(col(&resp, "members", "pe").iter().all(Value::is_null));
    assert_eq!(router.count("brapi.dev"), 0);
}

// -------------------------------------------------------------------------- GOVC

#[tokio::test(start_paused = true)]
async fn cmd_govc_contracts_of_a_supplier_root() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = get(&t, "govc", CNPJ_ALFA, json!({})).await;
    assert_eq!(resp["source"]["source"], "pncp");
    assert_eq!(resp["notes"]["contracts"], "2");
    assert_eq!(resp["notes"]["in_force"], "1");
    assert_eq!(col(&resp, "contracts", "agency")[0], "Ministério Sintético");
    // A ticker goes through the issuer's FCA link.
    let by_ticker = get(&t, "govc", "PETR4", json!({})).await;
    assert_eq!(by_ticker["notes"]["cnpj"], CNPJ_ALFA);
    assert_eq!(by_ticker["notes"]["name"], "SINTETICA ALFA S.A.");
}

// -------------------------------------------------------------------------- RATG

#[tokio::test(start_paused = true)]
async fn cmd_ratg_rating_filings_hide_later_deliveries() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = get(&t, "ratg", "PETR4", json!({})).await;
    assert_eq!(resp["source"]["source"], "cvm_ipe");
    assert_eq!(resp["notes"]["reports"], "2");
    assert_eq!(
        *col(&resp, "reports", "match"),
        vec![json!("type"), json!("subject")]
    );
    assert_eq!(col(&resp, "reports", "agency")[0], "Fitch Ratings");
    let only = get(&t, "ratg", "PETR4", json!({ "only": "reports" })).await;
    assert_eq!(only["notes"]["reports"], "1");
    // Rule D3: a cutoff before the capture shows nothing.
    let early = call(
        &t,
        "market.board",
        board("ratg", "PETR4", json!({}), BEFORE),
    )
    .await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
}

// --------------------------------------------------------------------------- MNA

async fn put_secret(t: &TestHost, provider: &str, key_name: &str, value: &str) {
    let payload = secret_payload(&BinarySecretReq::PutSecret {
        provider_id: provider,
        key_name,
        secret: value.as_bytes(),
    });
    t.handle
        .call_secret(ClientRole::Desktop, &payload)
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn cmd_mna_brazil_opa_from_ipe_and_us_needs_the_user_agent() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let br = get(&t, "mna", "*", json!({ "market": "BR" })).await;
    assert_eq!(br["source"]["source"], "cvm_ipe");
    assert_eq!(*col(&br, "deals", "type"), vec![json!("opa")]);
    assert_eq!(col(&br, "deals", "conf")[0], "high");
    assert_eq!(col(&br, "deals", "target")[0], "SINTETICA ALFA S.A.");
    let mine = get(&t, "mna", "PETR4", json!({ "market": "BR" })).await;
    assert_eq!(mine["notes"]["deals"], "1");
    let all = get(&t, "mna", "*", json!({})).await;
    assert!(all["notes"]["scan"]
        .as_str()
        .unwrap()
        .contains("US: VAULT_LOCKED"));
    assert_eq!(router.count("efts.sec.gov"), 0);
    t.unlock().await;
    put_secret(
        &t,
        "sec_edgar",
        "user_agent",
        "SentinelTest fixtures-ops@sentinel-terminal.dev",
    )
    .await;
    let _ = call(
        &t,
        "market.board",
        board("mna", "*", json!({ "market": "US", "days": "7" }), NOW),
    )
    .await;
    for _ in 0..50 {
        if router.count("efts.sec.gov") > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(router.count("efts.sec.gov") > 0);
}

// ----------------------------------------------------------------------- generic

#[tokio::test(start_paused = true)]
async fn cmd_board_n_rejects_an_unknown_board() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("nope", "*", json!({}), NOW),
        )
        .await;
    assert!(bad.is_err());
}
