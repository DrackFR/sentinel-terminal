//! PersonalBB parity batch U through the real host path (`market.board`): `CYCL`, `NOWC`,
//! `WMA`, `ECFC`, `FEDM`, `FORM`, `WEIF` and the `BECO` hub, with the FRED key in the vault
//! or not, personal-use sources on and off, and the Rule D3 `as_of` cutoff (ALFRED
//! vintages for FRED, the capture instant for SGS / SIDRA / Focus / WEO / NY Fed).
//! Synthetic payloads only (never real vendor captures), served by a URL-routing fake
//! transport.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use jiff::civil::Date;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Thursday 2026-12-10, 13:00 in New York.
const NOW: &str = "2026-12-10T18:00:00Z";
/// Before the October 2026 prints of the monthly FRED series (released 2026-11-13).
const EARLY: &str = "2026-11-10T12:00:00Z";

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
        // Never keep the key in the log.
        self.seen.lock().unwrap().push(format!(
            "{}{}",
            url.host_str().unwrap_or_default(),
            url.path()
        ));
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body: Vec<u8> = match host.as_str() {
            "api.stlouisfed.org" if path == "/fred/series/observations" => fred(
                &query("series_id").unwrap(),
                &query("observation_start").unwrap_or_default(),
                &query("realtime_start").unwrap(),
                &query("realtime_end").unwrap(),
            ),
            "api.bcb.gov.br" => sgs(
                &path,
                &query("dataInicial").unwrap_or_default(),
                &query("dataFinal").unwrap_or_default(),
            ),
            "olinda.bcb.gov.br" if path.ends_with("/ExpectativasMercadoAnuais") => {
                FOCUS.as_bytes().to_vec()
            }
            "servicodados.ibge.gov.br" => sidra(&path),
            "api.db.nomics.world" => weo(&query("q").unwrap_or_default()),
            "markets.newyorkfed.org" => nyfed(&path),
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

fn ymd(s: &str) -> Date {
    s.parse().unwrap()
}

/// Months since January 2000.
fn t_of(d: Date) -> i32 {
    (i32::from(d.year()) - 2000) * 12 + i32::from(d.month()) - 1
}

fn month(t: i32) -> Date {
    Date::new((2000 + t / 12) as i16, (t % 12 + 1) as i8, 1).unwrap()
}

/// A deterministic wiggle in `[-0.4, 0.4]`.
fn noise(t: i32, k: i32) -> f64 {
    f64::from((t * 37 + k * 11).rem_euclid(17) - 8) * 0.05
}

fn wave(t: i32, period: f64, shift: f64) -> f64 {
    (std::f64::consts::TAU * f64::from(t) / period + shift).sin()
}

/// FRED/ALFRED: one vintage per observation (released a month and 12 days after the
/// observation month, the next day for `T10Y3M`) except the October 2026 `CPIAUCSL`, first printed at 300 on
/// 2026-11-13 and revised to 301 on 2026-12-05. Rows are clipped to the asked real-time
/// window as ALFRED does.
fn fred(id: &str, obs_start: &str, rt_start: &str, rt_end: &str) -> Vec<u8> {
    let open = "9999-12-31";
    let start = if obs_start.is_empty() {
        ymd("2000-01-01")
    } else {
        ymd(obs_start)
    };
    // (date, value, vintage start, vintage end)
    let mut rows: Vec<(Date, f64, String, String)> = Vec::new();
    // Market series (the Treasury spread) are out the next day.
    let lag = if id == "T10Y3M" {
        jiff::Span::new().days(1)
    } else {
        jiff::Span::new().months(1).days(12)
    };
    let release = |d: Date| d.checked_add(lag).unwrap().to_string();
    let monthly =
        |last: Date, f: &dyn Fn(i32) -> f64, rows: &mut Vec<(Date, f64, String, String)>| {
            for t in t_of(start.first_of_month())..=t_of(last) {
                let d = month(t);
                if d >= start {
                    rows.push((d, f(t), release(d), open.into()));
                }
            }
        };
    let t10 = t_of(ymd("2026-10-01"));
    if id.ends_with("LOLITOAASTSAM") {
        let shift = f64::from(id.bytes().map(u32::from).sum::<u32>() % 10) * 0.6;
        monthly(
            ymd("2026-10-01"),
            &|t| 100.0 + 1.5 * wave(t, 48.0, shift),
            &mut rows,
        );
    } else if id == "CPIAUCSL" {
        monthly(
            ymd("2026-09-01"),
            &|t| 300.0 * 1.003_f64.powi(t - t10),
            &mut rows,
        );
        let d = ymd("2026-10-01");
        rows.push((d, 300.0, "2026-11-13".into(), "2026-12-04".into()));
        rows.push((d, 301.0, "2026-12-05".into(), open.into()));
    } else if id == "T10Y3M" {
        monthly(ymd("2026-11-01"), &|_| -0.5, &mut rows);
    } else if id == "RECPROUSM156N" {
        monthly(ymd("2026-10-01"), &|_| 12.0, &mut rows);
    } else if id.ends_with("MD") {
        let v = match id {
            "GDPC1MD" => 1.8,
            "UNRATEMD" => 4.4,
            "PCECTPIMD" => 2.6,
            "JCXFEMD" => 2.7,
            _ => 3.4,
        };
        for y in 2026..=2029 {
            rows.push((
                Date::new(y, 1, 1).unwrap(),
                v,
                "2026-09-17".into(),
                open.into(),
            ));
        }
    }
    let obs: Vec<Value> = rows
        .into_iter()
        .filter(|(d, _, s, e)| *d >= start && e.as_str() >= rt_start && s.as_str() <= rt_end)
        .map(|(d, v, s, e)| {
            json!({
                "date": d.to_string(),
                "value": format!("{v}"),
                "realtime_start": if s.as_str() < rt_start { rt_start.to_owned() } else { s },
                "realtime_end": if e.as_str() > rt_end { rt_end.to_owned() } else { e },
            })
        })
        .collect();
    serde_json::to_vec(&json!({
        "count": obs.len(), "offset": 0, "limit": 100000, "observations": obs,
    }))
    .unwrap()
}

/// `dd/mm/yyyy` → date.
fn dmy(s: &str) -> Option<Date> {
    let p: Vec<&str> = s.split('/').collect();
    Date::new(
        p.get(2)?.parse().ok()?,
        p.get(1)?.parse().ok()?,
        p.first()?.parse().ok()?,
    )
    .ok()
}

/// The synthetic IBC-Br and its indicators share a cycle; the IBC-Br stops in September
/// 2026, the indicators in November.
fn sgs_value(code: u32, t: i32) -> Option<(f64, Date)> {
    let base = 100.0 + 0.1 * f64::from(t) + 3.0 * wave(t, 40.0, 0.0);
    Some(match code {
        24364 => (base + noise(t, 0), ymd("2026-09-01")),
        28503 => (0.9 * base + noise(t, 1), ymd("2026-11-01")),
        1455 => (
            1.1 * base + noise(t, 2) + 2.0 * wave(t, 12.0, 0.3),
            ymd("2026-11-01"),
        ),
        28553 => (base + noise(t, 3), ymd("2026-11-01")),
        28763 => (400.0 + 0.5 * base + noise(t, 4), ymd("2026-11-01")),
        432 => (15.0, ymd("2026-12-01")),
        13522 => (4.5, ymd("2026-11-01")),
        _ => return None,
    })
}

fn sgs(path: &str, from: &str, to: &str) -> Vec<u8> {
    let Some(code) = path
        .strip_prefix("/dados/serie/bcdata.sgs.")
        .and_then(|r| r.trim_end_matches("/dados").parse::<u32>().ok())
    else {
        return Vec::new();
    };
    let (Some(from), Some(to)) = (dmy(from), dmy(to)) else {
        return b"[]".to_vec();
    };
    let mut rows = Vec::new();
    for t in t_of(from.first_of_month())..=t_of(to) {
        let d = month(t);
        let Some((v, last)) = sgs_value(code, t) else {
            return b"[]".to_vec();
        };
        if d >= from && d <= to && d <= last {
            rows.push(json!({
                "data": format!("{:02}/{:02}/{}", d.day(), d.month(), d.year()),
                "valor": format!("{v:.4}"),
            }));
        }
    }
    serde_json::to_vec(&rows).unwrap()
}

/// Focus: two surveys; the later one wins.
const FOCUS: &str = r#"{"value":[
 {"Indicador":"IPCA","Data":"2026-11-27","DataReferencia":"2026","Media":4.6,"Mediana":4.5,"numeroRespondentes":80},
 {"Indicador":"IPCA","Data":"2026-12-04","DataReferencia":"2026","Media":4.4,"Mediana":4.3,"numeroRespondentes":85},
 {"Indicador":"IPCA","Data":"2026-12-04","DataReferencia":"2027","Media":4.0,"Mediana":4.0,"numeroRespondentes":85},
 {"Indicador":"PIB Total","Data":"2026-12-04","DataReferencia":"2026","Media":2.1,"Mediana":2.2,"numeroRespondentes":70},
 {"Indicador":"Selic","Data":"2026-12-04","DataReferencia":"2026","Media":15.0,"Mediana":15.0,"numeroRespondentes":60},
 {"Indicador":"Câmbio","Data":"2026-12-04","DataReferencia":"2026","Media":5.5,"Mediana":5.45,"numeroRespondentes":60},
 {"Indicador":"IGP-M","Data":"2026-12-04","DataReferencia":"2026","Mediana":3.0}]}"#;

