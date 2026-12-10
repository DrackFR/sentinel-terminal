//! PersonalBB parity batch T (FX and global flows) through the real host path
//! (`market.board`): `USD`, `LIQ`, `FLOW`, `FRD`, `FXFM`, `FXFC`, `BRMFX`, `SDRV`, `FEDS`
//! and the FX contributors of `ALLQ`, with personal-use sources on and off, keys in the
//! vault or not, and the Rule D3 `as_of` cutoff. Synthetic payloads only (never real
//! vendor captures), served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write as _;
use std::sync::{Arc, Mutex};

use common::*;
use jiff::civil::Date;
use jiff::ToSpan;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Thursday 2026-12-10, 13:00 in New York.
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
            "api.stlouisfed.org" => fred(
                &query("series_id").unwrap_or_default(),
                &query("observation_start").unwrap_or_default(),
            ),
            "api.bcb.gov.br" => sgs(
                &path,
                &query("dataInicial").unwrap_or_default(),
                &query("dataFinal").unwrap_or_default(),
            ),
            "olinda.bcb.gov.br" => FOCUS.as_bytes().to_vec(),
            "www.federalreserve.gov" => fed(&path),
            "www.ecb.europa.eu" => ECB_XML.as_bytes().to_vec(),
            "arquivos.b3.com.br" => bdi(&path),
            "kgc0418-tdw-data-0.s3.amazonaws.com" => dtcc(&path),
            "brapi.dev" => brapi(
                &path,
                &query("asset").unwrap_or_default(),
                &query("currency").unwrap_or_default(),
            ),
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

/// The weekdays of `[from, to]`.
fn weekdays(from: Date, to: Date) -> Vec<Date> {
    let mut out = Vec::new();
    let mut d = from;
    while d <= to {
        if d.weekday().to_monday_one_offset() <= 5 {
            out.push(d);
        }
        d = d.checked_add(1.day()).unwrap();
    }
    out
}

/// The last published day of every series (the day before `NOW`).
const LAST: Date = Date::constant(2026, 12, 9);

/// A smooth synthetic level per FRED id: rates around their typical level, FX around
/// its usual quote, balance-sheet items in US$ million.
fn fred_level(id: &str, i: usize) -> f64 {
    let wiggle = ((i as f64) / 7.0).sin() * 0.01;
    let base = match id {
        "WALCL" => 7_000_000.0,
        "RRPONTSYD" => 300.0,
        "WTREGEN" => 800_000.0,
        "M2SL" => 21_000.0 + i as f64,
        "DEXUSEU" => 1.10,
        "DEXJPUS" => 150.0,
        "DEXUSUK" => 1.27,
        s if s.starts_with("DTWEX") => 120.0,
        s if s.starts_with("DGS") || s == "DFF" => 4.0,
        s if s.starts_with("IRLTLT") => 3.0,
        s if s.starts_with("IR3TIB") || s == "ECBESTRVOLWGTTRMDMNRT" || s == "IUDSOIA" => 2.0,
        _ => 1.0,
    };
    if id == "M2SL" {
        base
    } else {
        base * (1.0 + wiggle)
    }
}

fn fred(id: &str, start: &str) -> Vec<u8> {
    let from: Date = start.parse().unwrap_or(Date::constant(2016, 1, 1));
    let obs: Vec<Value> = weekdays(from, LAST)
        .iter()
        .enumerate()
        .map(
            |(i, d)| json!({ "date": d.to_string(), "value": format!("{:.6}", fred_level(id, i)) }),
        )
        .collect();
    serde_json::to_vec(&json!({ "observations": obs })).unwrap()
}

fn br_date(s: &str) -> Option<Date> {
    let mut p = s.split('/');
    let (d, m, y) = (p.next()?, p.next()?, p.next()?);
    Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).ok()
}

fn sgs(path: &str, from: &str, to: &str) -> Vec<u8> {
    let Some(code) = path
        .split("bcdata.sgs.")
        .nth(1)
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return Vec::new();
    };
    let (Some(from), Some(to)) = (br_date(from), br_date(to)) else {
        return Vec::new();
    };
    let to = to.min(LAST);
    let rows: Vec<Value> = weekdays(from, to)
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let v = match code {
                1 => 5.0 + ((i as f64) / 5.0).sin() * 0.05,
                4_389 => 10.5,
                27_810 | 27_815 => 5_000_000.0 + i as f64 * 1_000.0,
                _ => 100.0,
            };
            json!({ "data": format!("{:02}/{:02}/{}", d.day(), d.month(), d.year()), "valor": format!("{v:.4}") })
        })
        .collect();
    if rows.is_empty() {
        return Vec::new();
    }
    serde_json::to_vec(&rows).unwrap()
}

