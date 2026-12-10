//! PersonalBB parity batch M through the real host path (`company.data`): `FDMT`, `COMP`,
//! `SEGM`, `OWNN`, `INS`, `FHLD` (brapi v2), `HDS` CVM holders and `MGMT` (CVM FRE),
//! `RELS` and `IDS` (CVM FCA + brapi / GLEIF / OpenFIGI / SEC) and `CNPJ` (BrasilAPI),
//! with the Rule D3 `as_of` cutoff and the missing-key path. Synthetic payloads only
//! (fictitious issuers, never vendor captures), served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
mod cvm_fixtures;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use cvm_fixtures::{alfa, fca_zip, win1252, zip, CNPJ_ALFA, CNPJ_ALFA_MASKED, ON, PN};
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: 2026-12-09, 15:00 in São Paulo.
const NOW: &str = "2026-12-09T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-09T17:00:00Z";

#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
    cvm: Mutex<HashMap<String, Vec<u8>>>,
}

impl Router {
    fn count(&self, needle: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|u| u.contains(needle))
            .count()
    }
}

/// `(symbol, price, longName, trailingPE, ebitda, totalDebt, totalCash, marketCap)`.
type Stock = (&'static str, f64, &'static str, f64, f64, f64, f64, f64);

const STOCKS: [Stock; 5] = [
    (
        "PETR4",
        40.0,
        "SINTETICA ALFA S.A.",
        5.0,
        200.0,
        300.0,
        100.0,
        500.0e9,
    ),
    (
        "PETR3",
        42.0,
        "SINTETICA ALFA S.A.",
        5.2,
        200.0,
        300.0,
        100.0,
        500.0e9,
    ),
    (
        "ZZCC3",
        20.0,
        "SINTETICA CC S.A.",
        -3.0,
        50.0,
        10.0,
        40.0,
        400.0e9,
    ),
    (
        "ZZDD3",
        10.0,
        "SINTETICA DD S.A.",
        8.0,
        30.0,
        60.0,
        0.0,
        50.0e9,
    ),
    (
        "ZZEE3",
        12.0,
        "SINTETICA EE S.A.",
        9.0,
        30.0,
        60.0,
        0.0,
        9.0e9,
    ),
];

