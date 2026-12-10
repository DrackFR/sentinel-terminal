//! PersonalBB parity batch S through the real host path (`market.board`): `SWAP`,
//! `BOND`, `TD`, `DEB`, `AUCT`, `CRED`, `CRPR`, `TERMP` and `TRACE`, with keys in the
//! vault or not and the Rule D3 `as_of` cutoff. Synthetic payloads only (fictitious
//! issuers, titles and figures, never real vendor captures), served by a URL-routing
//! fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::official::finra_trace::{test_workbook, Cell, GROUPS, PARTS};
use sentinel_providers::official::sovereign_ratings::test_wikitext;
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Thursday 2026-12-10, 18:00 UTC (15:00 in São Paulo).
const NOW: &str = "2026-12-10T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-10T17:00:00Z";

#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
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
            "www.b3.com.br" => query("filelist").map(|f| taxaswap(&f)).unwrap_or_default(),
            "www.anbima.com.br" => anbima(&path),
            "www.debentures.com.br" => SND_FILE.as_bytes().to_vec(),
            "brapi.dev" if path.ends_with("/treasury/list") => treasury_list(),
            "brapi.dev" if path.ends_with("/treasury/indicators/history") => treasury_history(),
            "olinda.bcb.gov.br" if path.contains("leiloesTitulosPublicos") => selic_auctions(),
            "api.fiscaldata.treasury.gov" => ust_auctions(),
            "api.stlouisfed.org" if path.ends_with("/fred/series/observations") => {
                fred(&query("series_id").unwrap_or_default())
            }
            "en.wikipedia.org" => {
                serde_json::to_vec(&json!({ "parse": { "wikitext": test_wikitext(25) } })).unwrap()
            }
            "cdn.finra.org" => finra(&path),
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

fn zip_of(name: &str, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(data).unwrap();
        w.finish().unwrap();
    }
    out
}

/// One TaxaSwap line (B3's fixed-width layout).
fn swap_line(day: &str, code: &str, dc: i32, du: i32, rate: f64) -> String {
    let sign = if rate < 0.0 { '-' } else { '+' };
    #[allow(clippy::cast_possible_truncation)]
    let raw = (rate.abs() * 1e7).round() as i64;
    format!(
        "00000100101{day}T1{code:<5}{:<15}{dc:05}{du:05}{sign}{raw:014}F00001",
        "X"
    )
}

/// Every asked session (`TS261210.ex_,`): pré 13.50% at 1Y on 2026-12-10, one basis
/// point higher per calendar day before; real (DI × IPCA) 7.00% at 1Y.
fn taxaswap(filelist: &str) -> Vec<u8> {
    let d = filelist.trim_start_matches("TS").trim_end_matches(".ex_,");
    let day = format!("20{d}");
    let dom: f64 = d[4..6].parse().unwrap();
    let month: f64 = d[2..4].parse().unwrap();
    let back = if month == 12.0 {
        10.0 - dom
    } else {
        40.0 - dom
    };
    let shift = back * 0.01;
    let mut text = String::new();
    for (dc, du, pre) in [
        (30, 21, 14.0),
        (360, 250, 13.5),
        (720, 500, 13.0),
        (1800, 1250, 13.2),
        (3600, 2500, 13.4),
    ] {
        text.push_str(&swap_line(&day, "PRE", dc, du, pre + shift));
        text.push_str("\r\n");
    }
    for (dc, du, real) in [
        (360, 250, 7.0),
        (720, 500, 7.2),
        (1800, 1250, 7.4),
        (3600, 2500, 7.5),
    ] {
        text.push_str(&swap_line(&day, "DIC", dc, du, real));
        text.push_str("\r\n");
    }
    let inner = zip_of("TaxaSwap.txt", text.as_bytes());
    zip_of(&format!("TS{d}.ex_"), &inner)
}