const FOCUS: &str = r#"{"value":[
 {"Indicador":"Câmbio","Data":"2026-12-04","DataReferencia":"2026","Media":5.40,"Mediana":5.41,"DesvioPadrao":0.05,"Minimo":5.20,"Maximo":5.60,"numeroRespondentes":80,"baseCalculo":0},
 {"Indicador":"Câmbio","Data":"2026-12-04","DataReferencia":"2027","Media":5.55,"Mediana":5.50,"DesvioPadrao":0.15,"Minimo":5.00,"Maximo":6.20,"numeroRespondentes":78,"baseCalculo":0},
 {"Indicador":"Câmbio","Data":"2026-11-27","DataReferencia":"2027","Media":5.52,"Mediana":5.45,"DesvioPadrao":0.15,"Minimo":5.00,"Maximo":6.10,"numeroRespondentes":77,"baseCalculo":0}]}"#;

const ECB_XML: &str = "<gesmes:Envelope><Cube><Cube time='2026-12-09'><Cube currency='USD' rate='1.1000'/><Cube currency='JPY' rate='165.00'/><Cube currency='BRL' rate='5.5000'/></Cube></Cube></gesmes:Envelope>";

/// The Fed feeds: one statement (hawkish), one speech (dovish), one item after `NOW`.
fn fed(path: &str) -> Vec<u8> {
    let item = |title: &str, link: &str, date: &str| {
        format!("<item><title>{title}</title><link>https://www.federalreserve.gov{link}</link><description>x</description><pubDate>{date}</pubDate></item>")
    };
    let rss = |items: String| {
        format!("<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>x</title>{items}</channel></rss>").into_bytes()
    };
    let page = |text: &str| {
        format!("<html><body><nav>menu</nav><div id=\"article\"><p>{text}</p></div><div id=\"lastUpdate\">x</div></body></html>").into_bytes()
    };
    match path {
        "/feeds/press_monetary.xml" => rss(item("Federal Reserve issues FOMC statement", "/newsevents/pressreleases/monetary20261118a.htm", "Wed, 18 Nov 2026 19:00:00 GMT")),
        "/feeds/speeches.xml" => rss(format!(
            "{}{}",
            item("Governor speaks on the outlook", "/newsevents/speech/gov20261201a.htm", "Tue, 01 Dec 2026 15:00:00 GMT"),
            item("Future speech", "/newsevents/speech/gov20261211a.htm", "Fri, 11 Dec 2026 15:00:00 GMT"),
        )),
        "/feeds/testimony.xml" => rss(String::new()),
        "/newsevents/pressreleases/monetary20261118a.htm" => {
            page("Inflation remains elevated. The Committee decided to raise the target range for the federal funds rate.")
        }
        "/newsevents/speech/gov20261201a.htm" => page("The labor market has softened and inflation has eased. It may be appropriate to cut the policy rate."),
        _ => Vec::new(),
    }
}

/// B3 BDI: the bulletin of 2026-12-09; foreign investors buy R$ (day × 1,000) thousand
/// month to date and sell R$ (day × 900) thousand.
fn bdi(path: &str) -> Vec<u8> {
    let p = path.trim_start_matches("/bdi/table/");
    if p == "workday" {
        return b"\"2026-12-09T00:00:00\"".to_vec();
    }
    let parts: Vec<&str> = p.split('/').collect();
    let Some(day) = parts.get(1).and_then(|d| d.parse::<Date>().ok()) else {
        return Vec::new();
    };
    if day.month() != 12 {
        return Vec::new();
    }
    let v = match parts[0] {
        "SharesInvesVolum" => {
            let n = f64::from(day.day());
            json!({ "table": {
                "columns": [{"name":"Investor"},{"name":"Buy"},{"name":"BuyPart"},{"name":"Sell"},{"name":"SellPart"}],
                "values": [["Investidor Estrangeiro", n * 1000.0, 55.0, n * 900.0, 50.0],
                           ["Investidor Individual", n * 100.0, 10.0, n * 150.0, 12.0]],
                "texts": [{"textPt": format!("Dados acumulados do início do mês até o dia {:02}/12/2026.", day.day())}] } })
        }
        "SharesInvesVolumMonthly" => json!({ "table": {
            "columns": [{"name":"Investor"},{"name":"VistaRS"},{"name":"VistaPart"}],
            "values": [["Investidor Estrangeiro", 50000.0, 55.0]],
            "texts": [{"textPt": "Volume do mês anterior (Novembro)."}] } }),
        _ => return Vec::new(),
    };
    serde_json::to_vec(&v).unwrap()
}