/// IMF WEO through DBnomics, two countries.
fn weo(q: &str) -> Vec<u8> {
    let iso3 = match q {
        "Brazil" => "BRA",
        "United States" => "USA",
        _ => return br#"{"series":{"docs":[]}}"#.to_vec(),
    };
    let s = |concept: &str, vals: [f64; 4]| {
        json!({
            "series_code": format!("{iso3}.{concept}.pcent"),
            "series_name": format!("{q} {concept}"),
            "@frequency": "annual",
            "indexed_at": "2026-10-15T08:00:00Z",
            "period": ["2025", "2026", "2027", "2028"],
            "value": vals,
        })
    };
    serde_json::to_vec(&json!({ "series": { "docs": [
        s("NGDP_RPCH", [3.0, 2.4, 2.0, 2.1]),
        s("PCPIPCH", [5.0, 4.8, 4.0, 3.5]),
        s("PCPIEPCH", [4.8, 4.7, 3.8, 3.4]),
        s("LUR", [7.0, 6.5, 6.8, 7.0]),
        // Another country's row (a WEO search matches names loosely): never used.
        {
            "series_code": "ARG.NGDP_RPCH.pcent", "series_name": "x", "@frequency": "annual",
            "period": ["2026"], "value": [9.9],
        },
    ] } }))
    .unwrap()
}