/// ANBIMA's 2026-12-10 and 2026-12-09 files: two DI+ issues, one % DI, one IPCA+.
fn anbima(path: &str) -> Vec<u8> {
    let di2 = match path {
        "/informacoes/merc-sec-debentures/arqs/db261210.txt" => "1,2000",
        "/informacoes/merc-sec-debentures/arqs/db261209.txt" => "1,1000",
        _ => return Vec::new(),
    };
    format!(
        "ANBIMA\r\n\r\nC\u{f3}digo@Nome@Venc.@\u{cd}ndice@Compra@Venda@Indicativa@DP@Min@Max@PU@%Par@Duration@Reune@NTNB\r\n\
         ZZAL11@ALFA SINTETICA S.A.@02/10/2030@DI + 1,6%@1,0@0,8@0,9000@0,06@0,8@1,0@1039,88@101,35@504,00@@\r\n\
         ZZBE11@BETA SINTETICA S.A.@15/03/2033@DI + 2,0%@1,3@1,1@{di2}@0,06@1,0@1,4@1001,00@100,10@1260,00@@\r\n\
         ZZGA11@GAMA SINTETICA S.A.@15/06/2029@106% do DI@107@105@106,0000@0,1@105@107@1000,50@100,05@378,00@@\r\n\
         ZZDE11@DELTA SINTETICA S.A.@15/07/2044@IPCA + 7,4%@--@7,0@7,2000@0,1@7,0@7,4@1090,90@87,80@1890,00@@15/05/2035\r\n"
    )
    .into_bytes()
}

const SND_FILE: &str = "BANNER\r\n\r\nCodigo do Ativo\tEmpresa\tSerie\tSituacao\tData de Emissao\tData de Vencimento\tQuantidade Emitida\tQuantidade em Mercado\tUnidade Monetaria\tValor Nominal na Emissao\tUnidade Monetaria\tValor Nominal Atual\tindice\tPercentual Multiplicador/Rentabilidade\tJuros Criterio Novo - Taxa\tCNPJ\tDeb. Incent. (Lei 12.431)\r\n\
ZZAL11\tALFA SINTETICA S.A.\tUNI\tRegistrado\t02/10/2025\t02/10/2030\t1000000\t1000000\tR$\t1000\tR$\t1000\tDI\t100\t1,6\t90000000000191\tN\r\n\
ZZBE11\tBETA SINTETICA S.A.\t1\tRegistrado\t15/03/2026\t15/03/2033\t500000\t400000\tR$\t1000\tR$\t1000\tDI\t100\t2,0\t90000000000272\tN\r\n\
ZZGA11\tGAMA SINTETICA S.A.\t1\tRegistrado\t15/06/2024\t15/06/2029\t200000\t200000\tR$\t1000\tR$\t1000\tDI\t106\t\t90000000000353\tN\r\n\
ZZDE11\tDELTA SINTETICA S.A.\t1\tRegistrado\t15/07/2024\t15/07/2044\t300000\t300000\tR$\t1000\tR$\t1000\tIPCA\t100\t7,4\t90000000000434\tS\r\n\
ZZOM11\tOMEGA SINTETICA S.A.\t1\tRegistrado\t01/01/2025\t01/01/2031\t1000\t1000\tR$\t1000\tR$\t1000\tDI\t100\t3,0\t90000000000515\tN\r\n";

/// One fictitious prefixado title priced exactly as the Tesouro publishes it.
fn treasury_list() -> Vec<u8> {
    serde_json::to_vec(&json!({ "results": [
        { "symbol": "tesouro-prefixado-2029", "bondType": "Tesouro Prefixado", "indexer": "prefixado",
          "maturityDate": "2029-01-01T00:00:00", "baseDate": "2026-12-08T00:00:00",
          "buyRate": 14.12, "sellRate": 14.24, "buyPrice": 763.43, "sellPrice": 0.0 },
        { "symbol": "tesouro-selic-2031", "bondType": "Tesouro Selic", "indexer": "selic",
          "maturityDate": "2031-03-01T00:00:00", "baseDate": "2026-12-08T00:00:00",
          "buyRate": 0.10, "sellRate": 0.12, "buyPrice": 17_800.0, "sellPrice": 17_790.0 } ],
        "pagination": { "hasNextPage": false } }))
    .unwrap()
}