/// DTCC: the rates file of 2026-12-09 (two swaps, one cancelled trade).
fn dtcc(path: &str) -> Vec<u8> {
    if path != "/cftc/eod/CFTC_CUMULATIVE_RATES_2026_12_09.zip" {
        return Vec::new();
    }
    let csv = "Dissemination Identifier,Action type,Event type,Execution Timestamp,Effective Date,Expiration Date,Platform identifier,Cleared,Notional amount-Leg 1,Notional currency-Leg 1,Notional amount-Leg 2,Notional currency-Leg 2,UPI FISN\n\
1,NEWT,TRAD,2026-12-09T14:00:00Z,2026-12-11,2036-12-11,XOFF,Y,\"250,000,000+\",USD,,,NA/O Fix Flt OIS USD\n\
2,NEWT,TRAD,2026-12-09T15:00:00Z,2026-12-11,2028-12-11,BBSF,Y,100000000,USD,,,NA/O Fix Flt OIS USD\n\
3,NEWT,TRAD,2026-12-09T16:00:00Z,2026-12-11,2031-12-11,BBSF,N,50000000,EUR,,,NA/O Fix Flt EUR\n\
3,CANC,TRAD,2026-12-09T16:30:00Z,,,BBSF,N,50000000,EUR,,,NA/O Fix Flt EUR\n";
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        z.start_file(
            "CFTC_CUMULATIVE_RATES_2026_12_09.csv",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        z.write_all(csv.as_bytes()).unwrap();
        z.finish().unwrap();
    }
    buf.into_inner()
}

fn brapi(path: &str, asset: &str, pairs: &str) -> Vec<u8> {
    let v = match path.trim_start_matches("/api/") {
        "v2/currency/available" => json!({ "currencies": [
            { "name": "USD-BRL", "currency": "Dólar Americano/Real Brasileiro" },
            { "name": "EUR-BRL", "currency": "Euro/Real Brasileiro" } ] }),
        "v2/crypto/available" => json!({ "coins": ["BTC", "ETH"] }),
        "v2/currency" => {
            let all = [
                json!({ "fromCurrency": "USD", "toCurrency": "BRL", "bidPrice": "5.40", "askPrice": "5.42",
                        "percentageChange": "0.5", "updatedAtTimestamp": "1796918400" }),
                json!({ "fromCurrency": "EUR", "toCurrency": "USD", "bidPrice": "1.1001", "askPrice": "1.1003",
                        "updatedAtTimestamp": "1796918400" }),
            ];
            let rows: Vec<Value> = all
                .into_iter()
                .filter(|q| {
                    let id = format!(
                        "{}-{}",
                        q["fromCurrency"].as_str().unwrap(),
                        q["toCurrency"].as_str().unwrap()
                    );
                    pairs.split(',').any(|p| p == id)
                })
                .collect();
            json!({ "currency": rows })
        }
        "v2/crypto" => {
            json!({ "coins": [ { "coin": "BTC", "currency": "BRL", "regularMarketPrice": 500000,
              "regularMarketTime": 1796918400 } ] })
        }
        "v2/futures/term-structure" if asset == "DDI" => json!({ "contracts": [
            { "symbol": "DDIF27", "expirationDate": "2027-01-04", "settlement": 5.10, "date": "2026-12-09" },
            { "symbol": "DDIN27", "expirationDate": "2027-07-01", "settlement": 5.40, "date": "2026-12-09" },
            { "symbol": "DDIF28", "expirationDate": "2028-01-03", "settlement": 5.70, "date": "2026-12-09" } ] }),
        _ => return Vec::new(),
    };
    serde_json::to_vec(&v).unwrap()
}

fn quote_batch(symbols: &str) -> Vec<u8> {
    let rows: Vec<Value> = symbols
        .split(',')
        .map(|s| {
            let px = match s {
                "EURUSD=X" => 1.1002,
                "USDBRL=X" => 5.41,
                _ => 1.0,
            };
            json!({
                "symbol": s,
                "shortName": format!("{s} synthetic"),
                "regularMarketPrice": px,
                "regularMarketTime": ts("2026-12-10T17:00:00Z").as_second(),
                "regularMarketPreviousClose": px,
                "currency": "USD",
                "gmtOffSetMilliseconds": 0,
            })
        })
        .collect();
    serde_json::to_vec(&json!({ "quoteResponse": { "result": rows, "error": null } })).unwrap()
}