fn per_symbol(symbols: &str, f: impl Fn(&Stock) -> Value) -> Vec<u8> {
    let results: Vec<Value> = symbols
        .split(',')
        .filter_map(|s| STOCKS.iter().find(|x| x.0 == s))
        .map(|x| json!({ "requestedSymbol": x.0, "data": f(x) }))
        .collect();
    json!({ "results": results }).to_string().into_bytes()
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
                .unwrap_or_default()
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body: Vec<u8> = match (host.as_str(), path.as_str()) {
            ("dados.cvm.gov.br", p) => {
                let key = p.split_once("/CIA_ABERTA/DOC/").map_or(p, |(_, k)| k);
                self.cvm.lock().unwrap().get(key).cloned().unwrap_or_default()
            }
            ("brapi.dev", "/api/v2/stocks/quote") => per_symbol(&query("symbols"), |x| {
                json!({ "regularMarketPrice": x.1, "longName": x.2, "currency": "BRL",
                        "regularMarketChangePercent": 1.5, "marketCap": x.7,
                        "regularMarketVolume": 1000 })
            }),
            ("brapi.dev", "/api/v2/stocks/statistics") => per_symbol(&query("symbols"), |x| {
                json!({ "trailingPE": x.3, "priceToBook": 1.1, "enterpriseToEbitda": 3.0,
                        "dividendYield": 0.08, "beta": 1.2, "marketCap": x.7 })
            }),
            ("brapi.dev", "/api/v2/stocks/financial-data") => per_symbol(&query("symbols"), |x| {
                json!({ "ebitda": x.4, "totalDebt": x.5, "totalCash": x.6,
                        "returnOnEquity": 0.2, "grossMargins": 0.5, "profitMargins": 0.15 })
            }),
            ("brapi.dev", "/api/quote/list") => {
                if query("search") == "PETR4" {
                    json!({ "stocks": [{ "stock": "PETR4", "sector": "Synthetic Energy",
                                         "market_cap": 500.0e9 }] })
                } else if query("sector") == "Synthetic Energy" {
                    json!({ "stocks": [
                        { "stock": "PETR4", "market_cap": 500.0e9, "volume": 9 },
                        { "stock": "ZZEE3", "market_cap": 9.0e9, "volume": 1 },
                        { "stock": "ZZCC3", "market_cap": 400.0e9, "volume": 5 },
                        { "stock": "ZZCC4F", "market_cap": 400.0e9, "volume": 50 },
                        { "stock": "ZZDD3", "market_cap": 50.0e9, "volume": 2 } ] })
                } else {
                    json!({ "stocks": [] })
                }
                .to_string()
                .into_bytes()
            }
            ("brapi.dev", "/api/v2/revenue-sources") => json!({ "results": [{
                "requestedSymbol": "PETR4", "name": "SINTETICA ALFA S.A.",
                "years": [{ "fiscalYear": 2025, "currency": "BRL", "segmentsTotal": 100.0,
                    "totalCheck": { "verified": true },
                    "segments": [
                        { "member": "Exploração", "activity": "oil.upstream",
                          "activityLabel": "Upstream", "value": 60.0, "growth": 0.1,
                          "source": { "form": "DFP", "url": "https://synthetic.example/dfp" } },
                        { "member": "Refino", "activity": "oil.refining",
                          "activityLabel": "Refining", "value": 40.0, "growth": -0.05 } ],
                    "activities": [
                        { "activity": "oil.upstream", "activityLabel": "Upstream",
                          "value": 60.0, "share": 0.6, "growth": 0.1 } ] },
                  { "fiscalYear": 2024, "currency": "BRL", "segments": [],
                    "activities": [
                        { "activity": "oil.upstream", "activityLabel": "Upstream",
                          "value": 54.5, "share": 0.55 } ] } ] }] })
            .to_string()
            .into_bytes(),
            ("brapi.dev", "/api/v2/revenue-sources/activities") => json!({ "activities": [
                { "code": "oil", "label": "Oil", "comparable": false },
                { "code": "oil.upstream", "label": "Upstream", "parent": "oil", "comparable": true } ] })
            .to_string()
            .into_bytes(),
            ("brapi.dev", "/api/v2/stocks/ownership-network") => json!({
                "root": { "id": "c1" },
                "nodes": [
                    { "id": "c1", "kind": "company", "name": "SINTETICA ALFA S.A.", "symbol": "PETR4" },
                    { "id": "g1", "kind": "government", "name": "UNIAO SINTETICA" },
                    { "id": "h1", "kind": "company", "name": "SINTETICA SUB S.A.", "symbol": "ZZDD3" } ],
                "edges": [
                    { "from": "g1", "to": "c1", "totalPercent": 36.6, "votingPercent": 50.5,
                      "isController": true, "date": "2026-05-01T00:00:00Z" },
                    { "from": "c1", "to": "h1", "totalPercent": 30.0, "isController": false } ],
                "cycles": [],
                "topControllers": [{ "name": "UNIAO SINTETICA", "kind": "government",
                    "marketValueControlled": 1.0e12, "companies": ["PETR4", "ZZDD3"] }] })
            .to_string()
            .into_bytes(),
            ("brapi.dev", "/api/v2/stocks/insider-transactions") => json!({ "results": [{ "data": {
                "companyName": "SINTETICA ALFA S.A.", "latestReportDate": "2026-11-01",
                "latestFilingDate": "2026-11-10",
                "transactions": [
                    { "transactionDate": "2026-11-05", "reportDate": "2026-11-01",
                      "roleGroup": "director", "movementType": "Compra à vista",
                      "quantity": "100", "unitPrice": "40", "volume": "4000" },
                    { "transactionDate": "2026-10-05", "reportDate": "2026-10-01",
                      "roleGroup": "board", "movementType": "Venda à vista",
                      "quantity": "50", "unitPrice": "42", "volume": "2100" },
                    { "transactionDate": "2026-10-06", "reportDate": "2026-10-01",
                      "roleGroup": "board", "movementType": "Posse",
                      "quantity": "999", "unitPrice": "0", "volume": "0" } ],
                "pagination": { "hasMore": false } } }] })
            .to_string()
            .into_bytes(),
            ("brapi.dev", "/api/v2/funds/holders") => json!({
                "asset": { "name": "SINTETICA ALFA PN" }, "referenceDate": "2026-10-31",
                "previousReferenceDate": "2026-09-30",
                "summary": { "fundsCount": 2, "buyersCount": 1, "sellersCount": 1,
                             "totalMarketValue": 3.0e6 },
                "funds": [
                    { "name": "FUNDO SINTETICO A", "cnpj": "90.000.000/0009-31",
                      "weightPercent": 12.5, "marketValue": 2.0e6, "quantity": 50000,
                      "change": { "status": "increased", "changeValue": 1.0e5 } },
                    { "name": "FUNDO SINTETICO B", "weightPercent": 1.0, "marketValue": 1.0e6,
                      "change": { "status": "decreased" } } ],
                "pagination": { "totalItems": 2 } })
            .to_string()
            .into_bytes(),
            ("brasilapi.com.br", p) if p == format!("/api/cnpj/v1/{CNPJ_ALFA}") => json!({
                "razao_social": "SINTETICA ALFA S.A.", "nome_fantasia": "ALFA",
                "descricao_situacao_cadastral": "ATIVA", "capital_social": 1000000.0,
                "cnae_fiscal": 600001, "cnae_fiscal_descricao": "Extração sintética",
                "uf": "RJ", "municipio": "RIO DE JANEIRO",
                "cnaes_secundarios": [{ "codigo": 1921700, "descricao": "Refino sintético" },
                                      { "codigo": 0, "descricao": "" }],
                "qsa": [
                    { "nome_socio": "HOLDING SINTETICA S.A.", "qualificacao_socio": "Sócio",
                      "identificador_de_socio": 1, "cnpj_cpf_do_socio": "90000000000265" },
                    { "nome_socio": "FULANO SINTETICO", "qualificacao_socio": "Diretor",
                      "identificador_de_socio": 2, "cnpj_cpf_do_socio": "***123456**",
                      "faixa_etaria": "Entre 51 a 60 anos" } ] })
            .to_string()
            .into_bytes(),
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

/// ALFA's FRE of 2026 (a holder that is an individual carries a CPF that must vanish).
fn fre_2026() -> Vec<u8> {
    let c = CNPJ_ALFA_MASKED;
    zip(&[
        (
            "fre_cia_aberta_2026.csv".to_owned(),
            win1252(&format!(
                "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\r\n\
                 {c};2026-01-01;1;SINTETICA ALFA S.A.;099901;FRE;1;2026-05-10;https://synthetic.example/1\r\n\
                 {c};2026-01-01;2;SINTETICA ALFA S.A.;099901;FRE;2;2026-06-10;https://synthetic.example/2\r\n"
            )),
        ),
        (
            "fre_cia_aberta_posicao_acionaria_2026.csv".to_owned(),
            win1252(&format!(
                "CNPJ_Companhia;Data_Referencia;Versao;ID_Acionista;Acionista;Tipo_Pessoa_Acionista;CPF_CNPJ_Acionista;ID_Acionista_Relacionado;Percentual_Acao_Ordinaria_Circulacao;Percentual_Total_Acoes_Circulacao;Acionista_Controlador\r\n\
                 {c};2026-01-01;1;1;OLD HOLDER;PJ;90.000.000/0002-65;;99;99;S\r\n\
                 {c};2026-01-01;2;1;UNIAO SINTETICA;PJ;90.000.000/0002-65;;50.5;36.6;S\r\n\
                 {c};2026-01-01;2;2;FULANO SINTETICO;PF;123.456.789-09;;6;5.5;N\r\n\
                 {c};2026-01-01;2;3;SUBHOLDER;PJ;90.000.000/0003-46;1;0;0;N\r\n"
            )),
        ),
        (
            "fre_cia_aberta_distribuicao_capital_2026.csv".to_owned(),
            win1252(&format!(
                "CNPJ_Companhia;Data_Referencia;Versao;Quantidade_Acionistas_PF;Percentual_Total_Acoes_Circulacao;Data_Ultima_Assembleia\r\n\
                 {c};2026-01-01;2;800000;63.4;2026-04-25\r\n"
            )),
        ),
        (
            "fre_cia_aberta_administrador_membro_conselho_fiscal_2026.csv".to_owned(),
            win1252(&format!(
                "CNPJ_Companhia;Data_Referencia;Versao;Orgao_Administracao;Nome;CPF;Cargo_Eletivo_Ocupado;Data_Nascimento;Percentual_Participacao_Reunioes\r\n\
                 {c};2026-01-01;2;Conselho de Administração;CICRANO SINTETICO;123.456.789-09;Presidente;1970-12-10;100\r\n\
                 {c};2026-01-01;2;Diretoria;BELTRANO SINTETICO;987.654.321-00;Diretor Presidente;1980-12-31;\r\n"
            )),
        ),
        (
            "fre_cia_aberta_membro_comite_2026.csv".to_owned(),
            win1252(&format!(
                "CNPJ_Companhia;Data_Referencia;Versao;Nome;CPF;Tipo_Comite;Cargo_Ocupado\r\n\
                 {c};2026-01-01;2;CICRANO SINTETICO;123.456.789-09;Comitê de Auditoria;Membro\r\n"
            )),
        ),
        (
            "fre_cia_aberta_remuneracao_total_orgao_2026.csv".to_owned(),
            win1252(&format!(
                "CNPJ_Companhia;Data_Referencia;Versao;Data_Inicio_Exercicio_Social;Data_Fim_Exercicio_Social;Orgao_Administracao;Numero_Membros;Numero_Membros_Remunerados;Salario;Total_Remuneracao_Orgao\r\n\
                 {c};2026-01-01;2;2025-01-01;2025-12-31;Diretoria;4;4;8000000;12000000\r\n"
            )),
        ),
    ])
}

fn router() -> Arc<Router> {
    let r = Arc::new(Router::default());
    {
        let mut cvm = r.cvm.lock().unwrap();
        cvm.insert(
            "FCA/DADOS/fca_cia_aberta_2026.zip".to_owned(),
            fca_zip(
                2026,
                &[alfa("2026-04-17", vec![(ON, "PETR3"), (PN, "PETR4")])],
            ),
        );
        cvm.insert("FRE/DADOS/fre_cia_aberta_2026.zip".to_owned(), fre_2026());
    }
    r
}

async fn boot(router: &Arc<Router>, key: bool) -> TestHost {
    let t = Setup::new(NOW).transport(router.clone()).boot().await;
    if key {
        t.unlock_with_key("brapi").await;
    } else {
        t.unlock().await;
    }
    t
}

fn req(kind: &str, symbols: &[&str], params: Value, as_of: &str) -> Value {
    json!({ "kind": kind, "symbols": symbols, "params": params, "as_of": as_of })
}

/// Asks until the background refresh is over (virtual time).
async fn settled(t: &TestHost, body: Value) -> Value {
    for _ in 0..400 {
        let resp = t
            .handle
            .call(ClientRole::Desktop, "company.data", body.clone())
            .await
            .unwrap();
        if resp["refreshing"] == json!(false) && resp["source"]["state"] != "pending" {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("company.data never settled");
}

/// The rows of a table as objects keyed by column.
fn rows(resp: &Value, table: &str) -> Vec<serde_json::Map<String, Value>> {
    let t = resp["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == table)
        .unwrap_or_else(|| panic!("no table {table}: {resp}"));
    let keys: Vec<String> = t["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["key"].as_str().unwrap().to_owned())
        .collect();
    t["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            keys.iter()
                .cloned()
                .zip(r.as_array().unwrap().iter().cloned())
                .collect()
        })
        .collect()
}

fn fact(resp: &Value, label: &str) -> Option<String> {
    resp["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["label"] == label)
        .and_then(|f| f["value"].as_str().map(str::to_owned))
}

fn live(resp: &Value) {
    assert_eq!(resp["source"]["state"], "live", "{resp}");
    assert_eq!(resp["source"]["known_at"], NOW);
    assert_eq!(resp["source"]["personal_use"], false);
}

// ---------------------------------------------------------------------------- brapi

#[tokio::test(start_paused = true)]
async fn cmd_fdmt_fundamentals_blank_negative_multiples_and_cutoff() {
    let r = router();
    let t = boot(&r, true).await;
    let resp = settled(&t, req("fdmt", &["PETR4", "ZZCC3"], json!({}), NOW)).await;
    live(&resp);
    let rs = rows(&resp, "fundamentals");
    assert_eq!(rs.len(), 2);
    assert_eq!(rs[0]["ticker"], "PETR4");
    assert_eq!(rs[0]["pe"], 5.0);
    // (300 − 100) / 200.
    assert_eq!(rs[0]["net_debt_ebitda"], 1.0);
    assert_eq!(rs[0]["change_pct"], 0.015);
    // A loss-making P/E is blank, never zero; net cash gives a negative ND/EBITDA.
    assert_eq!(rs[1]["pe"], Value::Null);
    assert!(rs[1]["net_debt_ebitda"].as_f64().unwrap() < 0.0);

    // Rule D3: a cutoff before the capture withholds the view.
    let early = t
        .handle
        .call(
            ClientRole::Desktop,
            "company.data",
            req("fdmt", &["PETR4", "ZZCC3"], json!({}), BEFORE),
        )
        .await
        .unwrap();
    assert!(early["tables"].as_array().unwrap().is_empty());
    assert_ne!(early["source"]["state"], "live");
}

#[tokio::test(start_paused = true)]
async fn cmd_fdmt_without_a_brapi_key_fetches_nothing() {
    let r = router();
    let t = boot(&r, false).await;
    let resp = settled(&t, req("fdmt", &["PETR4"], json!({}), NOW)).await;
    assert_eq!(resp["source"]["state"], "unavailable");
    assert_eq!(resp["source"]["reason"], "MISSING_CREDENTIAL");
    assert_eq!(r.count("brapi.dev"), 0);
    // Bad requests are refused before any network.
    let err = t
        .handle
        .call(
            ClientRole::Desktop,
            "company.data",
            req("fdmt", &["AAPL"], json!({}), NOW),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
}

#[tokio::test(start_paused = true)]
async fn cmd_comp_same_sector_peers_by_market_cap_and_stats() {
    let r = router();
    let t = boot(&r, true).await;
    let resp = settled(&t, req("comp", &["PETR4"], json!({ "n": "2" }), NOW)).await;
    live(&resp);
    assert_eq!(fact(&resp, "Sector").as_deref(), Some("Synthetic Energy"));
    let rs = rows(&resp, "comps");
    let tickers: Vec<&str> = rs.iter().map(|r| r["ticker"].as_str().unwrap()).collect();
    // Closest market caps first; fractional (`F`) codes are skipped.
    assert_eq!(tickers, ["PETR4", "ZZCC3", "ZZDD3"]);
    assert_eq!(rs[0]["role"], "target");
    let stats = rows(&resp, "stats");
    let pe = stats.iter().find(|s| s["metric"] == "P/E").unwrap();
    assert_eq!(pe["target"], 5.0);
    // ZZCC3's negative P/E is left out: the median is ZZDD3's 8.
    assert_eq!(pe["median"], 8.0);
    assert!((pe["premium"].as_f64().unwrap() - (5.0 / 8.0 - 1.0)).abs() < 1e-12);
}

#[tokio::test(start_paused = true)]
async fn cmd_segm_company_segments_and_activity_list() {
    let r = router();
    let t = boot(&r, true).await;
    let resp = settled(&t, req("segm", &["PETR4"], json!({}), NOW)).await;
    live(&resp);
    let segs = rows(&resp, "segments");
    assert_eq!(segs.len(), 2);
    assert_eq!(segs[0]["member"], "Exploração");
    assert_eq!(segs[0]["url"], "https://synthetic.example/dfp");
    assert_eq!(rows(&resp, "activities").len(), 2);
    assert_eq!(
        fact(&resp, "Check").as_deref(),
        Some("matches total revenue")
    );

    let list = settled(&t, req("segm", &[], json!({ "mode": "list" }), NOW)).await;
    let acts = rows(&list, "activities_tree");
    assert_eq!(acts[1]["level"], 2.0);
    assert_eq!(acts[1]["comparable"], true);
}

#[tokio::test(start_paused = true)]
async fn cmd_ownn_network_levels_and_market_controllers() {
    let r = router();
    let t = boot(&r, true).await;
    let resp = settled(&t, req("ownn", &["PETR4"], json!({ "depth": "2" }), NOW)).await;
    live(&resp);
    let nodes = rows(&resp, "nodes");
    let level = |id: &str| nodes.iter().find(|n| n["id"] == id).unwrap()["level"].clone();
    assert_eq!(level("c1"), 0.0);
    assert_eq!(level("g1"), -1.0);
    assert_eq!(level("h1"), 1.0);
    let edges = rows(&resp, "edges");
    assert_eq!(edges[0]["from_name"], "UNIAO SINTETICA");
    assert_eq!(edges[0]["voting_pct"], 0.505);
    assert_eq!(edges[0]["controller"], true);

    let mkt = settled(&t, req("ownn", &[], json!({ "mode": "mkt" }), NOW)).await;
    let ctl = rows(&mkt, "controllers");
    assert_eq!(ctl[0]["count"], 2.0);
}

#[tokio::test(start_paused = true)]
async fn cmd_ins_insider_trades_sums_and_other_movements() {
    let r = router();
    let t = boot(&r, true).await;
    let resp = settled(&t, req("ins", &["PETR4"], json!({ "months": "12" }), NOW)).await;
    live(&resp);
    assert!(r.count("startDate=2025-12-09") >= 1);
    assert_eq!(rows(&resp, "trades").len(), 3);
    assert_eq!(fact(&resp, "Buys").as_deref(), Some("1"));
    assert_eq!(fact(&resp, "Sells").as_deref(), Some("1"));
    assert_eq!(fact(&resp, "Net value").as_deref(), Some("1900"));
    let monthly = rows(&resp, "monthly");
    assert_eq!(monthly[0]["month"], "2026-11");
    let roles = rows(&resp, "by_role");
    assert!(roles
        .iter()
        .any(|r| r["role_group"] == "Executive officers"));
}

#[tokio::test(start_paused = true)]
async fn cmd_fhld_fund_holders_weights_as_fractions() {
    let r = router();
    let t = boot(&r, true).await;
    let resp = settled(&t, req("fhld", &["PETR4"], json!({}), NOW)).await;
    live(&resp);
    let funds = rows(&resp, "funds");
    assert_eq!(funds.len(), 2);
    assert_eq!(funds[0]["weight"], 0.125);
    assert_eq!(funds[0]["change"], "increased");
    assert_eq!(fact(&resp, "Funds").as_deref(), Some("2"));
}

// ------------------------------------------------------------------------------ CVM

#[tokio::test(start_paused = true)]
async fn cmd_hds_cvm_holders_latest_version_free_float_and_no_cpf() {
    let r = router();
    let t = boot(&r, false).await;
    let resp = settled(&t, req("holders", &["PETR4"], json!({}), NOW)).await;
    live(&resp);
    assert_eq!(fact(&resp, "FRE version").as_deref(), Some("2"));
    assert_eq!(
        fact(&resp, "Controller").as_deref(),
        Some("UNIAO SINTETICA")
    );
    assert_eq!(fact(&resp, "Free float").as_deref(), Some("63.40%"));
    let hs = rows(&resp, "holders");
    assert_eq!(hs.len(), 3);
    assert_eq!(hs[0]["name"], "UNIAO SINTETICA");
    assert_eq!(hs[0]["on_pct"], 0.505);
    assert_eq!(hs[0]["cnpj"], "90.000.000/0002-65");
    assert_eq!(hs[1]["cnpj"], Value::Null);
    assert_eq!(hs[2]["via"], "UNIAO SINTETICA");
    assert!(!resp.to_string().contains("123.456.789"));
}

#[tokio::test(start_paused = true)]
async fn cmd_mgmt_managers_ages_committees_and_pay_without_cpf() {
    let r = router();
    let t = boot(&r, false).await;
    let resp = settled(&t, req("mgmt", &["PETR4"], json!({}), NOW)).await;
    live(&resp);
    let m = rows(&resp, "managers");
    assert_eq!(m.len(), 2);
    assert_eq!(m[0]["age"], 55.0);
    assert_eq!(m[0]["attendance"], 1.0);
    assert_eq!(m[1]["age"], 45.0);
    assert_eq!(
        rows(&resp, "committees")[0]["committee"],
        "Comitê de Auditoria"
    );
    let pay = rows(&resp, "pay");
    assert_eq!(pay[0]["per_member"], 3_000_000.0);
    let text = resp.to_string();
    assert!(!text.contains("123.456.789") && !text.contains("1970-12-10"));
}

#[tokio::test(start_paused = true)]
async fn cmd_rels_listed_classes_prices_and_adrs() {
    let r = router();
    let t = boot(&r, true).await;
    let resp = settled(&t, req("rels", &["PETR4"], json!({}), NOW)).await;
    live(&resp);
    let secs = rows(&resp, "securities");
    assert_eq!(secs.len(), 2);
    assert_eq!(secs[0]["ticker"], "PETR3");
    assert_eq!(secs[1]["price"], 40.0);
    assert!((secs[1]["vs_on"].as_f64().unwrap() - (40.0 / 42.0 - 1.0)).abs() < 1e-12);
    let adrs = rows(&resp, "adrs");
    assert_eq!(adrs.len(), 2);
    let pbr_a = adrs.iter().find(|a| a["adr"] == "PBR-A").unwrap();
    assert_eq!(pbr_a["implied"], 80.0);
}

#[tokio::test(start_paused = true)]
async fn cmd_ids_identifiers_from_fca_and_degraded_lookups() {
    let r = router();
    let t = boot(&r, false).await;
    let resp = settled(&t, req("ids", &["PETR4"], json!({}), NOW)).await;
    live(&resp);
    let ids = rows(&resp, "identifiers");
    let has = |scheme: &str, value: &str| {
        ids.iter()
            .any(|r| r["scheme"] == scheme && r["value"] == value)
    };
    assert!(has("CNPJ", CNPJ_ALFA_MASKED));
    assert!(has("CVM code", "099901"));
    assert!(has("B3 ticker", "PETR3") && has("B3 ticker", "PETR4"));
    assert!(has("NYSE ADR", "PBR"));
    // GLEIF and OpenFIGI answer nothing here; the SEC contact is not set: notes only.
    let notes = resp["notes"].to_string();
    assert!(notes.contains("SEC contact"));
    // A CNPJ subject works too.
    let by_cnpj = settled(&t, req("ids", &[CNPJ_ALFA], json!({}), NOW)).await;
    assert_eq!(by_cnpj["title"], "SINTETICA ALFA S.A.");
}

#[tokio::test(start_paused = true)]
async fn cmd_cnpj_registry_record_without_individual_tax_numbers() {
    let r = router();
    let t = boot(&r, false).await;
    let resp = settled(&t, req("cnpj", &["PETR4"], json!({}), NOW)).await;
    live(&resp);
    assert_eq!(resp["title"], "SINTETICA ALFA S.A.");
    assert_eq!(fact(&resp, "Status").as_deref(), Some("ATIVA"));
    assert_eq!(rows(&resp, "cnaes").len(), 1);
    let q = rows(&resp, "partners");
    assert_eq!(q[0]["cnpj"], "90.000.000/0002-65");
    assert_eq!(q[1]["cnpj"], Value::Null);
    assert_eq!(q[1]["type"], "Individual");
    assert!(!resp.to_string().contains("123456"));
    assert_eq!(r.count("brasilapi.com.br"), 1);
}