fn treasury_history() -> Vec<u8> {
    serde_json::to_vec(&json!({ "results": [ { "symbol": "tesouro-prefixado-2029", "history": [
        { "baseDate": "2026-12-08T00:00:00", "buyRate": 14.12, "sellRate": 14.24, "buyPrice": 763.43, "sellPrice": 760.0 },
        { "baseDate": "2026-12-07T00:00:00", "buyRate": 14.20, "sellRate": 14.32, "buyPrice": 761.0, "sellPrice": 758.0 } ] } ] }))
    .unwrap()
}

/// Two LTN sales and one NTN-B buyback.
fn selic_auctions() -> Vec<u8> {
    serde_json::to_vec(&json!({ "value": [
        { "dataMovimento": "2026-12-08", "dataLiquidacao": "2026-12-09", "codigoTitulo": 100000,
          "dataVencimento": "2029-01-01", "edital": "101", "tipoOferta": "Venda",
          "quantidadeOfertada": 1_000_000.0, "quantidadeAceita": 800_000.0, "taxaMedia": 14.1, "cotacaoMedia": 760.0 },
        { "dataMovimento": "2026-12-01", "dataLiquidacao": "2026-12-02", "codigoTitulo": 100000,
          "dataVencimento": "2032-01-01", "edital": "99", "tipoOferta": "Venda",
          "quantidadeOfertada": 500_000.0, "quantidadeAceita": 500_000.0, "taxaMedia": 13.9, "cotacaoMedia": 400.0 },
        { "dataMovimento": "2026-12-03", "dataLiquidacao": "2026-12-04", "codigoTitulo": 760199,
          "dataVencimento": "2035-05-15", "edital": "100", "tipoOferta": "Compra",
          "quantidadeOfertada": 100_000.0, "quantidadeAceita": 0.0, "taxaMedia": null, "cotacaoMedia": null } ] }))
    .unwrap()
}

/// A 10-year note auctioned on 2026-12-08, one on 2026-12-10 (results not yet known at
/// `NOW` under Rule D3) and a 30-year bond announced for 2026-12-15.
fn ust_auctions() -> Vec<u8> {
    let result = |date: &str, cusip: &str| {
        json!({ "auction_date": date, "issue_date": "2026-12-15", "maturity_date": "2036-11-15",
            "cusip": cusip, "security_type": "Note", "security_term": "10-Year",
            "offering_amt": "40000000000", "total_tendered": "100000000000", "total_accepted": "40000000000",
            "comp_tendered": "99000000000", "comp_accepted": "39000000000", "bid_to_cover_ratio": "2.500000",
            "high_yield": "4.250", "avg_med_yield": "4.200", "low_yield": "4.000", "allocation_pctage": "50.00",
            "indirect_bidder_accepted": "26000000000", "direct_bidder_accepted": "7800000000",
            "primary_dealer_accepted": "5200000000" })
    };
    serde_json::to_vec(&json!({ "data": [
        { "auction_date": "2026-12-15", "issue_date": "2026-12-18", "maturity_date": "2056-11-15",
          "cusip": "ZZZ000003", "security_type": "Bond", "security_term": "30-Year",
          "offering_amt": "25000000000", "total_tendered": "null" },
        result("2026-12-10", "ZZZ000002"),
        result("2026-12-08", "ZZZ000001") ] }))
    .unwrap()
}