// --------------------------------------------------------------------- host helpers

async fn boot(router: &Arc<Router>, personal_use: bool, keys: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    let t = setup.boot().await;
    if keys {
        t.unlock_with_key("brapi").await;
        t.put_key("fred_alfred", CANARY).await;
    }
    t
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
        .unwrap_or_else(|| panic!("no column {col} in table {name}"));
    c.get("num")
        .or_else(|| c.get("text"))
        .and_then(Value::as_array)
        .unwrap()
}

fn note(resp: &Value, name: &str) -> String {
    resp["notes"][name]
        .as_str()
        .unwrap_or_else(|| panic!("no note {name} in {}", resp["notes"]))
        .to_owned()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

// ---------------------------------------------------------------------------- tests

#[tokio::test(start_paused = true)]
async fn cmd_usd_dollar_board_joins_broad_index_ptax_flows_and_the_ddi_curve() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "usd", "*", json!({ "years": "2Y" })).await;
    assert_eq!(resp["source"]["personal_use"], false);
    assert!(note(&resp, "ptax_last").contains("2026-12-09"));
    assert!(note(&resp, "broad_last").contains("2026-12-09"));
    assert_ne!(note(&resp, "vol21"), "—");
    assert!(!col(&resp, "history", "date").is_empty());
    assert!(!col(&resp, "flow", "period").is_empty());
    assert_eq!(col(&resp, "ddi", "contract").len(), 3);
    assert_ne!(note(&resp, "cupom_360"), "—");
    // The Rule D3 cutoff withholds an answer captured after `as_of`.
    let early = call(&t, board("usd", "*", json!({ "years": "2Y" }), BEFORE)).await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
}

#[tokio::test(start_paused = true)]
async fn cmd_usd_without_keys_keeps_the_keyless_bcb_series() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "usd", "*", json!({})).await;
    assert!(note(&resp, "ptax_last").contains("2026-12-09"));
    assert!(resp["notes"].get("broad_last").is_none());
    assert_eq!(router.count("api.stlouisfed.org"), 0);
    assert_eq!(router.count("brapi.dev"), 0);
}

#[tokio::test(start_paused = true)]
async fn cmd_liq_net_liquidity_is_walcl_less_rrp_and_tga() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "liq", "GLOBAL", json!({ "years": "2Y" })).await;
    let walcl = note(&resp, "walcl")
        .replace(',', "")
        .parse::<f64>()
        .unwrap();
    let net = note(&resp, "net").replace(',', "").parse::<f64>().unwrap();
    assert!(net < walcl && net > 0.0, "net {net} walcl {walcl}");
    assert!(!col(&resp, "net", "date").is_empty());
    assert!(!table(&resp, "money")["columns"]
        .as_array()
        .unwrap()
        .is_empty());
    let other = call(&t, board("liq", "PETR4", json!({}), NOW)).await;
    assert_eq!(other["source"]["reason"], "NOT_COVERED");
}

#[tokio::test(start_paused = true)]
async fn cmd_flow_b3_investor_flows_and_bcb_fx_flow() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "flow", "*", json!({ "freq": "M" })).await;
    assert_eq!(note(&resp, "bulletin"), "2026-12-09");
    assert_eq!(note(&resp, "cutoff"), "2026-12-09");
    // Month to date on the 9th: buy 9,000 thousand, sell 8,100 thousand → +900,000 R$.
    assert_eq!(note(&resp, "foreign_mtd_net").replace(',', ""), "900000");
    assert!(!col(&resp, "b3_daily", "date").is_empty());
    assert!(!col(&resp, "fx", "period").is_empty());
    assert!(!col(&resp, "b3_month", "investor").is_empty());
}

