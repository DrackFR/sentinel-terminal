//! PersonalBB parity batch K through the real host path (`market.board` and the B3 side of
//! `market.option_chain`): `COMM`, `CT`, `CFVL`, `FUTOPT`, `OPTA`, `VXC`, `DSET`, `DEFI`,
//! `COT`, `FG` and B3 options in `OMON` / `OVD` / `OVME`, with personal-use sources on and
//! off, the brapi key in the vault or not, and the Rule D3 `as_of` cutoff. Synthetic
//! payloads only (never real vendor captures), served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Thursday 2026-12-10, 13:00 in New York.
const NOW: &str = "2026-12-10T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-10T17:00:00Z";
const MONTHS: &str = "FGHJKMNQUVXZ";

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
            "brapi.dev" => brapi(&path, query("underlying").or_else(|| query("asset"))),
            "publicreporting.cftc.gov" => cftc(&path),
            "cdn.cboe.com" => vx_file(&path),
            "cdn-api.cboe.com" if path.ends_with("/VIX_History.csv") => {
                b"DATE,OPEN,HIGH,LOW,CLOSE\n12/08/2026,17,17,17,17.0\n12/09/2026,16,16,16,16.0\n"
                    .to_vec()
            }
            "cdn-api.cboe.com" if path.ends_with("/VIX3M_History.csv") => {
                b"DATE,OPEN,HIGH,LOW,CLOSE\n12/09/2026,19,19,19,19.0\n".to_vec()
            }
            "api.llama.fi" | "stablecoins.llama.fi" | "yields.llama.fi" => llama(&path),
            "api.alternative.me" => FNG.as_bytes().to_vec(),
            "api.db.nomics.world" => DBN.as_bytes().to_vec(),
            _ if path.ends_with("/v7/finance/quote") => quote_batch(&query("symbols").unwrap()),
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

/// A month contract (`CLF27.NYM`) costs 60 + months from Dec 2026 (contango); a
/// continuous front (`CL=F`) 100; FX its rate; anything else 200.
fn yahoo_px(symbol: &str) -> f64 {
    match symbol {
        "EURUSD=X" => return 1.1,
        "BRL=X" => return 5.4,
        s if s.ends_with("=F") => return 100.0,
        _ => {}
    }
    let code = symbol.split('.').next().unwrap_or_default();
    let n = code.len();
    if n >= 4 && symbol.contains('.') {
        let yy: i32 = code[n - 2..].parse().unwrap_or(26);
        let m = MONTHS.find(&code[n - 3..n - 2]).unwrap_or(0) as i32;
        return 60.0 + f64::from((yy - 26) * 12 + m - 11);
    }
    200.0
}

fn quote_batch(symbols: &str) -> Vec<u8> {
    let rows: Vec<Value> = symbols
        .split(',')
        .map(|s| {
            let px = yahoo_px(s);
            json!({
                "symbol": s,
                "shortName": format!("{s} synthetic"),
                "regularMarketPrice": px,
                "regularMarketTime": ts("2026-12-10T17:00:00Z").as_second(),
                "regularMarketPreviousClose": px * 0.99,
                "currency": "USD",
                "gmtOffSetMilliseconds": 0,
            })
        })
        .collect();
    serde_json::to_vec(&json!({ "quoteResponse": { "result": rows, "error": null } })).unwrap()
}