/// `(date, realtime_start, value)` of each FRED series.
fn fred(series: &str) -> Vec<u8> {
    let rows: &[(&str, &str, f64)] = match series {
        "BAMLH0A0HYM2" => &[
            ("2026-09-01", "2026-09-02", 3.00),
            ("2026-11-10", "2026-11-11", 3.20),
            ("2026-12-03", "2026-12-04", 3.40),
            ("2026-12-09", "2026-12-09", 3.50),
            // Published today: known only from tomorrow (Rule D3), never shown at `NOW`.
            ("2026-12-10", "2026-12-10", 9.99),
        ],
        "BAA10Y" => &[("2026-12-09", "2026-12-09", 1.60)],
        "THREEFYTP10" => &[
            ("2026-06-01", "2026-06-02", 0.40),
            ("2026-12-04", "2026-12-07", 0.80),
        ],
        "THREEFYTP2" => &[("2026-12-04", "2026-12-07", 0.10)],
        "THREEFY10" => &[("2026-12-04", "2026-12-07", 4.30)],
        _ => &[],
    };
    let obs: Vec<Value> = rows
        .iter()
        .map(|(date, rt, v)| {
            json!({ "realtime_start": rt, "realtime_end": "9999-12-31", "date": date,
                    "value": format!("{v}") })
        })
        .collect();
    serde_json::to_vec(
        &json!({ "count": obs.len(), "offset": 0, "limit": 100_000, "observations": obs }),
    )
    .unwrap()
}

/// November and October 2026 reports; December is not published.
fn finra(path: &str) -> Vec<u8> {
    let scale = if path.ends_with("_2026-11.xlsx") {
        1.1
    } else if path.ends_with("_2026-10.xlsx") {
        1.0
    } else {
        return Vec::new();
    };
    let t = |s: &str| Some(Cell::Text(s.to_owned()));
    let mut head = vec![t("TRACE Monthly")];
    let mut parts = vec![None];
    let mut ig = vec![t("Investment Grade")];
    let mut hy = vec![t("High Yield")];
    for (title, _) in GROUPS {
        for (k, p) in PARTS.iter().enumerate() {
            head.push(if k == 0 { t(title) } else { None });
            parts.push(t(p));
            ig.push(Some(Cell::Num(1000.0 * scale)));
            hy.push(Some(Cell::Num(500.0)));
        }
    }
    test_workbook(&[head, parts, ig, hy])
}

// --------------------------------------------------------------------- host helpers

async fn boot(router: &Arc<Router>) -> TestHost {
    Setup::new(NOW).transport(router.clone()).boot().await
}

async fn call(t: &TestHost, body: Value) -> Value {
    t.handle
        .call(ClientRole::Desktop, "market.board", body)
        .await
        .unwrap()
}

/// Asks until the background refreshes are over (virtual time).
async fn settled(t: &TestHost, body: Value) -> Value {
    for _ in 0..600 {
        let resp = call(t, body.clone()).await;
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

fn close(v: &Value, want: f64, tol: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() < tol)
}

// -------------------------------------------------------------------------- SWAP

#[tokio::test(start_paused = true)]
async fn cmd_swap_b3_pre_real_and_breakeven_with_changes() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(&t, "swap", "*", json!({})).await;
    assert_eq!(resp["source"]["source"], "b3_swap");
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["notes"]["session"], "2026-12-10");
    assert_eq!(resp["notes"]["compare_1d"], "2026-12-09");
    let y1 = row_of(&resp, "tenors", "tenor", "1Y");
    assert!(close(&col(&resp, "tenors", "pre")[y1], 13.5, 1e-9));
    assert!(close(&col(&resp, "tenors", "real")[y1], 7.0, 1e-9));
    // (1.135 / 1.07 − 1) = 6.0748 %.
    assert!(close(&col(&resp, "tenors", "bei")[y1], 6.074_766, 1e-5));
    // One basis point a calendar day: −1 bp on the day.
    assert!(close(&col(&resp, "tenors", "d1d")[y1], -1.0, 1e-6));
    assert!(close(&col(&resp, "tenors", "interp")[y1], 0.0, 1e-9));
    // 3M is interpolated flat-forward between 1M and 1Y.
    let m3 = row_of(&resp, "tenors", "tenor", "3M");
    assert!(close(&col(&resp, "tenors", "interp")[m3], 1.0, 1e-9));
    // The GC Brazil curves: every pré vertex with real and breakeven where covered.
    let curve = get(&t, "swap", "CURVE", json!({})).await;
    assert_eq!(col(&curve, "curve", "pre").len(), 5);
    assert!(col(&curve, "curve", "real")[0].is_null());
    assert!(close(&col(&curve, "curve", "bei")[1], 6.074_766, 1e-5));
    assert!(router.count("filelist=TS261210.ex_") >= 1);
    // Rule D3: a cutoff before the capture shows nothing.
    let early = call(&t, board("swap", "*", json!({}), BEFORE)).await;
    assert!(early["tables"].as_array().unwrap().is_empty());
}