/// SIDRA 7060: the headline and two groups (plus a subitem that is not a group) over the
/// last `n` months to November 2026.
fn sidra(path: &str) -> Vec<u8> {
    let Some(rest) = path.strip_prefix("/api/v3/agregados/7060/periodos/-") else {
        return Vec::new();
    };
    let n: i32 = rest.split('/').next().unwrap().parse().unwrap();
    let last = t_of(ymd("2026-11-01"));
    let periods: Vec<String> = (last - n + 1..=last)
        .map(|t| {
            let d = month(t);
            format!("{}{:02}", d.year(), d.month())
        })
        .collect();
    let serie = |v: f64| -> Value {
        periods
            .iter()
            .map(|p| (p.clone(), json!(format!("{v:.2}"))))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let result = |cat: &str, name: &str, v: f64| {
        json!({
            "classificacoes": [{ "id": "315", "nome": "Geral, grupo, subgrupo, item e subitem",
                                 "categoria": { cat: name } }],
            "series": [{ "localidade": { "id": "1", "nome": "Brasil" }, "serie": serie(v) }],
        })
    };
    serde_json::to_vec(&json!([
        { "id": "63", "variavel": "IPCA - Variação mensal", "unidade": "%", "resultados": [
            result("7169", "Índice geral", 0.25),
            result("7170", "1.Alimentação e bebidas", 0.5),
            result("7445", "2.Habitação", 0.2),
            result("7171", "1101.Cereais, leguminosas e oleaginosas", 3.0),
        ]},
        { "id": "66", "variavel": "IPCA - Peso mensal", "unidade": "%", "resultados": [
            result("7169", "Índice geral", 100.0),
            result("7170", "1.Alimentação e bebidas", 21.0),
            result("7445", "2.Habitação", 15.0),
            result("7171", "1101.Cereais, leguminosas e oleaginosas", 0.5),
        ]},
    ]))
    .unwrap()
}

fn nyfed(path: &str) -> Vec<u8> {
    let v = match path.trim_start_matches("/api/") {
        "rates/all/latest.json" => json!({ "refRates": [
            { "effectiveDate": "2026-12-09", "type": "SOFR", "percentRate": 3.62,
              "percentPercentile1": 3.55, "percentPercentile25": 3.6, "percentPercentile75": 3.65,
              "percentPercentile99": 3.7, "volumeInBillions": 2900 },
            { "effectiveDate": "2026-12-09", "type": "EFFR", "percentRate": 3.64,
              "volumeInBillions": 100 } ] }),
        "rates/secured/sofr/last/35.json" => json!({ "refRates": [
            { "effectiveDate": "2026-12-09", "type": "SOFR", "percentRate": 3.62 },
            { "effectiveDate": "2026-12-08", "type": "SOFR", "percentRate": 3.6 },
            { "effectiveDate": "2026-12-07", "type": "SOFR", "percentRate": 3.58 } ] }),
        "rp/reverserepo/all/results/last/30.json" => json!({ "repo": { "operations": [
            { "operationId": "RP 1", "operationDate": "2026-12-09", "operationType": "Reverse Repo",
              "term": "Overnight", "totalAmtSubmitted": 125000000000_i64,
              "totalAmtAccepted": 125000000000_i64, "participatingCpty": 40,
              "details": [{ "percentAwardRate": 3.5 }] } ] } }),
        "soma/summary.json" => json!({ "soma": { "summary": [
            { "asOfDate": "2026-12-02", "total": "6400000000000" },
            { "asOfDate": "2026-12-09", "total": "6500000000000", "bills": "200000000000",
              "mbs": "2000000000000" } ] } }),
        _ => return Vec::new(),
    };
    serde_json::to_vec(&v).unwrap()
}

/// Futures at 1010 (`ES=F` 6010), cash indices at 1000 (`^GSPC` 6000).
fn quote_batch(symbols: &str) -> Vec<u8> {
    let rows: Vec<Value> = symbols
        .split(',')
        .map(|s| {
            let px = match s {
                "ES=F" => 6010.0,
                "^GSPC" => 6000.0,
                s if s.ends_with("=F") => 1010.0,
                _ => 1000.0,
            };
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

// --------------------------------------------------------------------- host helpers

async fn boot(router: &Arc<Router>, personal_use: bool, fred_key: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    let t = setup.boot().await;
    if fred_key {
        t.unlock_with_key("fred_alfred").await;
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

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn note(resp: &Value, key: &str) -> String {
    resp["notes"][key]
        .as_str()
        .unwrap_or_else(|| panic!("no note {key} in {}", resp["notes"]))
        .to_owned()
}

// ------------------------------------------------------------------------- CYCL

#[tokio::test(start_paused = true)]
async fn cmd_cycl_quadrants_from_cli_vintages_and_the_ibc_gap() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "cycl", "*", json!({ "trail": "6" })).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "fred_alfred+bcb");
    assert_eq!(note(&resp, "selected"), "BRA");
    assert_eq!(col(&resp, "countries", "code").len(), 19);
    for i in 0..19 {
        let (x, y) = (
            num(&col(&resp, "countries", "x")[i]),
            num(&col(&resp, "countries", "y")[i]),
        );
        let want = match (x >= 0.0, y >= 0.0) {
            (false, true) => "recovery",
            (true, true) => "expansion",
            (true, false) => "slowdown",
            (false, false) => "recession",
        };
        assert_eq!(col(&resp, "countries", "phase")[i], want);
        assert!(num(&col(&resp, "countries", "months")[i]) >= 1.0);
    }
    let bra = row_of(&resp, "countries", "code", "BRA");
    assert_eq!(col(&resp, "countries", "date")[bra], "2026-10-01");
    assert_eq!(col(&resp, "countries", "measure")[bra], "OECD CLI");
    let ibc = row_of(&resp, "countries", "code", "BRA-IBC");
    assert_eq!(col(&resp, "countries", "date")[ibc], "2026-09-01");
    assert_eq!(col(&resp, "countries", "measure")[ibc], "IBC-Br HP gap %");
    assert_eq!(col(&resp, "trail", "date").len(), 6);
    assert_eq!(col(&resp, "trail", "date")[5], "2026-10-01");
    // Group filter keeps the selected country.
    let dm = get(&t, "cycl", "USA", json!({ "group": "DM" })).await;
    let groups = col(&dm, "countries", "group");
    assert!(groups.iter().all(|g| g == "dm" || g == "agg"));
    assert_eq!(col(&dm, "trail", "date").len(), 12);
    // Rule D3: on 2026-11-10 the October prints were not out yet.
    let early = settled(&t, board("cycl", "*", json!({}), EARLY)).await;
    let bra = row_of(&early, "countries", "code", "BRA");
    assert_eq!(col(&early, "countries", "date")[bra], "2026-09-01");
    // The IBC-Br capture (at `NOW`) is withheld before it.
    assert!(!col(&early, "countries", "code").contains(&json!("BRA-IBC")));
}

#[tokio::test(start_paused = true)]
async fn cmd_cycl_without_the_fred_key_keeps_the_ibc() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "cycl", "IBC", json!({})).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(*col(&resp, "countries", "code"), vec![json!("BRA-IBC")]);
    assert_eq!(router.count("stlouisfed"), 0);
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("cycl", "XXX", json!({}), NOW),
        )
        .await;
    assert!(bad.is_err());
}