#[tokio::test(start_paused = true)]
async fn cmd_bas_b3_investor_flow_and_honest_empty_broker_tables() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "bas", "PETR4", json!({})).await;
    assert_eq!(resp["source"]["source"], "b3");
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(note(&resp, "bulletin"), "2026-12-09");
    assert_eq!(note(&resp, "cutoff"), "2026-12-09");
    assert_eq!(note(&resp, "foreign_mtd_net").replace(',', ""), "900000");
    assert!(note(&resp, "scope").contains("B3-wide"));
    // Per-broker activity is licensed data: the table is frozen and always empty.
    assert!(note(&resp, "brokers").starts_with("LICENSED_ONLY"));
    assert!(col(&resp, "brokers", "broker").is_empty());
    assert!(col(&resp, "brokers", "net").is_empty());
    // Investor rows: net = buy − sell and gross = buy + sell for every row.
    let inv = col(&resp, "investors", "investor");
    assert!(inv.contains(&json!("foreign")));
    for i in 0..inv.len() {
        let (b, s) = (
            num(&col(&resp, "investors", "buy")[i]),
            num(&col(&resp, "investors", "sell")[i]),
        );
        assert!((num(&col(&resp, "investors", "net")[i]) - (b - s)).abs() < 1e-6);
        assert!((num(&col(&resp, "investors", "gross")[i]) - (b + s)).abs() < 1e-6);
    }
    // The running sum of the per-cut-off flows ends at the sum of the flows.
    let daily: f64 = col(&resp, "daily", "foreign")
        .iter()
        .filter_map(Value::as_f64)
        .sum();
    let cum = col(&resp, "daily", "foreign_cum");
    assert!((cum.last().and_then(Value::as_f64).unwrap() - daily).abs() < 1e-6);
    // `*` is the whole market; a non-B3 symbol gets the statement and no request.
    assert!(get(&t, "bas", "*", json!({})).await["notes"]["scope"].is_null());
    let bdi = router.count("/bdi/");
    let us = call(&t, board("bas", "AAPL", json!({}), NOW)).await;
    assert!(note(&us, "why").starts_with("NOT_B3"));
    assert!(us["tables"].as_array().unwrap().is_empty());
    assert_eq!(router.count("/bdi/"), bdi);
    // Rule D3: a bulletin captured after the cutoff is withheld.
    let early = call(&t, board("bas", "*", json!({}), BEFORE)).await;
    assert!(early["tables"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["name"] != "investors"));
}

#[tokio::test(start_paused = true)]
async fn cmd_frd_forward_strip_from_official_spot_and_curves() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(
        &t,
        "frd",
        "EURUSD",
        json!({ "date": "2027-06-10", "from": "3M", "to": "1Y" }),
    )
    .await;
    assert_eq!(note(&resp, "pair"), "EURUSD");
    assert_eq!(note(&resp, "spot_source"), "official");
    let tenors = col(&resp, "forwards", "tenor");
    assert_eq!(tenors.len(), 15);
    // EUR rates (2–3 %) below USD (4 %): EURUSD forwards trade at a premium.
    let outright = col(&resp, "forwards", "outright");
    let spot: f64 = note(&resp, "spot").parse().unwrap();
    assert!(num(outright.last().unwrap()) > spot);
    assert_eq!(note(&resp, "broken_days"), "182");
    assert!(resp["notes"].get("fwdfwd_points").is_some());
    assert!(!col(&resp, "curves", "ccy").is_empty());
}

#[tokio::test(start_paused = true)]
async fn cmd_frd_live_spot_is_personal_use_only() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true, true).await;
    let resp = get(&t, "frd", "EURUSD", json!({})).await;
    assert_eq!(note(&resp, "spot_source"), "yahoo");
    assert_eq!(resp["source"]["personal_use"], true);
    let off = Arc::new(Router::default());
    let t2 = boot(&off, false, true).await;
    let resp = get(&t2, "frd", "EURUSD", json!({})).await;
    assert_eq!(note(&resp, "spot_source"), "official");
    assert_eq!(off.count("EURUSD=X"), 0);
}

#[tokio::test(start_paused = true)]
async fn cmd_fxfm_ranges_and_probabilities_from_realized_vol() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(
        &t,
        "fxfm",
        "USDBRL",
        json!({ "calc": "ABOVE", "level": "5.5", "horizon": "30" }),
    )
    .await;
    assert_ne!(note(&resp, "vol"), "—");
    assert!(!col(&resp, "ranges", "horizon").is_empty());
    let p: f64 = note(&resp, "calc_prob").parse().unwrap();
    assert!((0.0..=100.0).contains(&p));
    let typed = get(&t, "fxfm", "USDBRL", json!({ "vol": "15" })).await;
    assert_eq!(note(&typed, "vol"), "15.00");
}