// -------------------------------------------------------------------------- BOND

#[tokio::test(start_paused = true)]
async fn cmd_bond_ltn_engine_matches_the_published_pu() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = call(
        &t,
        board(
            "bond",
            "LTN",
            json!({ "maturity": "2029-01-01", "rate": "14.12", "settle": "2026-12-09" }),
            NOW,
        ),
    )
    .await;
    assert_eq!(resp["source"]["source"], "engine");
    assert!(resp["notes"]["pu"].as_str().unwrap().starts_with("763.43"));
    assert_eq!(col(&resp, "flows", "cf").len(), 1);
    assert_eq!(col(&resp, "scenarios", "bp").len(), 7);
    // A price solves the rate back.
    let back = call(
        &t,
        board(
            "bond",
            "LTN",
            json!({ "maturity": "2029-01-01", "price": "763.43", "settle": "2026-12-09" }),
            NOW,
        ),
    )
    .await;
    let rate: f64 = back["notes"]["rate"].as_str().unwrap().parse().unwrap();
    assert!((rate - 14.12).abs() < 0.001);
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("bond", "XYZ", json!({}), NOW),
        )
        .await;
    assert!(bad.is_err());
}

// ---------------------------------------------------------------------------- TD

#[tokio::test(start_paused = true)]
async fn cmd_td_titles_checked_against_the_engine() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    // No brapi key: unavailable, nothing fetched.
    let none = call(&t, board("td", "*", json!({}), NOW)).await;
    assert_eq!(none["source"]["state"], "unavailable");
    assert_eq!(router.count("treasury"), 0);
    t.unlock_with_key("brapi").await;
    let resp = get(&t, "td", "*", json!({})).await;
    assert_eq!(resp["source"]["source"], "brapi");
    assert_eq!(resp["notes"]["titles"], "2");
    assert_eq!(resp["notes"]["base_date"], "2026-12-08");
    assert_eq!(resp["notes"]["engine_check"], "1/1 within the cent");
    let i = row_of(&resp, "titles", "symbol", "tesouro-prefixado-2029");
    assert_eq!(col(&resp, "titles", "kind")[i], "LTN");
    let diff = col(&resp, "titles", "diff_buy")[i].as_f64().unwrap();
    assert!((0.0..0.01).contains(&diff));
    let s = row_of(&resp, "titles", "symbol", "tesouro-selic-2031");
    assert!(col(&resp, "titles", "implied_vna")[s].as_f64().unwrap() > 17_000.0);
    let pre = get(&t, "td", "*", json!({ "indexer": "selic" })).await;
    assert_eq!(pre["notes"]["titles"], "1");
    let hist = get(&t, "td", "tesouro-prefixado-2029", json!({})).await;
    assert_eq!(
        *col(&hist, "history", "date"),
        vec![json!("2026-12-07"), json!("2026-12-08")]
    );
}

// --------------------------------------------------------------------------- DEB

