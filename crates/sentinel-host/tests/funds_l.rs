//! PersonalBB parity batch L (funds and FIIs) through the real host path: `market.funds`
//! over a fake transport serving synthetic brapi Pro v2, B3 and CVM Dados Abertos
//! payloads (fictitious funds, no copied vendor data): `FII`, `FIIS`, `FUND`, `FUNDS`,
//! `FSCR`, `FCOMP`, `ICOMP`, `CROWD` (brapi, keyed), `MEMB` (B3, keyless) and `FIIM`,
//! `FFLOW` (CVM files, keyless).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now": Thursday 2026-12-10, mid-session in São Paulo.
const NOW: &str = "2026-12-10T15:00:00Z";
/// A cutoff before any capture.
const BEFORE: &str = "2026-12-10T14:00:00Z";

// ------------------------------------------------------------------ fixtures

fn fii_indicators() -> Value {
    json!({ "fiis": [{
        "symbol": "ALFA11", "name": "FII ALFA LOGISTICA", "cnpj": "11111111000111",
        "segmentoAtuacao": "Logística", "segmentType": "tijolo", "tipoGestao": "Ativa",
        "administratorName": "ADMIN DTVM", "asOfDate": "2026-10-01 00:00:00+00",
        "price": 100.0, "navPerShare": 125.0, "priceToNav": 0.8, "dividendYield12m": 0.1,
        "dividendYield1m": 0.008, "monthlyReturn": 0.01, "totalInvestors": 1000,
        "sharesOutstanding": 1_000_000, "equity": 125_000_000.0, "totalAssets": 130_000_000.0
    }]})
}

fn fii_dividends() -> Value {
    json!({ "dividends": [
        { "symbol": "ALFA11", "label": "RENDIMENTO", "lastDatePrior": "2026-10-30T03:00:00.000Z",
          "paymentDate": "2026-11-14T03:00:00.000Z", "rate": 1.0, "relatedTo": "Outubro" },
        { "symbol": "ALFA11", "label": "RENDIMENTO", "lastDatePrior": "2026-09-30T03:00:00.000Z",
          "paymentDate": "2026-10-14T03:00:00.000Z", "rate": 0.9, "relatedTo": "Setembro" },
        { "symbol": "ALFA11", "label": "AMORTIZAÇÃO", "lastDatePrior": "2026-09-30T03:00:00.000Z",
          "paymentDate": "2026-10-20T03:00:00.000Z", "rate": 5.0 },
        { "symbol": "ALFA11", "label": "RENDIMENTO", "lastDatePrior": "2025-10-30T03:00:00.000Z",
          "paymentDate": "2025-11-14T03:00:00.000Z", "rate": 0.8 }
    ]})
}

fn fii_history() -> Value {
    json!({ "history": [
        { "symbol": "ALFA11", "referenceDate": "2026-09-01 00:00:00+00", "price": 98.0,
          "navPerShare": 124.0, "priceToNav": 0.79, "dividendYield12m": 0.098 },
        { "symbol": "ALFA11", "referenceDate": "2026-10-01 00:00:00+00", "price": 100.0,
          "navPerShare": 125.0, "priceToNav": 0.8, "dividendYield12m": 0.1 }
    ]})
}

fn fii_properties() -> Value {
    json!({ "fiis": [{
        "symbol": "ALFA11", "referenceDate": "2026-09-30",
        "summary": { "count": 2, "totalArea": 3000.0, "vacancyRate": 0.05 },
        "properties": [
            { "name": "Galpão A", "propertyClass": "Imóveis para renda acabados", "area": 2000.0,
              "vacancyRate": 0.0, "delinquencyRate": 0.0, "revenueShare": 0.7 },
            { "name": "Galpão B", "area": 1000.0, "vacancyRate": 0.15, "revenueShare": 0.3 }
        ]
    }]})
}

fn fii_list(page: u32) -> Value {
    let rows = if page == 1 {
        json!([
            { "symbol": "ALFA11", "name": "FII ALFA", "segmentType": "tijolo", "segmentoAtuacao": "Logística",
              "price": 100.0, "navPerShare": 125.0, "priceToNav": 0.8, "dividendYield12m": 0.10, "totalInvestors": 1000 },
            { "symbol": "BETA11", "name": "FII BETA", "segmentType": "papel", "segmentoAtuacao": "Títulos",
              "price": 9.5, "navPerShare": 9.0, "priceToNav": 1.05, "dividendYield12m": 0.13, "totalInvestors": 5000 }
        ])
    } else {
        json!([
            { "symbol": "GAMA11", "name": "FII GAMA", "segmentType": "papel", "segmentoAtuacao": "Títulos",
              "price": 80.0, "navPerShare": 95.0, "priceToNav": 0.84, "dividendYield12m": 0.12, "totalInvestors": 300 }
        ])
    };
    json!({ "fiis": rows, "pagination": { "page": page, "hasNextPage": page == 1 } })
}