fn brapi(path: &str, u: Option<String>) -> Vec<u8> {
    let u = u.unwrap_or_default();
    let p = path.trim_start_matches("/api/v2/");
    let v = match p {
        "futures/term-structure" => json!({ "contracts": [
            { "symbol": format!("{u}F27"), "expirationDate": "2027-01-04", "settlement": 101.0,
              "oscillationPct": 1.0, "volume": 1000, "openInterest": 5000, "date": "2026-12-09" },
            { "symbol": format!("{u}H27"), "expirationDate": "2027-03-01", "settlement": 103.0,
              "volume": 500, "openInterest": 2500, "date": "2026-12-09" },
            { "symbol": format!("{u}Z25"), "expirationDate": "2025-12-01", "settlement": 90.0,
              "date": "2025-12-01" } ] }),
        "options/expirations" | "futures/options/expirations" => {
            json!({ "expirations": ["2026-12-18", "2027-01-15", "2026-11-20"] })
        }
        "options/chain" | "futures/options/chain" => json!({
            "underlying": u, "expirationDate": "2026-12-18", "date": "2026-12-09",
            "series": [
                { "symbol": format!("{u}L380"), "side": "call", "strike": 38, "close": 2.4, "openInterest": 1000, "volume": 100 },
                { "symbol": format!("{u}L400"), "side": "call", "strike": 40, "close": 1.0, "openInterest": 4000, "volume": 300 },
                { "symbol": format!("{u}X380"), "side": "put", "strike": 38, "close": 0.3, "openInterest": 6000, "volume": 200 },
                { "symbol": format!("{u}X400"), "side": "put", "strike": 40, "close": 1.1, "openInterest": 2000, "volume": 50 } ] }),
        "options/analytics" => json!({ "analytics": [
            { "symbol": format!("{u}L400"), "model": "unsupported", "underlyingPrice": 40.0, "riskFreeRate": 0.15 } ] }),
        "futures/options/analytics" => json!({ "analytics": [
            { "symbol": format!("{u}L380"), "underlyingPrice": 40.0, "riskFreeRate": 0.15, "impliedVolatility": 0.30, "gamma": 0.08, "delta": 0.8 },
            { "symbol": format!("{u}L400"), "underlyingPrice": 40.0, "riskFreeRate": 0.15, "impliedVolatility": 0.28, "gamma": 0.12, "delta": 0.5 },
            { "symbol": format!("{u}X380"), "underlyingPrice": 40.0, "impliedVolatility": 0.33, "gamma": 0.08, "delta": -0.2 },
            { "symbol": format!("{u}X400"), "underlyingPrice": 40.0, "impliedVolatility": 0.29, "gamma": 0.12, "delta": -0.5 } ] }),
        _ => return Vec::new(),
    };
    serde_json::to_vec(&v).unwrap()
}

/// Ten weekly rows of one contract, Tuesdays 2026-10-06 … 2026-12-08 (the last one is
/// released Friday 2026-12-11, after `NOW`).
fn cftc(path: &str) -> Vec<u8> {
    let start = d(2026, 10, 6);
    let legacy = path.contains("6dca-aqww");
    let disagg = path.contains("72hh-3qpy");
    if !legacy && !disagg {
        return b"[]".to_vec();
    }
    let rows: Vec<Value> = (0..10)
        .map(|i| {
            let date = start.checked_add(jiff::Span::new().days(7 * i)).unwrap();
            let x = 1000 + i * 100;
            let mut r = json!({
                "cftc_contract_market_code": "067651",
                "market_and_exchange_names": "CRUDE OIL - SYNTHETIC EXCHANGE",
                "commodity_group_name": "NATURAL RESOURCES",
                "report_date_as_yyyy_mm_dd": format!("{date}T00:00:00.000"),
                "open_interest_all": "10000",
            });
            let o = r.as_object_mut().unwrap();
            if legacy {
                o.insert("noncomm_positions_long_all".into(), json!(x.to_string()));
                o.insert("noncomm_positions_short_all".into(), json!("500"));
                o.insert("comm_positions_long_all".into(), json!("300"));
                o.insert("comm_positions_short_all".into(), json!(x.to_string()));
            } else {
                o.insert(
                    "m_money_positions_long_all".into(),
                    json!((x * 2).to_string()),
                );
                o.insert("m_money_positions_short_all".into(), json!("400"));
            }
            r
        })
        .collect();
    serde_json::to_vec(&rows).unwrap()
}

/// VX files of the Dec 2026, Jan and Feb 2027 contracts; sessions 12-08 and 12-09.
fn vx_file(path: &str) -> Vec<u8> {
    let settle = if path.ends_with("VX_2026-12-16.csv") {
        18.0
    } else if path.ends_with("VX_2027-01-20.csv") {
        19.5
    } else if path.ends_with("VX_2027-02-17.csv") {
        20.5
    } else {
        return Vec::new();
    };
    format!(
        "Trade Date,Futures,Open,High,Low,Close,Settle,Change,Total Volume,EFP,Open Interest\n\
2026-12-08,X,0,0,0,0,{},0,1000,0,5000\n2026-12-09,X,0,0,0,0,{settle},0,2000,0,6000\n",
        settle + 0.5
    )
    .into_bytes()
}