#[tokio::test(start_paused = true)]
async fn cmd_deb_snd_terms_joined_with_anbima_rates() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(&t, "deb", "*", json!({})).await;
    assert_eq!(resp["notes"]["found"], "5");
    assert_eq!(resp["notes"]["anbima_date"], "2026-12-10");
    assert_eq!(resp["notes"]["anbima_days"], "2");
    let a = row_of(&resp, "debentures", "code", "ZZAL11");
    assert!(close(
        &col(&resp, "debentures", "anbima_rate")[a],
        0.9,
        1e-9
    ));
    assert!(close(&col(&resp, "debentures", "duration_y")[a], 2.0, 1e-9));
    assert_eq!(col(&resp, "debentures", "index")[a], "DI+");
    let priced = get(&t, "deb", "*", json!({ "priced": "1", "index": "IPCA" })).await;
    assert_eq!(*col(&priced, "debentures", "code"), vec![json!("ZZDE11")]);
    assert_eq!(col(&priced, "debentures", "incentivized")[0], "yes");
    let one = get(&t, "deb", "ZZBE11", json!({})).await;
    assert_eq!(one["notes"]["issuer"], "BETA SINTETICA S.A.");
    assert_eq!(one["notes"]["coupon"], "DI + 2.00%");
    assert_eq!(*col(&one, "anbima", "rate"), vec![json!(1.2), json!(1.1)]);
}

// -------------------------------------------------------------------------- AUCT

#[tokio::test(start_paused = true)]
async fn cmd_auct_br_selic_and_us_treasury_results() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let br = get(&t, "auct", "BR", json!({})).await;
    assert_eq!(br["source"]["source"], "bcb");
    // Sales only by default; newest first.
    assert_eq!(
        *col(&br, "auctions", "date"),
        vec![json!("2026-12-08"), json!("2026-12-01")]
    );
    assert!(close(&col(&br, "auctions", "accept_pct")[0], 80.0, 1e-9));
    assert!(close(&col(&br, "auctions", "volume_mn")[0], 608.0, 1e-6));
    let all = get(&t, "auct", "BR", json!({ "side": "ALL" })).await;
    assert_eq!(all["notes"]["auctions"], "3");
    let us = get(&t, "auct", "US", json!({})).await;
    assert_eq!(us["source"]["source"], "fiscal_data");
    // The 2026-12-10 result is known only from the next New York morning (Rule D3).
    assert_eq!(*col(&us, "results", "cusip"), vec![json!("ZZZ000001")]);
    assert!(close(&col(&us, "results", "bid_to_cover")[0], 2.5, 1e-9));
    assert!(close(
        &col(&us, "results", "indirect_pct")[0],
        66.666_666,
        1e-4
    ));
    assert_eq!(*col(&us, "calendar", "date"), vec![json!("2026-12-15")]);
    assert_eq!(us["notes"]["avg_bid_to_cover"], "2.50");
    assert!(router.count("2025-12-10") >= 1);
}

// -------------------------------------------------------------------------- CRED

#[tokio::test(start_paused = true)]
async fn cmd_cred_us_oas_ranks_and_br_debenture_spreads() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    t.unlock_with_key("fred_alfred").await;
    let us = get(&t, "cred", "US", json!({})).await;
    assert_eq!(us["source"]["source"], "fred_alfred");
    let hy = row_of(&us, "spreads", "series", "BAMLH0A0HYM2");
    assert!(close(&col(&us, "spreads", "last_bp")[hy], 350.0, 1e-6));
    assert_eq!(col(&us, "spreads", "date")[hy], "2026-12-09");
    assert!(close(&col(&us, "spreads", "chg_1w")[hy], 30.0, 1e-6));
    assert!(close(&col(&us, "spreads", "chg_1m")[hy], 50.0, 1e-6));
    assert!(close(&col(&us, "spreads", "pctl")[hy], 100.0, 1e-9));
    let baa = row_of(&us, "spreads", "series", "BAA10Y");
    assert!(close(&col(&us, "spreads", "last_bp")[baa], 160.0, 1e-6));
    assert_eq!(col(&us, "history", "date").len(), 4);
    let br = get(&t, "cred", "BR", json!({})).await;
    assert_eq!(br["source"]["source"], "anbima");
    let di = row_of(&br, "classes", "class", "DI+");
    assert!(close(&col(&br, "classes", "median")[di], 1.05, 1e-9));
    assert!(close(&col(&br, "classes", "n")[di], 2.0, 1e-9));
    assert_eq!(
        *col(&br, "history", "date"),
        vec![json!("2026-12-09"), json!("2026-12-10")]
    );
    assert!(close(&col(&br, "history", "di_plus")[0], 1.0, 1e-9));
}