// ------------------------------------------------------------------------- NOWC

#[tokio::test(start_paused = true)]
async fn cmd_nowc_nowcasts_the_months_after_the_last_ibc_print() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "nowc", "*", json!({ "history": "12" })).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "bcb");
    assert_eq!(note(&resp, "indicators"), "4");
    assert_eq!(note(&resp, "last_print"), "2026-09-01");
    assert_eq!(note(&resp, "nowcast_month"), "2026-11-01");
    assert!(note(&resp, "nowcast").parse::<f64>().is_ok());
    assert!(resp["notes"]["quarter"].is_string());
    let kinds = col(&resp, "months", "kind");
    let dates = col(&resp, "months", "date");
    let oct = dates.iter().position(|d| d == "2026-10-01").unwrap();
    assert_eq!(kinds[oct], "nowcast");
    assert_eq!(col(&resp, "months", "actual")[oct], Value::Null);
    let sep = dates.iter().position(|d| d == "2026-09-01").unwrap();
    assert_eq!(kinds[sep], "print");
    // The interval brackets the model.
    let (lo, m, hi) = (
        num(&col(&resp, "months", "lo")[oct]),
        num(&col(&resp, "months", "model")[oct]),
        num(&col(&resp, "months", "hi")[oct]),
    );
    assert!(lo < m && m < hi);
    assert_eq!(col(&resp, "loadings", "id").len(), 4);
    assert!(!col(&resp, "oos", "date").is_empty());
    assert!(note(&resp, "rmse_model").parse::<f64>().unwrap() >= 0.0);
}