fn llama(path: &str) -> Vec<u8> {
    let day = |s: &str| ts(&format!("{s}T00:00:00Z")).as_second();
    let v = match path {
        "/v2/historicalChainTvl" => json!([
            { "date": day("2026-12-08"), "tvl": 1.0e11 },
            { "date": day("2026-12-09"), "tvl": 1.1e11 } ]),
        "/v2/chains" => json!([
            { "name": "Ethereum", "tvl": 6.0e10, "tokenSymbol": "ETH" },
            { "name": "Solana", "tvl": 2.0e10, "tokenSymbol": "SOL" } ]),
        "/protocols" => json!([
            { "name": "Lender", "symbol": "LND", "category": "Lending", "chains": ["Ethereum"], "tvl": 3.0e10, "mcap": 6.0e9 },
            { "name": "Swapper", "category": "Dexs", "chains": ["Solana"], "tvl": 1.0e10 },
            { "name": "Exchange", "category": "CEX", "chains": ["Ethereum"], "tvl": 9.0e10 } ]),
        "/stablecoins" => json!({ "peggedAssets": [
            { "name": "Tether", "symbol": "USDT", "pegType": "peggedUSD", "pegMechanism": "fiat-backed",
              "circulating": { "peggedUSD": 100.0 }, "circulatingPrevDay": { "peggedUSD": 99.0 }, "price": 0.999 } ] }),
        "/overview/dexs" | "/overview/fees" => json!({ "total24h": 30.0, "protocols": [
            { "name": "a", "displayName": "Alpha", "total24h": 20.0, "chains": ["Ethereum"] },
            { "name": "b", "total24h": 10.0, "chains": ["Solana"] } ] }),
        "/pools" => json!({ "status": "success", "data": [
            { "chain": "Ethereum", "project": "lender", "symbol": "USDC", "tvlUsd": 5.0e8, "apy": 4.5, "stablecoin": true, "ilRisk": "no" },
            { "chain": "Solana", "project": "swapper", "symbol": "SOL-USDC", "tvlUsd": 2.0e8, "apy": 12.0, "stablecoin": false, "ilRisk": "yes" } ] }),
        _ => return Vec::new(),
    };
    serde_json::to_vec(&v).unwrap()
}

/// Two readings before `NOW` and one after it (never shown).
const FNG: &str = r#"{"data":[
  {"value":"80","value_classification":"Extreme Greed","timestamp":"1796947200"},
  {"value":"25","value_classification":"Extreme Fear","timestamp":"1796860800"},
  {"value":"40","timestamp":"1796774400"}]}"#;

const DBN: &str = r#"{"series":{"docs":[
  {"series_code":"BREPUUS.M","series_name":"Brent spot price","@frequency":"monthly",
   "period":["2026-10","2026-11","2026-12","2027-01"],"value":[61.5,62.0,"NA",63.0]}]}}"#;

// --------------------------------------------------------------------- host helpers

async fn boot(router: &Arc<Router>, personal_use: bool, brapi_key: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    let t = setup.boot().await;
    if brapi_key {
        t.unlock_with_key("brapi").await;
    }
    t
}

async fn call(t: &TestHost, op: &str, body: Value) -> Value {
    t.handle.call(ClientRole::Desktop, op, body).await.unwrap()
}