fn funds_indicators() -> Value {
    json!({ "funds": [{
        "symbol": "DELT11", "cnpj": "22222222000122", "name": "DELTA FIAGRO", "assetType": "fiagro",
        "asOfDate": "2026-10-01T00:00:00.000Z", "price": 6.5, "priceDate": "2026-12-09T03:00:00.000Z",
        "navPerShare": 9.0, "priceToNav": 0.7222, "equity": 400_000_000.0, "totalInvestors": 90000,
        "monthlyReturn": 0.68, "patrimonialMonthlyReturn": -0.25, "dividendYieldMonthly": 0.93
    }]})
}

fn funds_registry() -> Value {
    json!({ "funds": [{
        "symbol": "DELT11", "cnpj": "22222222000122", "name": "DELTA FIAGRO", "assetType": "fiagro",
        "cvmClassification": "FIAGRO", "administratorName": "ADMIN SA", "managerName": "GESTORA DELTA",
        "status": "active", "fees": { "totalFeePercent": 1.2, "adminFeePercent": 1.0 }
    }], "pagination": { "hasNextPage": false } })
}

fn funds_list_fiagro() -> Value {
    json!({ "funds": [
        { "symbol": "DELT11", "cnpj": "22222222000122", "name": "DELTA FIAGRO", "assetType": "fiagro",
          "managerName": "GESTORA DELTA", "price": 6.5, "navPerShare": 9.0, "priceToNav": 0.72, "equity": 4.0e8,
          "fees": { "totalFeePercent": 1.2 } },
        { "symbol": "EPSI11", "cnpj": "33333333000133", "name": "EPSILON FIAGRO", "assetType": "fiagro",
          "price": 10.0, "navPerShare": 10.0, "priceToNav": 1.0 },
        { "symbol": null, "cnpj": "44444444000144", "name": "ZETA FIAGRO SEM TICKER", "assetType": "fiagro" }
    ], "pagination": { "hasNextPage": false } })
}

fn screener() -> Value {
    json!({ "results": [{
        "symbol": "BETA11", "name": "FII BETA", "fund": { "type": "fii", "segmentType": "papel", "managerName": "GESTORA B" },
        "quote": { "lastPrice": 9.5, "changePercent": -1.11, "volume": 1000 },
        "metrics": { "dividendYield": 0.13, "priceToNav": 1.05, "totalFeePercent": 1.0, "averageDailyTradedValue": 5.0e6 }
    }], "pagination": { "totalItems": 1 } })
}

fn holdings() -> Value {
    json!({ "funds": [{
        "symbol": "INDX11", "cnpj": "55555555000155", "name": "ETF INDICE", "assetType": "etf",
        "referenceDate": "2026-10-31", "netAssets": 1.0e9, "view": "lookthrough",
        "availableDates": ["2026-10-31", "2026-09-30"],
        "summary": {
            "holdingsCount": 2, "top10WeightPercent": 100.0, "resolvedPercent": 99.5,
            "assetClasses": [{ "assetClass": "equity", "weightPercent": 99.5, "marketValue": 9.95e8 }],
            "sectors": [{ "sector": "Finance", "weightPercent": 60.0 }, { "sector": "Energy", "weightPercent": 39.5 }],
            "countries": [{ "country": "BR", "countryName": "Brasil", "weightPercent": 100.0 }],
            "unresolved": [{ "name": "MASTER FUND", "reason": "confidential", "weightPercent": 0.5 }]
        },
        "holdings": [
            { "rank": 1, "symbol": "BANK4", "name": "BANCO", "assetClass": "equity", "sector": "Finance",
              "weightPercent": 60.0, "marketValue": 6.0e8, "quantity": 1.0e7, "pathsCount": 1 },
            { "rank": 2, "symbol": "OILS3", "name": "PETROLEO", "assetClass": "equity", "sector": "Energy",
              "weightPercent": 39.5, "marketValue": 3.95e8, "quantity": 5.0e6, "pathsCount": 2 }
        ],
        "pagination": { "totalItems": 2 }
    }]})
}