// -------------------------------------------------------------------------- WMA

#[tokio::test(start_paused = true)]
async fn cmd_wma_group_contributions_to_the_ipca() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "wma", "*", json!({ "periods": "6" })).await;
    assert_eq!(resp["source"]["source"], "ibge");
    assert_eq!(note(&resp, "month"), "2026-11-01");
    assert_eq!(note(&resp, "headline"), "0.25");
    let g1 = row_of(&resp, "latest", "id", "G1");
    assert_eq!(col(&resp, "latest", "label")[g1], "Alimentação e bebidas");
    assert!((num(&col(&resp, "latest", "contribution")[g1]) - 0.105).abs() < 1e-9);
    let g2 = row_of(&resp, "latest", "id", "G2");
    assert!((num(&col(&resp, "latest", "contribution")[g2]) - 0.03).abs() < 1e-9);
    // Subitems are not groups; the rest is the residual.
    assert_eq!(col(&resp, "latest", "id").len(), 3);
    let r = row_of(&resp, "latest", "id", "_resid");
    assert!((num(&col(&resp, "latest", "contribution")[r]) - 0.115).abs() < 1e-9);
    let dates = col(&resp, "history", "date");
    assert_eq!(dates.iter().filter(|d| *d == "2026-06-01").count(), 3);
    assert!(!dates.contains(&json!("2026-05-01")));
    // Twelve months compounds the monthly contributions.
    let y = get(&t, "wma", "IPCA", json!({ "horizon": "12M" })).await;
    assert_eq!(note(&y, "horizon"), "12 months");
    let g1 = row_of(&y, "latest", "id", "G1");
    assert!(num(&col(&y, "latest", "contribution")[g1]) > 12.0 * 0.105);
    // Withheld before the capture.
    let early = call(
        &t,
        "market.board",
        board("wma", "*", json!({ "periods": "6" }), EARLY),
    )
    .await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
}