/// Asks until the background refreshes are over (virtual time).
async fn settled(t: &TestHost, op: &str, body: Value) -> Value {
    for _ in 0..600 {
        let resp = call(t, op, body.clone()).await;
        if resp["refreshing"] == json!(false) && resp["source"]["state"] != "pending" {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("{op} never settled");
}

fn board(name: &str, key: &str, params: Value, as_of: &str) -> Value {
    json!({ "board": name, "key": key, "params": params, "as_of": as_of })
}

async fn get(t: &TestHost, name: &str, key: &str, params: Value) -> Value {
    settled(t, "market.board", board(name, key, params, NOW)).await
}

/// The table `name` of an answer.
fn table<'a>(resp: &'a Value, name: &str) -> &'a Value {
    resp["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("no table {name} in {resp}"))
}

/// Column `col` of table `name` (numbers or texts).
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

// -------------------------------------------------------------------- COMM / CT / CFVL

#[tokio::test(start_paused = true)]
async fn cmd_comm_catalogue_mixes_yahoo_fronts_b3_settlements_and_spreads() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true, true).await;
    let resp = get(&t, "comm", "*", json!({})).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(resp["notes"]["b3"], "LIVE");
    let cl = row_of(&resp, "products", "id", "CL");
    assert_eq!(col(&resp, "products", "last")[cl], 100.0);
    assert_eq!(col(&resp, "products", "source")[cl], "NYMEX");
    // ICE-only roots have no Sentinel source.
    let ice = row_of(&resp, "products", "id", "B");
    assert_eq!(col(&resp, "products", "last")[ice], Value::Null);
    // A B3 agri root carries its front settlement (the expired Z25 is skipped).
    let ccm = row_of(&resp, "products", "id", "CCM");
    assert_eq!(col(&resp, "products", "contract")[ccm], "CCMF27");
    assert_eq!(col(&resp, "products", "last")[ccm], 101.0);
    // Spreads are computed from their legs.
    let types = col(&resp, "products", "type");
    assert!(types.iter().any(|t| t == "SPREAD"));
    // Facet filter.
    let energy = get(&t, "comm", "*", json!({ "cls": "energy" })).await;
    let classes = col(&energy, "products", "class");
    assert!(!classes.is_empty());
    assert!(classes
        .iter()
        .all(|c| ["CRUDE", "PRODUCTS", "GAS", "NGL", "POWER", "BIOFUEL"]
            .contains(&c.as_str().unwrap())));
    // The Rule D3 cutoff withholds an answer captured after `as_of`.
    let early = call(&t, "market.board", board("comm", "*", json!({}), BEFORE)).await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(early["tables"][0]["columns"][11]["num"]
        .as_array()
        .unwrap()
        .iter()
        .all(Value::is_null));
}

#[tokio::test(start_paused = true)]
async fn cmd_comm_without_personal_use_keeps_b3_and_never_calls_yahoo() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "comm", "*", json!({})).await;
    assert_eq!(resp["source"]["reason"], "NO_SOURCE");
    let ccm = row_of(&resp, "products", "id", "CCM");
    assert_eq!(col(&resp, "products", "last")[ccm], 101.0);
    let cl = row_of(&resp, "products", "id", "CL");
    assert_eq!(col(&resp, "products", "last")[cl], Value::Null);
    assert_eq!(router.count("/finance/quote"), 0);
}

#[tokio::test(start_paused = true)]
async fn cmd_ct_contract_tables_of_a_yahoo_root_a_b3_root_and_an_ice_root() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true, true).await;
    let cl = get(&t, "ct", "WTI", json!({})).await;
    assert_eq!(cl["notes"]["root"], "CL");
    assert_eq!(cl["source"]["source"], "yahoo");
    let syms = col(&cl, "contracts", "symbol");
    assert!(syms.len() > 20);
    assert_eq!(syms[0], "CLF27.NYM");
    assert_eq!(col(&cl, "contracts", "value")[0], 61.0);
    assert!(cl["notes"]["slope"]
        .as_str()
        .unwrap()
        .starts_with("contango"));
    assert_eq!(col(&cl, "contracts", "expiry_rule")[0], 1.0);

    let dol = get(&t, "ct", "DOL", json!({})).await;
    assert_eq!(dol["source"]["source"], "brapi");
    assert_eq!(dol["source"]["personal_use"], false);
    assert_eq!(col(&dol, "contracts", "symbol").len(), 2);
    assert_eq!(col(&dol, "contracts", "open_interest")[0], 5000.0);
    assert_eq!(col(&dol, "contracts", "expiry")[0], "2027-01-04");
    assert_eq!(col(&dol, "contracts", "expiry_rule")[0], 0.0);
    assert_eq!(router.count("futures/term-structure?asset=DOL"), 1);

    let ice = get(&t, "ct", "ICEBRENT", json!({})).await;
    assert_eq!(ice["source"]["reason"], "NOT_COVERED");
    assert!(ice["tables"].as_array().unwrap().is_empty());

    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("ct", "NOPE", json!({}), NOW),
        )
        .await;
    assert_eq!(bad.unwrap_err().code, "INVALID_ARGUMENT");
}