fn index_composition() -> Value {
    json!({ "indexes": [{
        "symbol": "SMLL", "name": "Índice Small Cap", "approximated": true,
        "trackingFund": { "symbol": "SMAL11", "cnpj": "66666666000166", "name": "ETF SMALL" },
        "referenceDate": "2026-11-30", "holdingsCount": 2,
        "holdings": [
            { "rank": 1, "symbol": "UTIL3", "name": "UTILIDADE", "sector": "Utilities", "weightPercent": 7.29 },
            { "rank": 2, "symbol": "RETL3", "name": "VAREJO", "sector": "Retail", "weightPercent": 5.0 }
        ],
        "summary": { "sectors": [{ "sector": "Utilities", "weightPercent": 7.29 }] }
    }]})
}

fn crowding() -> Value {
    json!({
        "referenceDate": "2026-10-31", "previousReferenceDate": "2026-09-30", "region": "all",
        "availableDates": ["2026-10-31", "2026-09-30"],
        "summary": { "companiesCount": 2, "fundsCount": 100, "totalValue": 1.0e10, "flowValue": 5.0e8,
                     "top5WeightPercent": 42.05, "top10WeightPercent": 52.99, "effectiveCompanies": 16.7 },
        "companies": [
            { "rank": 1, "symbol": "OILS3", "name": "PETROLEO", "value": 3.0e9, "weightPercent": 30.0,
              "fundsCount": 50, "flowValue": 2.0e8, "buyersCount": 20, "sellersCount": 5 }
        ],
        "sectors": [{ "sector": "Energy", "value": 3.0e9, "weightPercent": 30.0, "flowValue": 2.0e8, "companiesCount": 1 }]
    })
}

fn crowding_history() -> Value {
    json!({ "region": "all", "months": [
        { "referenceDate": "2026-09-30", "fundsCount": 98, "companiesCount": 2, "totalValue": 9.5e9,
          "top5WeightPercent": 41.0, "top10WeightPercent": 52.0, "effectiveCompanies": 17.0 },
        { "referenceDate": "2026-10-31", "fundsCount": 100, "companiesCount": 2, "totalValue": 1.0e10,
          "top5WeightPercent": 42.05, "top10WeightPercent": 52.99, "effectiveCompanies": 16.7, "flowValue": 5.0e8 }
    ]})
}

fn b3_portfolio() -> Value {
    json!({
        "page": { "pageNumber": 1, "totalPages": 1 },
        "header": { "date": "10/12/26", "reductor": "13.911.852,18", "theoricalQty": "93.828.197.827" },
        "results": [
            { "segment": "Financeiro / Bancos", "cod": "BANK4", "asset": "BANCO", "type": "PN      N1", "part": "50,000", "theoricalQty": "1.000.000" },
            { "segment": "Financeiro / Seguros", "cod": "SEGU3", "asset": "SEGUROS", "type": "ON      NM", "part": "20,000", "theoricalQty": "500.000" },
            { "segment": "Petróleo / Exploração", "cod": "OILS3", "asset": "PETROLEO", "type": "ON      N2", "part": "30,000", "theoricalQty": "700.000" }
        ]
    })
}