// -------------------------------------------------------------------------- CRPR

#[tokio::test(start_paused = true)]
async fn cmd_crpr_sovereign_ratings_of_three_agencies() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(&t, "crpr", "*", json!({})).await;
    assert_eq!(resp["source"]["source"], "wikipedia");
    assert_eq!(resp["notes"]["countries"], "25");
    let c0 = row_of(&resp, "ratings", "country", "Country00");
    assert_eq!(col(&resp, "ratings", "sp")[c0], "BB");
    assert_eq!(col(&resp, "ratings", "moodys")[c0], "Ba1");
    assert_eq!(col(&resp, "ratings", "sp_date")[c0], "2026-06-01");
    let one = get(&t, "crpr", "Country01", json!({})).await;
    assert_eq!(
        *col(&one, "agencies", "rating"),
        vec![json!("BBB-"), json!("BBB-"), json!("Ba1")]
    );
    let hy = get(&t, "crpr", "*", json!({ "grade": "HY" })).await;
    assert!(col(&hy, "ratings", "country").contains(&json!("Country00")));
    assert_eq!(router.count("en.wikipedia.org"), 1);
}

// ------------------------------------------------------------------------- TERMP

#[tokio::test(start_paused = true)]
async fn cmd_termp_kim_wright_premia_and_br_real_rates() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    t.unlock_with_key("fred_alfred").await;
    let us = get(&t, "termp", "US", json!({})).await;
    let y10 = row_of(&us, "premia", "tenor", "10Y");
    assert!(close(&col(&us, "premia", "premium")[y10], 0.8, 1e-9));
    assert_eq!(us["notes"]["fitted_10y"], "4.30");
    assert_eq!(us["notes"]["expected_10y"], "3.50");
    assert_eq!(col(&us, "history", "date").len(), 2);
    let br = get(&t, "termp", "BR", json!({})).await;
    assert_eq!(br["source"]["source"], "b3_swap");
    assert_eq!(br["notes"]["real_1y"], "7.00");
    let y1 = row_of(&br, "curve", "tenor", "1Y");
    assert!(close(&col(&br, "curve", "slope_vs_1y_bp")[y1], 0.0, 1e-9));
}

// ------------------------------------------------------------------------- TRACE

#[tokio::test(start_paused = true)]
async fn cmd_trace_latest_monthly_report_with_month_change() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(&t, "trace", "*", json!({})).await;
    assert_eq!(resp["source"]["source"], "finra_trace");
    assert_eq!(resp["notes"]["month"], "2026-11");
    let ig = row_of(&resp, "activity", "category", "Investment Grade");
    assert!(close(
        &col(&resp, "activity", "trades_total")[ig],
        1100.0,
        1e-9
    ));
    assert!(close(
        &col(&resp, "activity", "trades_mom_pct")[ig],
        10.0,
        1e-9
    ));
    let hy = row_of(&resp, "activity", "category", "High Yield");
    assert!(close(
        &col(&resp, "activity", "par_mn_mom_pct")[hy],
        0.0,
        1e-9
    ));
    assert!(router.count("TRACE_Public_Monthly_Report_2026-12.xlsx") >= 1);
    let oct = get(&t, "trace", "2026-10", json!({})).await;
    assert_eq!(oct["notes"]["month"], "2026-10");
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("trace", "2026-1", json!({}), NOW),
        )
        .await;
    assert!(bad.is_err());
}