#[tokio::test(start_paused = true)]
async fn cmd_ct_b3_root_without_a_key_says_so() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true, false).await;
    let resp = call(&t, "market.board", board("ct", "DOL", json!({}), NOW)).await;
    assert_eq!(resp["source"]["state"], "unavailable");
    assert_eq!(resp["source"]["reason"], "VAULT_LOCKED");
    assert_eq!(router.count("brapi.dev"), 0);
}

#[tokio::test(start_paused = true)]
async fn cmd_cfvl_matrix_averages_month_strips_into_tenors() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true, true).await;
    let resp = get(
        &t,
        "cfvl",
        "OIL",
        json!({ "months": "4", "quarters": "2", "years": "1" }),
    )
    .await;
    assert_eq!(resp["notes"]["family"], "OIL");
    assert_eq!(resp["notes"]["eurusd"], "1.1000");
    let tenors = col(&resp, "matrix", "tenor");
    assert!(tenors.len() >= 4);
    let ids = col(&resp, "columns", "id");
    assert!(!ids.is_empty());
    // At least one column (WTI outright) is priced.
    let priced = ids.iter().any(|id| {
        col(&resp, "matrix", id.as_str().unwrap())
            .iter()
            .any(Value::is_number)
    });
    assert!(priced, "{resp}");
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("cfvl", "OIL", json!({ "tenor": "WEEKLY" }), NOW),
        )
        .await;
    assert_eq!(bad.unwrap_err().code, "INVALID_ARGUMENT");
}

// ------------------------------------------------------------------- FUTOPT / OPTA

#[tokio::test(start_paused = true)]
async fn cmd_futopt_b3_futures_options_keep_brapi_greeks() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "futopt", "CCM", json!({})).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "brapi");
    // The past expiry is dropped; the nearest is the default.
    assert_eq!(
        *col(&resp, "expiries", "expiry"),
        vec![json!("2026-12-18"), json!("2027-01-15")]
    );
    assert_eq!(resp["notes"]["expiry"], "2026-12-18");
    assert_eq!(resp["notes"]["iv_mode"], "brapi");
    assert_eq!(
        *col(&resp, "chain", "strike"),
        vec![json!(38.0), json!(40.0)]
    );
    assert_eq!(col(&resp, "chain", "call_iv")[1], 0.28);
    assert_eq!(col(&resp, "chain", "put_oi")[0], 6000.0);
    assert_eq!(router.count("futures/options/chain"), 1);
}

#[tokio::test(start_paused = true)]
async fn cmd_opta_b3_aggregates_with_host_implied_vols() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "opta", "PETR4", json!({ "n": "2" })).await;
    assert_eq!(resp["source"]["source"], "brapi");
    assert_eq!(resp["notes"]["iv_mode"], "own");
    assert_eq!(resp["notes"]["expiries"], "2026-12-18,2027-01-15");
    // Two identical expiries: puts 8000 x 2 over calls 5000 x 2.
    assert_eq!(resp["notes"]["pcr_oi"], "1.600");
    assert_eq!(resp["notes"]["spot"], "40.00");
    assert!(resp["notes"]["max_pain"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .is_ok());
    assert_ne!(resp["notes"]["gex_series"], "0");
    assert_eq!(
        *col(&resp, "strikes", "call_oi"),
        vec![json!(2000.0), json!(8000.0)]
    );
    assert_eq!(col(&resp, "expiries", "expiry").len(), 2);
    // A US underlying needs personal use (off here): no Yahoo call.
    let us = call(&t, "market.board", board("opta", "AAPL", json!({}), NOW)).await;
    assert_eq!(us["source"]["reason"], "NO_SOURCE");
    assert_eq!(router.count("finance/options"), 0);
}

// ----------------------------------------------------------------- OPOS (SPEC-0036)