/// A Windows-1252 zip of `(member, csv)` pairs.
fn zip_of(files: &[(&str, String)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        for (name, body) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            let latin: Vec<u8> = body
                .chars()
                .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
                .collect();
            z.write_all(&latin).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

/// FII monthly report of a year: ALFA (BRALFACTF001) every month of `months`, DY 0.8 %,
/// return 1 %; October 2026 also has a version 2 delivered tomorrow (DY 0.9 %). A dead
/// FII (BRMORTCTF001) last reported in June 2025.
fn fii_monthly(year: i16) -> Vec<u8> {
    let mut geral = String::from(
        "Tipo_Fundo_Classe;CNPJ_Fundo_Classe;Data_Referencia;Versao;Data_Entrega;Nome_Fundo_Classe;Codigo_ISIN;Segmento_Atuacao;Nome_Administrador\n",
    );
    let mut comp = String::from(
        "CNPJ_Fundo_Classe;Data_Referencia;Versao;Total_Numero_Cotistas;Valor_Ativo;Patrimonio_Liquido;Cotas_Emitidas;Valor_Patrimonial_Cotas;Percentual_Despesas_Taxa_Administracao;Percentual_Rentabilidade_Efetiva_Mes;Percentual_Rentabilidade_Patrimonial_Mes;Percentual_Dividend_Yield_Mes\n",
    );
    let months: Vec<i8> = if year == 2026 {
        (1..=10).collect()
    } else {
        vec![6, 11, 12]
    };
    for m in months {
        let (dy, delivered) = if year == 2026 && m == 10 {
            ("0.007", "2026-11-13".to_owned())
        } else {
            ("0.008", next_month_15(year, m))
        };
        if year == 2026 || m >= 11 {
            geral.push_str(&format!("Classe;11.111.111/0001-11;{year}-{m:02}-01;1;{delivered};FII ALFA LOGÍSTICA;BRALFACTF001;Logística;ADMIN DTVM\n"));
            comp.push_str(&format!(
                "11.111.111/0001-11;{year}-{m:02}-01;1;{};1300;1250;10;125;0.001;0.01;0.002;{dy}\n",
                900 + i32::from(m)
            ));
        }
        if year == 2025 && m == 6 {
            geral.push_str("Classe;77.777.777/0001-77;2025-06-01;1;2025-07-15;FII MORTO;BRMORTCTF001;Lajes;ADM\n");
            comp.push_str("77.777.777/0001-77;2025-06-01;1;10;100;90;1;90;0.001;0.0;0.0;0.01\n");
        }
    }
    if year == 2026 {
        geral.push_str("Classe;11.111.111/0001-11;2026-10-01;2;2026-12-11;FII ALFA LOGÍSTICA;BRALFACTF001;Logística;ADMIN DTVM\n");
        comp.push_str(
            "11.111.111/0001-11;2026-10-01;2;910;1300;1250;10;125;0.001;0.01;0.002;0.009\n",
        );
    }
    zip_of(&[
        (&format!("inf_mensal_fii_geral_{year}.csv"), geral),
        (&format!("inf_mensal_fii_complemento_{year}.csv"), comp),
    ])
}

fn next_month_15(year: i16, m: i8) -> String {
    if m == 12 {
        format!("{}-01-15", year + 1)
    } else {
        format!("{year}-{:02}-15", m + 1)
    }
}

/// Daily report of a month: fund A (equity, manager X), B (fixed income, manager Y) and C
/// (a fund of funds); November is complete, December is the month to date.
fn daily(ym: &str) -> Option<Vec<u8>> {
    let head = "TP_FUNDO_CLASSE;CNPJ_FUNDO_CLASSE;ID_SUBCLASSE;DT_COMPTC;VL_TOTAL;VL_QUOTA;VL_PATRIM_LIQ;CAPTC_DIA;RESG_DIA;NR_COTST\n";
    let body = match ym {
        "202611" => {
            "CLASSES - FIF;10.000.000/0001-01;;2026-11-03;0;1.00;1000;60;20;10\n\
                     CLASSES - FIF;10.000.000/0001-01;;2026-11-30;0;1.10;1100;40;0;12\n\
                     CLASSES - FIF;20.000.000/0001-02;;2026-11-03;0;2.00;500;10;50;5\n\
                     CLASSES - FIF;30.000.000/0001-03;;2026-11-03;0;3.00;2000;1000;0;1\n"
        }
        "202612" => "CLASSES - FIF;10.000.000/0001-01;;2026-12-09;0;1.21;1105;5;0;12\n",
        _ => return None,
    };
    Some(zip_of(&[(
        &format!("inf_diario_fi_{ym}.csv"),
        format!("{head}{body}"),
    )]))
}

fn registry() -> Vec<u8> {
    zip_of(&[
        (
            "registro_fundo.csv",
            "ID_Registro_Fundo;CNPJ_Fundo;Administrador;Gestor\n1;10000000000101;ADM A;GESTORA X\n2;20000000000102;ADM B;GESTORA Y\n3;30000000000103;ADM C;GESTORA X\n".to_owned(),
        ),
        (
            "registro_classe.csv",
            "ID_Registro_Fundo;CNPJ_Classe;Denominacao_Social;Situacao;Classificacao;Classe_Cotas\n\
             1;10000000000101;ALFA FIF AÇÕES;Em Funcionamento Normal;Ações;N\n\
             2;20000000000102;BETA FIF RENDA FIXA;Em Funcionamento Normal;Renda Fixa;N\n\
             3;30000000000103;GAMA FIC FIF AÇÕES;Em Funcionamento Normal;Ações;S\n".to_owned(),
        ),
    ])
}

// ------------------------------------------------------------------ router

/// Routes brapi v2, B3 and CVM requests to the synthetic bodies and records them.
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
    fn find(&self, needle: &str) -> String {
        self.urls()
            .into_iter()
            .find(|u| u.contains(needle))
            .unwrap()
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
        let path = url.path().to_owned();
        let page: u32 = query("page").and_then(|p| p.parse().ok()).unwrap_or(1);
        let j = |v: Value| Some(serde_json::to_vec(&v).unwrap());
        let body: Option<Vec<u8>> = if url.host_str() == Some("brapi.dev") {
            match path.trim_start_matches("/api/v2/") {
                "fii/indicators" => j(fii_indicators()),
                "fii/dividends" => j(fii_dividends()),
                "fii/indicators/history" => j(fii_history()),
                "fii/properties" => j(fii_properties()),
                "fii/list" => j(fii_list(page)),
                "funds/indicators" => j(funds_indicators()),
                "funds/list" if query("assetType").as_deref() == Some("fiagro") => {
                    j(funds_list_fiagro())
                }
                "funds/list" => j(funds_registry()),
                "funds/dividends" => j(json!({ "dividends": [
                    { "symbol": "DELT11", "label": "RENDIMENTO", "paymentDate": "2026-11-14T00:00:00.000Z", "rate": 0.09 }
                ], "pagination": { "hasNextPage": false } })),
                "funds/nav/history" => j(json!({ "history": [
                    { "date": "2026-11-30", "navPerShare": 9.1, "equity": 4.1e8 },
                    { "date": "2026-10-31", "navPerShare": 9.0, "equity": 4.0e8 }
                ], "pagination": { "hasNextPage": false } })),
                "funds/screener" => j(screener()),
                "funds/holdings" => j(holdings()),
                "indexes/composition" => j(index_composition()),
                "funds/crowding" => j(crowding()),
                "funds/crowding/history" => j(crowding_history()),
                _ => None,
            }
        } else if path.contains("GetPortfolioDay") {
            j(b3_portfolio())
        } else if path.ends_with("inf_mensal_fii_2026.zip") {
            Some(fii_monthly(2026))
        } else if path.ends_with("inf_mensal_fii_2025.zip") {
            Some(fii_monthly(2025))
        } else if let Some(ym) = path
            .strip_suffix(".zip")
            .and_then(|p| p.split("inf_diario_fi_").nth(1))
        {
            daily(ym)
        } else if path.ends_with("registro_fundo_classe.zip") {
            Some(registry())
        } else {
            None
        };
        Box::pin(async move {
            Ok(match body {
                Some(b) => RawResponse::ok(b),
                None => RawResponse {
                    status: 404,
                    retry_after: None,
                    body: b"{}".to_vec(),
                },
            })
        })
    }
}

// ------------------------------------------------------------------ helpers

async fn boot(router: &Arc<Router>, brapi_key: bool) -> TestHost {
    let t = Setup::new(NOW).transport(router.clone()).boot().await;
    if brapi_key {
        t.unlock_with_key("brapi").await;
    }
    t
}

async fn call(t: &TestHost, body: Value) -> Value {
    t.handle
        .call(ClientRole::Desktop, "market.funds", body)
        .await
        .unwrap()
}

/// Asks until the background refresh is over (virtual time).
async fn settled(t: &TestHost, body: Value) -> Value {
    for _ in 0..400 {
        let resp = call(t, body.clone()).await;
        if resp["refreshing"] == json!(false) && resp["source"]["state"] != "pending" {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("market.funds never settled");
}

fn req(board: &str, key: &str, params: Value) -> Value {
    json!({ "board": board, "key": key, "params": params, "as_of": NOW })
}

/// Column `col` of table `table` as JSON values.
fn col(resp: &Value, table: &str, col: &str) -> Vec<Value> {
    let t = resp["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == table)
        .unwrap_or_else(|| panic!("no table {table}"));
    let c = t["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == col)
        .unwrap_or_else(|| panic!("no column {col}"));
    c.get("num")
        .or_else(|| c.get("text"))
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

fn near(v: &Value, x: f64) -> bool {
    v.as_f64()
        .is_some_and(|y| (y - x).abs() < 1e-9 * x.abs().max(1.0))
}

// --------------------------------------------------------------------- FII

#[tokio::test(start_paused = true)]
async fn cmd_fii_profile_payouts_history_and_properties() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, req("fii", "ALFA11", json!({}))).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "brapi");
    assert_eq!(col(&resp, "profile", "symbol"), vec![json!("ALFA11")]);
    assert!(near(&col(&resp, "profile", "p_nav")[0], 0.8));
    // Paid in the 12 months to today: 1.0 + 0.9 (the amortisation and 2025 are out).
    assert!(near(&col(&resp, "profile", "paid_12m")[0], 1.9));
    assert!(near(&col(&resp, "profile", "dy_12m_paid")[0], 0.019));
    assert!(near(&col(&resp, "profile", "months_paid_12m")[0], 2.0));
    assert_eq!(
        col(&resp, "dividends", "pay_date")[0],
        "2026-11-14",
        "newest first"
    );
    assert_eq!(
        col(&resp, "history", "date"),
        vec![json!("2026-09-01"), json!("2026-10-01")]
    );
    assert_eq!(col(&resp, "properties", "name").len(), 2);
    assert_eq!(resp["notes"]["vacancy_rate"], "0.05");
    // Keyed (Bearer), never echoed; the history starts ten years back.
    assert!(!resp.to_string().contains(CANARY));
    assert!(router
        .find("fii/indicators/history")
        .contains("startDate=2016-12-10"));
    // Cached: a second ask makes no request; a cutoff before the capture sees nothing.
    let n = router.urls().len();
    let past = call(
        &t,
        json!({ "board": "fii", "key": "ALFA11", "params": {}, "as_of": BEFORE }),
    )
    .await;
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(past["tables"].as_array().unwrap().is_empty());
    assert_eq!(router.urls().len(), n);
    // An unknown fund is an honest NOT_FOUND; a non-ticker key is refused.
    let none = settled(&t, req("fii", "ZZZZ11", json!({}))).await;
    assert_eq!(none["source"]["reason"], "NOT_FOUND");
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.funds",
            req("fii", "NOT A CODE", json!({})),
        )
        .await;
    assert!(bad.is_err());
}

#[tokio::test(start_paused = true)]
async fn cmd_fii_without_key_makes_no_request() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    t.unlock().await;
    let resp = call(&t, req("fii", "ALFA11", json!({}))).await;
    assert_eq!(resp["source"]["reason"], "MISSING_CREDENTIAL");
    assert_eq!(router.count("brapi.dev"), 0);
}

// -------------------------------------------------------------------- FIIS

#[tokio::test(start_paused = true)]
async fn cmd_fiis_every_page_and_host_filters() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let all = settled(&t, req("fiis", "*", json!({}))).await;
    assert_eq!(
        col(&all, "list", "symbol"),
        vec![json!("ALFA11"), json!("BETA11"), json!("GAMA11")]
    );
    assert_eq!(router.count("fii/list"), 2, "both pages");
    let f = settled(
        &t,
        req(
            "fiis",
            "*",
            json!({ "segment_type": "papel", "pvp_max": "1" }),
        ),
    )
    .await;
    assert_eq!(col(&f, "list", "symbol"), vec![json!("GAMA11")]);
    assert_eq!(f["notes"]["total"], "3");
    let f = settled(&t, req("fiis", "*", json!({ "dy_min": "11" }))).await;
    assert_eq!(
        col(&f, "list", "symbol"),
        vec![json!("BETA11"), json!("GAMA11")]
    );
    assert_eq!(router.count("fii/list"), 2, "filters reuse the cached list");
}