// ------------------------------------------------------------------------- ECFC

#[tokio::test(start_paused = true)]
async fn cmd_ecfc_brazil_weo_and_focus_with_a_matching_basis_composite() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = get(&t, "ecfc", "BR", json!({})).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["source"], "imf_weo+bcb");
    assert_eq!(note(&resp, "contributors"), "BCB Focus, IMF WEO");
    // CPI 2026: WEO end of period (4.7) and the latest Focus median (4.3) share the
    // Dec/Dec basis; the WEO annual average is excluded.
    let ind = col(&resp, "composite", "indicator");
    let per = col(&resp, "composite", "period");
    let i = (0..ind.len())
        .find(|&i| ind[i] == "cpi" && per[i] == "2026")
        .unwrap();
    assert!((num(&col(&resp, "composite", "median")[i]) - 4.5).abs() < 1e-9);
    assert_eq!(col(&resp, "composite", "count")[i], 2.0);
    assert!(col(&resp, "composite", "excluded")[i]
        .as_str()
        .unwrap()
        .contains("IMF WEO"));
    // Another country's WEO row never leaks in; Focus IGP-M is not read.
    assert!(!col(&resp, "grid", "value").contains(&json!(9.9)));
    assert!(col(&resp, "grid", "indicator").contains(&json!("fx")));
    assert!(col(&resp, "grid", "edition").contains(&json!("2026-12-04")));
    assert!(resp["notes"].get("recession_probit").is_none());
}