#[tokio::test(start_paused = true)]
async fn cmd_opos_b3_positioning_gex_dex_walls_and_regime() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "opos", "PETR4", json!({ "n": "2", "band": "ALL" })).await;
    assert_eq!(resp["source"]["source"], "brapi");
    assert_eq!(resp["notes"]["expiries"], "2026-12-18,2027-01-15");
    assert_eq!(resp["notes"]["spot"], "40.00");
    // Puts 8000 x 2 over calls 5000 x 2.
    assert_eq!(resp["notes"]["pcr_oi"], "1.600");
    // OI walls: calls peak at 40 (4000), puts at 38 (6000).
    assert_eq!(resp["notes"]["oi_call_wall"], "40.00");
    assert_eq!(resp["notes"]["oi_put_wall"], "38.00");
    assert_ne!(resp["notes"]["gex_series"], "0");
    // Host Black-Scholes deltas (brapi has none on equities); a leg whose price has no
    // implied vol inside the no-arbitrage band gets none.
    assert_ne!(resp["notes"]["dex_series"], "0");
    assert!(resp["notes"]["net_dex"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .is_ok());
    assert!(resp["notes"]["regime"].as_str().unwrap().ends_with("moves"));
    assert_eq!(
        *col(&resp, "strikes", "strike"),
        vec![json!(38.0), json!(40.0)]
    );
    assert_eq!(
        *col(&resp, "strikes", "net_oi"),
        vec![json!(-10000.0), json!(4000.0)]
    );
    // The cumulative GEX ends at the net GEX.
    let cum = col(&resp, "strikes", "cum_gex");
    let net: f64 = resp["notes"]["net_gex"].as_str().unwrap().parse().unwrap();
    assert!((cum[1].as_f64().unwrap() - net).abs() < 1.0);
    let kinds = col(&resp, "walls", "kind");
    assert!(kinds.contains(&json!("Call OI")) && kinds.contains(&json!("Put OI")));
    assert_eq!(col(&resp, "expiries", "expiry").len(), 2);
    // OPOS and OPTA share the cached chain snapshots: no new chain request.
    let chains = router.count("options/chain");
    get(&t, "opta", "PETR4", json!({ "n": "2" })).await;
    assert_eq!(router.count("options/chain"), chains);
    // The default band (±20 %) keeps both strikes around 40.
    let banded = get(&t, "opos", "PETR4", json!({ "n": "2" })).await;
    assert_eq!(banded["notes"]["band"], "20");
    assert_eq!(col(&banded, "strikes", "strike").len(), 2);
    // Crypto underlyings have no options venue wired: a statement, no request.
    let crypto = call(&t, "market.board", board("opos", "BTC", json!({}), NOW)).await;
    assert_eq!(crypto["source"]["reason"], "NO_SOURCE");
    assert!(crypto["notes"]["why"].as_str().unwrap().contains("Deribit"));
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("opos", "PETR4", json!({ "band": "7" }), NOW),
        )
        .await;
    assert_eq!(bad.unwrap_err().code, "INVALID_ARGUMENT");
}

#[tokio::test(start_paused = true)]
async fn cmd_opos_withholds_a_snapshot_captured_after_the_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    get(&t, "opos", "PETR4", json!({ "n": "1" })).await;
    let early = call(
        &t,
        "market.board",
        board("opos", "PETR4", json!({ "n": "1" }), BEFORE),
    )
    .await;
    assert!(early["tables"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["name"] != "strikes"));
}

// ----------------------------------------------------------- OMON / OVD / OVME (B3)

fn chain_req(symbol: &str, view: &str, expiry: Option<i64>, as_of: &str) -> Value {
    json!({ "symbol": symbol, "expiry": expiry, "view": view, "as_of": as_of })
}