// -------------------------------------------------------------------- FUND

#[tokio::test(start_paused = true)]
async fn cmd_fund_listed_fund_profile_points_and_nav() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, req("fund", "22.222.222/0001-22", json!({}))).await;
    assert_eq!(col(&resp, "profile", "symbol"), vec![json!("DELT11")]);
    assert_eq!(
        col(&resp, "profile", "manager"),
        vec![json!("GESTORA DELTA")]
    );
    // Percent points leave the host as fractions.
    assert!(near(&col(&resp, "profile", "dy_1m")[0], 0.0093));
    assert!(near(&col(&resp, "profile", "fee_total")[0], 0.012));
    assert!(near(&col(&resp, "profile", "dy_12m_paid")[0], 0.09 / 6.5));
    assert_eq!(
        col(&resp, "nav", "date"),
        vec![json!("2026-10-31"), json!("2026-11-30")]
    );
    assert!(router
        .find("funds/indicators")
        .contains("cnpjs=22222222000122"));
}

// ------------------------------------------------------------------- FUNDS

#[tokio::test(start_paused = true)]
async fn cmd_funds_catalogue_of_a_type_listed_by_default() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, req("funds", "FIAGRO", json!({}))).await;
    assert_eq!(
        col(&resp, "list", "symbol"),
        vec![json!("DELT11"), json!("EPSI11")]
    );
    assert!(near(&col(&resp, "list", "fee_total")[0], 0.012));
    let all = settled(&t, req("funds", "FIAGRO", json!({ "listed": "0" }))).await;
    assert_eq!(col(&all, "list", "cnpj").len(), 3);
    assert!(t
        .handle
        .call(
            ClientRole::Desktop,
            "market.funds",
            req("funds", "STOCKS", json!({}))
        )
        .await
        .is_err());
}