#[tokio::test(start_paused = true)]
async fn cmd_ecfc_united_states_sep_and_the_recession_probit() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "ecfc", "US", json!({})).await;
    assert_eq!(resp["source"]["source"], "imf_weo+fred_alfred");
    assert!(note(&resp, "contributors").contains("Fed SEP (GDPC1MD)"));
    // Probit of a −0.5 spread: 100·Φ(−0.5333 + 0.3165) = 41.4 %.
    assert_eq!(note(&resp, "recession_month"), "2026-11-01");
    assert_eq!(note(&resp, "recession_probit"), "41.4");
    assert_eq!(note(&resp, "recession_smoothed"), "—");
    let d = col(&resp, "recession", "date");
    let oct = d.iter().position(|x| x == "2026-10-01").unwrap();
    assert_eq!(col(&resp, "recession", "smoothed")[oct], 12.0);
    assert_eq!(router.count("olinda"), 0);
}

// ------------------------------------------------------------------------- FEDM

#[tokio::test(start_paused = true)]
async fn cmd_fedm_rates_rrp_and_soma_from_the_ny_fed() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let rates = get(&t, "fedm", "*", json!({})).await;
    assert_eq!(rates["source"]["source"], "nyfed");
    assert_eq!(note(&rates, "sofr"), "3.62");
    assert_eq!(note(&rates, "date"), "2026-12-09");
    let s = row_of(&rates, "rates", "name", "SOFR");
    assert_eq!(col(&rates, "rates", "p99")[s], 3.7);
    assert_eq!(
        *col(&rates, "history", "date"),
        vec![
            json!("2026-12-07"),
            json!("2026-12-08"),
            json!("2026-12-09")
        ]
    );
    let rrp = get(&t, "fedm", "RRP", json!({})).await;
    assert_eq!(col(&rrp, "rrp", "accepted_bn")[0], 125.0);
    assert_eq!(col(&rrp, "rrp", "award_rate")[0], 3.5);
    let soma = get(&t, "fedm", "SOMA", json!({})).await;
    assert_eq!(col(&soma, "soma", "date")[0], "2026-12-09");
    assert_eq!(col(&soma, "soma", "total")[0], 6500.0);
    assert_eq!(col(&soma, "soma", "mbs")[0], 2000.0);
    let early = call(&t, "market.board", board("fedm", "RATES", json!({}), EARLY)).await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
}

// ------------------------------------------------------------------------- FORM

#[tokio::test(start_paused = true)]
async fn cmd_form_evaluates_in_the_host_with_alfred_vintages() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "form", "YOY(FRED:CPIAUCSL)", json!({ "years": "3" })).await;
    assert_eq!(resp["source"]["source"], "fred_alfred");
    assert_eq!(note(&resp, "freq"), "M");
    assert_eq!(note(&resp, "last_date"), "2026-10-01");
    // The revised October print (301) is the one known now.
    let base = 300.0 * 1.003_f64.powi(-12);
    let want = 100.0 * (301.0 / base - 1.0);
    let values = col(&resp, "series", "value");
    assert!((num(values.last().unwrap()) - want).abs() < 1e-9);
    assert_eq!(col(&resp, "inputs", "series")[0], "FRED:CPIAUCSL");
    // On 2026-12-01 only the first print (300) was known.
    let then = settled(
        &t,
        board(
            "form",
            "YOY(FRED:CPIAUCSL)",
            json!({ "years": "3" }),
            "2026-12-01T12:00:00Z",
        ),
    )
    .await;
    let want = 100.0 * (300.0 / base - 1.0);
    let values = col(&then, "series", "value");
    assert!((num(values.last().unwrap()) - want).abs() < 1e-9);
    // FRED and SGS mixed: monthly, aligned on common months.
    let mixed = get(
        &t,
        "form",
        "SGS:13522 - YOY(FRED:CPIAUCSL)",
        json!({ "years": "3" }),
    )
    .await;
    assert_eq!(mixed["source"]["source"], "fred_alfred+bcb");
    assert_eq!(note(&mixed, "last_date"), "2026-10-01");
}