#[tokio::test(start_paused = true)]
async fn cmd_omon_b3_chain_comes_from_brapi_with_host_ivs() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = settled(
        &t,
        "market.option_chain",
        chain_req("PETR4.SA", "chain", None, NOW),
    )
    .await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "brapi");
    assert_eq!(resp["source"]["personal_use"], false);
    assert_eq!(resp["underlying"]["price"], 40.0);
    assert_eq!(resp["underlying"]["currency"], "BRL");
    let dec18 = ts("2026-12-18T00:00:00Z").as_second();
    assert_eq!(resp["expiry"], dec18);
    assert_eq!(resp["expiries"].as_array().unwrap().len(), 2);
    let contracts = resp["contracts"].as_array().unwrap();
    assert_eq!(contracts.len(), 4);
    assert_eq!(contracts[0]["side"], "call");
    assert!(contracts
        .iter()
        .all(|c| c["iv"].as_f64().is_some_and(|v| v > 0.0 && v < 3.0)));
    assert_eq!(router.count("/options/chain?underlying=PETR4"), 1);
    // An unlisted expiry is refused.
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.option_chain",
            chain_req("PETR4.SA", "chain", Some(dec18 + 86_400), NOW),
        )
        .await;
    assert_eq!(bad.unwrap_err().code, "INVALID_ARGUMENT");
}

#[tokio::test(start_paused = true)]
async fn cmd_ovd_b3_overview_summarises_spread_expiries() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = settled(
        &t,
        "market.option_chain",
        chain_req("PETR4.SA", "overview", None, NOW),
    )
    .await;
    let sums = resp["summaries"].as_array().unwrap();
    assert_eq!(sums.len(), 2);
    assert_eq!(sums[0]["call_open_interest"], 5000.0);
    assert_eq!(sums[0]["put_open_interest"], 8000.0);
    assert!(sums[0]["atm_iv"].as_f64().is_some());
    assert!(!sums[0]["smile"].as_array().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn cmd_ovme_b3_prefill_needs_the_brapi_key() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    t.unlock().await;
    let resp = call(
        &t,
        "market.option_chain",
        chain_req("PETR4.SA", "chain", None, NOW),
    )
    .await;
    assert_eq!(resp["source"]["reason"], "MISSING_CREDENTIAL");
    assert_eq!(router.count("brapi.dev"), 0);
    // With the key the prefill has a spot and per-strike IVs; a cutoff before the
    // capture withholds it.
    t.put_key("brapi", CANARY).await;
    let ok = settled(
        &t,
        "market.option_chain",
        chain_req("PETR4.SA", "chain", None, NOW),
    )
    .await;
    assert_eq!(ok["underlying"]["price"], 40.0);
    let early = call(
        &t,
        "market.option_chain",
        chain_req("PETR4.SA", "chain", None, BEFORE),
    )
    .await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(early["contracts"].as_array().unwrap().is_empty());
}

// -------------------------------------------------------------------------- VXC

#[tokio::test(start_paused = true)]
async fn cmd_vxc_term_structure_from_cfe_settlements() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "vxc", "*", json!({ "months": "3" })).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "cboe");
    assert_eq!(resp["notes"]["as_of"], "2026-12-09");
    assert_eq!(resp["notes"]["m1"], "18.000");
    assert_eq!(resp["notes"]["m2"], "19.500");
    assert_eq!(resp["notes"]["state"], "contango");
    assert_eq!(resp["notes"]["vix"], "16.00");
    assert_eq!(
        *col(&resp, "curve", "settle"),
        vec![json!(18.0), json!(19.5), json!(20.5)]
    );
    assert_eq!(col(&resp, "curve", "change")[0], -0.5);
    let syms = col(&resp, "indexes", "symbol");
    assert_eq!(syms.len(), 2);
    assert_eq!(col(&resp, "history", "m1").len(), 2);
    // A Desktop cutoff before the capture withholds the answer.
    let early = call(
        &t,
        "market.board",
        board("vxc", "*", json!({ "months": "3" }), BEFORE),
    )
    .await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
}

// -------------------------------------------------------------------------- DSET