// -------------------------------------------------------------------- FSCR

#[tokio::test(start_paused = true)]
async fn cmd_fscr_screener_bounds_and_sort_reach_brapi() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(
        &t,
        req("fscr", "FII", json!({ "min_dividend_yield": "10", "max_p_nav": "1.1", "sort": "dividend_yield", "order": "desc" })),
    )
    .await;
    let url = router.find("funds/screener");
    assert!(
        url.contains("assetType=fii")
            && url.contains("dividendYieldMin=0.1")
            && url.contains("priceToNavMax=1.1")
    );
    assert!(url.contains("sortBy=dividendYield") && url.contains("sortOrder=desc"));
    assert_eq!(col(&resp, "results", "symbol"), vec![json!("BETA11")]);
    assert!(near(&col(&resp, "results", "change_pct")[0], -0.0111));
    assert!(t
        .handle
        .call(
            ClientRole::Desktop,
            "market.funds",
            req("fscr", "FII", json!({ "min_nope": "1" }))
        )
        .await
        .is_err());
}

// ------------------------------------------------------------------- FCOMP

#[tokio::test(start_paused = true)]
async fn cmd_fcomp_holdings_summary_and_unresolved() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, req("fcomp", "INDX11", json!({ "month": "2026-10" }))).await;
    assert!(router
        .find("funds/holdings")
        .contains("referenceDate=2026-10-31"));
    assert!(router.find("funds/holdings").contains("view=lookthrough"));
    assert_eq!(
        col(&resp, "holdings", "symbol"),
        vec![json!("BANK4"), json!("OILS3")]
    );
    assert!(near(&col(&resp, "holdings", "weight")[0], 0.6));
    assert!(near(&col(&resp, "sectors", "weight")[1], 0.395));
    assert_eq!(resp["notes"]["resolved"], "0.995");
    assert_eq!(resp["notes"]["available_dates"], "2026-10-31,2026-09-30");
    assert!(resp["notes"]["unresolved"]
        .as_str()
        .unwrap()
        .contains("confidential"));
}