#[tokio::test(start_paused = true)]
async fn cmd_form_rejects_bad_formulas_and_says_when_the_key_is_missing() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    t.unlock().await;
    for bad in ["YOY(", "FOO(FRED:X)", "1 + 2"] {
        let r = t
            .handle
            .call(
                ClientRole::Desktop,
                "market.board",
                board("form", bad, json!({}), NOW),
            )
            .await;
        assert!(r.is_err(), "{bad} accepted");
    }
    let resp = get(&t, "form", "MOM(FRED:INDPRO)", json!({})).await;
    assert_eq!(resp["source"]["reason"], "MISSING_CREDENTIAL");
    assert_eq!(col(&resp, "inputs", "error")[0], "MISSING_CREDENTIAL");
    assert_eq!(router.count("stlouisfed"), 0);
    // A catalogued SGS series needs no key.
    let sgs = get(&t, "form", "SGS:432 / 100", json!({})).await;
    assert_eq!(note(&sgs, "last"), "0.1500");
}

// ------------------------------------------------------------------------- WEIF

#[tokio::test(start_paused = true)]
async fn cmd_weif_index_futures_against_cash_with_personal_use() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true, false).await;
    let resp = get(&t, "weif", "*", json!({})).await;
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["personal_use"], true);
    let es = row_of(&resp, "futures", "symbol", "ES=F");
    assert_eq!(col(&resp, "futures", "last")[es], 6010.0);
    assert_eq!(col(&resp, "futures", "cash_last")[es], 6000.0);
    assert_eq!(col(&resp, "futures", "basis")[es], 10.0);
    assert!((num(&col(&resp, "futures", "chg_pct")[es]) - 100.0 * (1.0 / 0.99 - 1.0)).abs() < 1e-9);
    assert_eq!(col(&resp, "futures", "symbol").len(), 6);
}

#[tokio::test(start_paused = true)]
async fn cmd_weif_without_personal_use_has_no_source_and_no_call() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, false).await;
    let resp = call(&t, "market.board", board("weif", "*", json!({}), NOW)).await;
    assert_eq!(resp["source"]["reason"], "NO_SOURCE");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(router.count("/finance/quote"), 0);
}

// ------------------------------------------------------------------------- BECO

#[tokio::test(start_paused = true)]
async fn cmd_beco_hub_cards_and_directory() {
    let router = Arc::new(Router::default());
    let t = boot(&router, false, true).await;
    let resp = get(&t, "beco", "*", json!({})).await;
    assert_eq!(resp["source"]["state"], "live");
    let codes = col(&resp, "cards", "code");
    assert_eq!(codes.len(), 7);
    let labels = col(&resp, "cards", "label");
    let at = |l: &str| labels.iter().position(|x| x == l).unwrap();
    let selic = at("Selic target");
    assert_eq!(col(&resp, "cards", "value")[selic], 15.0);
    assert_eq!(col(&resp, "cards", "date")[selic], "2026-12-01");
    let ipca = at("IPCA 12 months");
    assert_eq!(col(&resp, "cards", "value")[ipca], 4.5);
    let sofr = at("SOFR");
    assert_eq!(col(&resp, "cards", "value")[sofr], 3.62);
    let nowc = at("IBC-Br nowcast (m/m %)");
    assert_eq!(col(&resp, "cards", "date")[nowc], "2026-11-01");
    let rec = at("US recession probability (12 m, yield curve)");
    assert_eq!(col(&resp, "cards", "value")[rec], 41.4);
    let bra = at("Cycle phase — BRA");
    assert_eq!(col(&resp, "cards", "state")[bra], "live");
    assert_eq!(col(&resp, "functions", "code").len(), 10);
}