#[tokio::test(start_paused = true)]
async fn cmd_dset_catalogue_and_a_long_form_pivot() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let cat = call(&t, "market.board", board("dset", "*", json!({}), NOW)).await;
    assert_eq!(cat["source"]["state"], "live");
    assert_eq!(col(&cat, "catalog", "id").len(), 10);
    assert_eq!(router.count("db.nomics"), 0);
    let resp = get(&t, "dset", "OILPX", json!({ "periods": "6" })).await;
    assert_eq!(resp["source"]["source"], "dbnomics");
    assert_eq!(resp["notes"]["publisher"], "EIA");
    assert_eq!(col(&resp, "pivot", "period").len(), 4);
    assert_eq!(col(&resp, "pivot", "value")[2], Value::Null);
    // 2027-01 lies after December 2026: a projection.
    assert_eq!(
        *col(&resp, "pivot", "forecast"),
        vec![json!(0.0), json!(0.0), json!(0.0), json!(1.0)]
    );
    assert_eq!(router.count("/series/EIA/STEO"), 1);
}

// -------------------------------------------------------------------- DEFI / FG

#[tokio::test(start_paused = true)]
async fn cmd_defi_overview_and_views_from_defillama() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let over = get(&t, "defi", "*", json!({})).await;
    assert_eq!(over["source"]["source"], "defillama");
    assert_eq!(over["notes"]["total_tvl"], "110000000000");
    assert_eq!(over["notes"]["change_1d_pct"], "10.00");
    assert_eq!(col(&over, "chains", "share_pct")[0], 75.0);
    let protocols = get(&t, "defi", "PROTOCOLS", json!({})).await;
    // CEX rows are hidden unless asked for.
    assert_eq!(
        *col(&protocols, "protocols", "name"),
        vec![json!("Lender"), json!("Swapper")]
    );
    assert_eq!(col(&protocols, "protocols", "mcap_tvl")[0], 0.2);
    let stables = get(&t, "defi", "STABLE", json!({})).await;
    assert!((col(&stables, "stables", "depeg_pct")[0].as_f64().unwrap() + 0.1).abs() < 1e-9);
    let dex = get(&t, "defi", "DEX", json!({ "chain": "solana" })).await;
    assert_eq!(col(&dex, "dexs", "name").len(), 1);
    let yields = get(&t, "defi", "YIELDS", json!({ "stable": "1" })).await;
    assert_eq!(*col(&yields, "yields", "symbol"), vec![json!("USDC")]);
}

#[tokio::test(start_paused = true)]
async fn cmd_fg_reading_history_and_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "fg", "*", json!({})).await;
    assert_eq!(resp["source"]["source"], "alternative_me");
    // 1796947200 = 2026-12-11, after `NOW`: never shown.
    assert_eq!(resp["notes"]["value"], "25");
    assert_eq!(resp["notes"]["label"], "Extreme Fear");
    assert_eq!(resp["notes"]["prev_day"], "40");
    assert_eq!(
        *col(&resp, "history", "value"),
        vec![json!(40.0), json!(25.0)]
    );
    assert_eq!(router.count("limit=2000"), 1);
}

// -------------------------------------------------------------------------- COT

#[tokio::test(start_paused = true)]
async fn cmd_cot_screen_and_history_hide_unreleased_weeks() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let screen = get(&t, "cot", "*", json!({})).await;
    assert_eq!(screen["source"]["source"], "cftc");
    assert_eq!(*col(&screen, "screen", "code"), vec![json!("067651")]);
    // The 2026-12-08 week is released on Friday 2026-12-11, after `NOW`.
    assert_eq!(col(&screen, "screen", "as_of")[0], "2026-12-01");
    // SPEC = managed money where the disaggregated report exists: 2 x 1800 - 400.
    assert_eq!(col(&screen, "screen", "class")[0], "MM");
    assert_eq!(col(&screen, "screen", "net")[0], 3200.0);
    assert_eq!(col(&screen, "screen", "net_change")[0], 200.0);
    assert_eq!(col(&screen, "screen", "cot_index")[0], 100.0);

    let hist = get(
        &t,
        "cot",
        "067651",
        json!({ "class": "NONCOMM", "window": "1Y" }),
    )
    .await;
    assert_eq!(hist["notes"]["resolved_class"], "NONCOMM");
    let nets = col(&hist, "history", "net");
    assert_eq!(nets.len(), 9);
    assert_eq!(nets[8], 1300.0);
    assert_eq!(hist["notes"]["net"], "1300");

    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("cot", "*", json!({ "class": "WHALES" }), NOW),
        )
        .await;
    assert_eq!(bad.unwrap_err().code, "INVALID_ARGUMENT");
}