// ------------------------------------------------------------------- ICOMP

#[tokio::test(start_paused = true)]
async fn cmd_icomp_index_from_its_tracking_fund() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, req("icomp", "SMLL", json!({}))).await;
    assert_eq!(resp["notes"]["tracking_symbol"], "SMAL11");
    assert_eq!(resp["notes"]["approximated"], "true");
    assert_eq!(
        col(&resp, "holdings", "symbol"),
        vec![json!("UTIL3"), json!("RETL3")]
    );
    assert!(near(&col(&resp, "holdings", "weight")[0], 0.0729));
}

// ------------------------------------------------------------------- CROWD

#[tokio::test(start_paused = true)]
async fn cmd_crowd_fund_money_per_company_sectors_and_history() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let resp = settled(&t, req("crowd", "*", json!({ "sort": "flow" }))).await;
    assert!(router.find("funds/crowding?").contains("sortBy=flow"));
    assert_eq!(col(&resp, "companies", "symbol"), vec![json!("OILS3")]);
    assert!(near(&col(&resp, "companies", "weight")[0], 0.3));
    assert_eq!(col(&resp, "history", "date").len(), 2);
    assert!(near(&col(&resp, "history", "top5")[1], 0.4205));
    assert_eq!(resp["notes"]["reference_date"], "2026-10-31");
    assert_eq!(resp["notes"]["effective_companies"], "16.7");
}

// -------------------------------------------------------------------- MEMB