#[tokio::test(start_paused = true)]
async fn cmd_fxfc_focus_survey_models_and_forward_per_year_end() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "fxfc", "USDBRL", json!({})).await;
    assert_eq!(note(&resp, "focus_this_year"), "5.4100");
    assert_eq!(note(&resp, "focus_next_year"), "5.5000");
    let who = col(&resp, "forecasts", "contributor");
    assert!(who.iter().any(|w| w == "Focus median"));
    assert!(who.iter().any(|w| w == "Random walk"));
    assert!(who.iter().any(|w| w == "Forward (covered parity)"));
    assert_eq!(col(&resp, "survey_history", "date").len(), 3);
    let eur = get(&t, "fxfc", "EURUSD", json!({})).await;
    assert!(eur["notes"].get("surveys").is_some());
}

#[tokio::test(start_paused = true)]
async fn cmd_brmfx_catalogue_and_quotes_need_the_brapi_key() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "brmfx", "FX", json!({})).await;
    assert_eq!(note(&resp, "matches"), "2");
    assert!(!col(&resp, "catalog", "id").is_empty());
    assert!(!col(&resp, "quotes", "id").is_empty());
    let crypto = get(&t, "brmfx", "CRYPTO", json!({ "ccy": "BRL" })).await;
    assert_eq!(col(&crypto, "quotes", "id")[0], "BTC-BRL");
    let none = Arc::new(Router::default());
    let t2 = boot(&none, false, false).await;
    let resp = call(&t2, board("brmfx", "FX", json!({}), NOW)).await;
    assert_eq!(resp["source"]["state"], "unavailable");
    assert_eq!(none.count("brapi.dev"), 0);
}

#[tokio::test(start_paused = true)]
async fn cmd_sdrv_daily_swap_tape_drops_cancelled_trades() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "sdrv", "RATES", json!({})).await;
    assert_eq!(note(&resp, "date"), "2026-12-09");
    assert_eq!(note(&resp, "trades"), "2");
    assert_eq!(note(&resp, "capped"), "1");
    assert_eq!(col(&resp, "tape", "time").len(), 2);
    assert!(!col(&resp, "tenors", "tenor").is_empty());
    assert!(!col(&resp, "venues", "platform").is_empty());
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("sdrv", "EQUITY", json!({}), NOW),
        )
        .await;
    assert!(bad.is_err());
}

#[tokio::test(start_paused = true)]
async fn cmd_feds_scores_statements_and_speeches_with_the_lexicon() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "feds", "ALL", json!({ "min_hits": "1" })).await;
    assert!(resp["notes"].get("lexicon").is_some());
    // The speech published after `NOW` is not shown.
    assert_eq!(note(&resp, "documents"), "2");
    let kinds = col(&resp, "documents", "kind");
    let scores = col(&resp, "documents", "score");
    let st = kinds.iter().position(|k| k == "statement").unwrap();
    let sp = kinds.iter().position(|k| k == "speech").unwrap();
    assert!(num(&scores[st]) > 0.0, "statement {}", scores[st]);
    assert!(num(&scores[sp]) < 0.0, "speech {}", scores[sp]);
    assert_eq!(col(&resp, "index", "date").len(), 2);
    let only = get(&t, "feds", "STATEMENTS", json!({})).await;
    assert_eq!(note(&only, "documents"), "1");
}

#[tokio::test(start_paused = true)]
async fn cmd_allq_fx_contributors_and_median_composite() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true, true).await;
    let resp = get(&t, "allqfx", "EURUSD", json!({})).await;
    let sources = col(&resp, "contributors", "source");
    assert!(sources.iter().any(|s| s == "yahoo (personal use)"));
    assert!(sources.iter().any(|s| s == "brapi (indicative)"));
    assert!(sources.iter().any(|s| s == "ECB reference"));
    assert!(sources.iter().any(|s| s == "Fed H.10 (noon NY)"));
    assert_eq!(resp["source"]["personal_use"], true);
    // Composite = median of the market quotes (Yahoo 1.1002, brapi 1.1002).
    assert_eq!(note(&resp, "composite"), "1.100200");
    // Personal use off: no Yahoo call and no Yahoo row.
    let off = Arc::new(Router::default());
    let t2 = boot(&off, false, false).await;
    let resp = get(&t2, "allqfx", "EURUSD", json!({})).await;
    let sources = col(&resp, "contributors", "source");
    assert_eq!(sources, &vec![json!("ECB reference")]);
    assert_eq!(off.count("finance/quote"), 0);
}