#[tokio::test(start_paused = true)]
async fn cmd_memb_b3_portfolio_of_the_day_keyless() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(&t, req("memb", "IBOVESPA", json!({}))).await;
    assert_eq!(resp["key"], "IBOV");
    assert_eq!(resp["source"]["source"], "b3");
    assert_eq!(col(&resp, "members", "ticker").len(), 3);
    assert!(near(&col(&resp, "members", "weight")[0], 0.5));
    assert_eq!(col(&resp, "members", "share_type")[0], "PN N1");
    // Sectors: Financeiro 70 %, Petróleo 30 %.
    assert_eq!(col(&resp, "sectors", "sector")[0], "Financeiro");
    assert!(near(&col(&resp, "sectors", "weight")[0], 0.7));
    assert_eq!(resp["notes"]["portfolio_date"], "2026-12-10");
    assert_eq!(router.count("GetPortfolioDay"), 1);
    assert!(t
        .handle
        .call(
            ClientRole::Desktop,
            "market.funds",
            req("memb", "NOPE", json!({}))
        )
        .await
        .is_err());
}

// -------------------------------------------------------------------- FIIM

#[tokio::test(start_paused = true)]
async fn cmd_fiim_monthly_reports_point_in_time() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let all = settled(&t, req("fiim", "*", json!({}))).await;
    assert_eq!(all["source"]["state"], "live");
    // The dead FII (last month June 2025) is left out.
    assert_eq!(col(&all, "funds", "ticker"), vec![json!("ALFA11")]);
    assert_eq!(col(&all, "funds", "month")[0], "2026-10-01");
    // Version 2 of October is delivered tomorrow: today shows version 1.
    assert!(near(&col(&all, "funds", "version")[0], 1.0));
    assert!(near(&col(&all, "funds", "dy_month")[0], 0.007));
    // DY 12m: Nov 2025 .. Oct 2026 = 11 × 0.8 % + 0.7 %.
    assert!(near(&col(&all, "funds", "dy_12m")[0], 0.095));
    assert!(near(
        &col(&all, "funds", "return_12m")[0],
        1.01f64.powi(12) - 1.0
    ));
    let one = settled(&t, req("fiim", "ALFA11", json!({}))).await;
    assert_eq!(col(&one, "history", "month").len(), 12);
    assert_eq!(one["notes"]["cnpj"], "11111111000111");
    // A cutoff one day later sees version 2 of October.
    t.clock.advance(jiff::SignedDuration::from_hours(48));
    let later =
        json!({ "board": "fiim", "key": "ALFA11", "params": {}, "as_of": "2026-12-12T15:00:00Z" });
    let resp = settled(&t, later).await;
    let v = col(&resp, "history", "version");
    assert!(near(v.last().unwrap(), 2.0));
}

// ------------------------------------------------------------------- FFLOW

#[tokio::test(start_paused = true)]
async fn cmd_fflow_net_flows_by_class_manager_and_fund() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let resp = settled(&t, req("fflow", "*", json!({}))).await;
    assert_eq!(resp["notes"]["window"], "2026-11 .. 2026-11");
    assert_eq!(resp["notes"]["mtd_month"], "2026-12");
    // The fund of funds is left out: Equity = A (100 − 20), Fixed income = B (10 − 50).
    let g = col(&resp, "groups", "group");
    let net = col(&resp, "groups", "net");
    assert_eq!(g, vec![json!("Equity"), json!("Fixed income")]);
    assert!(near(&net[0], 80.0) && near(&net[1], -40.0));
    assert!(near(&col(&resp, "groups", "net_pct")[0], 0.08));
    assert!(near(&col(&resp, "groups", "mtd_net")[0], 5.0));
    assert_eq!(col(&resp, "top_in", "cnpj")[0], "10000000000101");
    assert_eq!(col(&resp, "top_out", "cnpj")[0], "20000000000102");
    // With funds of funds; by manager.
    let fic = settled(&t, req("fflow", "*", json!({ "fic": "1" }))).await;
    assert!(near(&col(&fic, "groups", "net")[0], 1080.0));
    let mgr = settled(&t, req("fflow", "*", json!({ "group": "manager" }))).await;
    assert_eq!(
        col(&mgr, "groups", "group"),
        vec![json!("GESTORA X"), json!("GESTORA Y")]
    );
    // One fund month by month (13 files asked, the missing ones are empty months).
    let one = settled(&t, req("fflow", "10.000.000/0001-01", json!({}))).await;
    assert_eq!(
        col(&one, "months", "month"),
        vec![json!("2026-11"), json!("2026-12")]
    );
    assert!(near(
        &col(&one, "months", "quota_return")[1],
        1.21 / 1.10 - 1.0
    ));
    assert_eq!(one["notes"]["manager"], "GESTORA X");
    assert_eq!(
        router.count("registro_fundo_classe.zip"),
        1,
        "registry cached"
    );
}
