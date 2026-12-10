//! PersonalBB parity batch Q boards through the real host path (`market.board`): `NEFIN`
//! (NEFIN-USP daily Brazilian factors) and `FAMA` (Kenneth R. French library zips), with
//! the Rule D3 `as_of` cutoff. Synthetic files only (never real publisher captures),
//! served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use jiff::civil::{Date, Weekday};
use jiff::ToSpan;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Thursday 2026-12-10, 13:00 in New York.
const NOW: &str = "2026-12-10T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-10T17:00:00Z";
/// The constant daily risk-free rate of the synthetic NEFIN file.
const RF: f64 = 0.0004;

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
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body: Vec<u8> = match host.as_str() {
            "nefin.com.br" => nefin_csv().into_bytes(),
            "mba.tuck.dartmouth.edu"
                if path.ends_with("F-F_Research_Data_5_Factors_2x3_daily_CSV.zip") =>
            {
                french_zip(true)
            }
            "mba.tuck.dartmouth.edu" if path.ends_with("Emerging_5_Factors_CSV.zip") => {
                french_zip(false)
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

/// Weekdays from 2019-01-02 to 2026-12-09.
fn weekdays() -> Vec<Date> {
    let mut out = Vec::new();
    let mut day = d(2019, 1, 2);
    while day <= d(2026, 12, 9) {
        if !matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday) {
            out.push(day);
        }
        day = day.checked_add(1.day()).unwrap();
    }
    out
}

/// A deterministic wiggle in `[-1, 1]`.
fn wiggle(i: usize, k: f64) -> f64 {
    ((i as f64) * k).sin()
}

/// NEFIN layout: index column, ISO dates, decimal returns.
fn nefin_csv() -> String {
    let mut s = String::from(
        "\"\",\"date\",\"rm_minus_rf\",\"smb\",\"hml\",\"wml\",\"iml\",\"risk_free\"\n",
    );
    for (i, day) in weekdays().iter().enumerate() {
        s.push_str(&format!(
            "{},{day},{:.6},{:.6},{:.6},{:.6},{:.6},{RF}\n",
            i + 1,
            0.0006 + 0.01 * wiggle(i, 0.7),
            0.004 * wiggle(i, 1.3),
            -0.0001 + 0.003 * wiggle(i, 0.9),
            0.0004 + 0.005 * wiggle(i, 0.7),
            0.002 * wiggle(i, 2.1),
        ));
    }
    s
}

/// A French library zip (percent values): daily US 5 factors, or monthly Emerging.
fn french_zip(daily: bool) -> Vec<u8> {
    let mut csv = String::from("This file was created using the 202610 CRSP database.\r\n\r\n,Mkt-RF,SMB,HML,RMW,CMA,RF\r\n");
    if daily {
        for (i, day) in weekdays()
            .iter()
            .enumerate()
            .filter(|(_, x)| x.year() >= 2025)
        {
            csv.push_str(&format!(
                "{}{:02}{:02},{:.2},{:.2},{:.2},{:.2},{:.2},0.02\r\n",
                day.year(),
                day.month(),
                day.day(),
                0.05 + 1.0 * wiggle(i, 0.7),
                0.3 * wiggle(i, 1.1),
                0.2 * wiggle(i, 0.5),
                0.1,
                -0.1,
            ));
        }
    } else {
        for y in 2020..=2026 {
            for m in 1..=12 {
                if y == 2026 && m > 10 {
                    break;
                }
                csv.push_str(&format!("{y}{m:02},1.00,-0.50,0.25,0.10,0.05,0.30\r\n"));
            }
        }
    }
    csv.push_str("\r\n Annual Factors: January-December \r\n,Mkt-RF,SMB,HML,RMW,CMA,RF\r\n2025,10.0,1.0,2.0,1.0,1.0,4.0\r\n");
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        z.start_file("factors.csv", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(csv.as_bytes()).unwrap();
        z.finish().unwrap();
    }
    buf.into_inner()
}

async fn boot(router: &Arc<Router>) -> TestHost {
    Setup::new(NOW).transport(router.clone()).boot().await
}

async fn call(t: &TestHost, body: Value) -> Result<Value, String> {
    t.handle
        .call(ClientRole::Desktop, "market.board", body)
        .await
        .map_err(|e| format!("{e:?}"))
}

/// Asks until the background refreshes are over (virtual time).
async fn get_at(t: &TestHost, name: &str, params: Value, as_of: &str) -> Value {
    let body = json!({ "board": name, "key": "*", "params": params, "as_of": as_of });
    for _ in 0..600 {
        let resp = call(t, body.clone()).await.unwrap();
        if resp["refreshing"] == json!(false) && resp["source"]["state"] != "pending" {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("{name} never settled");
}

async fn get(t: &TestHost, name: &str, params: Value) -> Value {
    get_at(t, name, params, NOW).await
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

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

// ------------------------------------------------------------------------- NEFIN

#[tokio::test(start_paused = true)]
async fn cmd_nefin_factor_stats_growth_years_and_rolling_from_the_published_file() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(
        &t,
        "nefin",
        json!({ "window": "3Y", "roll": "126", "factor": "WML" }),
    )
    .await;
    assert_eq!(resp["source"]["state"], "live", "{resp}");
    assert_eq!(resp["source"]["personal_use"], false);
    assert_eq!(resp["notes"]["attribution"], "Fonte: NEFIN-USP");
    assert_eq!(resp["notes"]["file_to"], "2026-12-09");
    assert_eq!(resp["notes"]["to"], "2026-12-09");
    assert!(resp["notes"]["from"].as_str().unwrap() >= "2023-12-09");

    // stats: one row per factor; the constant risk-free rate has zero volatility.
    let names = col(&resp, "stats", "factor");
    assert_eq!(names.len(), 6);
    let rf = row_of(&resp, "stats", "factor", "RF");
    let days = f(&col(&resp, "stats", "n")[rf]);
    assert!((days - 3.0 * 261.0).abs() < 10.0, "3Y of weekdays: {days}");
    let ann = f(&col(&resp, "stats", "ann_mean")[rf]);
    assert!((ann - RF * 252.0).abs() < 1e-9, "RF annualised {ann}");
    assert!(col(&resp, "stats", "vol")[rf]
        .as_f64()
        .is_none_or(|v| v < 1e-9));

    // growth: a lower-case column per factor, at most 1500 points, starting at 1.
    let g = col(&resp, "growth", "rf");
    assert!(g.len() <= 1500 && g.len() > 700);
    assert!(f(g.last().unwrap()) > 1.0);
    assert_eq!(col(&resp, "growth", "time_ms").len(), g.len());

    // corr: MKT and WML share their wiggle → strongly positive.
    let mkt = row_of(&resp, "corr", "factor", "MKT");
    assert!(f(&col(&resp, "corr", "wml")[mkt]) > 0.9);
    assert!((f(&col(&resp, "corr", "mkt")[mkt]) - 1.0).abs() < 1e-9);

    // years: calendar years over the whole file (newest first), the running year partial.
    let years = col(&resp, "years", "year");
    assert_eq!(f(&years[0]), 2026.0);
    let last = years.len() - 1;
    assert_eq!(f(&years[last]), 2019.0);
    assert_eq!(col(&resp, "years", "partial")[0], "partial");
    assert_eq!(col(&resp, "years", "partial")[last], "");

    // trailing periods and the rolling 126-day window of WML.
    assert!(!col(&resp, "trailing", "period").is_empty());
    let r = col(&resp, "rolling", "ret");
    assert!(!r.is_empty() && r.len() <= 600);

    // One fetch serves every parameter change (cached raw file).
    let again = get(&t, "nefin", json!({ "window": "MAX" })).await;
    assert!(f(&col(&again, "stats", "n")[rf]) > 2000.0);
    assert_eq!(router.count("nefin.com.br"), 1);

    // Bad parameters are rejected.
    for bad in [
        json!({ "window": "2Y" }),
        json!({ "roll": "10" }),
        json!({ "factor": "XYZ" }),
    ] {
        let body = json!({ "board": "nefin", "key": "*", "params": bad, "as_of": NOW });
        assert!(call(&t, body).await.is_err(), "{bad}");
    }
}

#[tokio::test(start_paused = true)]
async fn cmd_nefin_withholds_a_file_captured_after_as_of() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let _ = get(&t, "nefin", json!({})).await;
    let early = get_at(&t, "nefin", json!({}), BEFORE).await;
    assert!(early["tables"].as_array().unwrap().is_empty(), "{early}");
}

// -------------------------------------------------------------------------- FAMA

#[tokio::test(start_paused = true)]
async fn cmd_fama_french_library_factors_growth_and_stats() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(&t, "fama", json!({ "limit": "100" })).await;
    assert_eq!(resp["source"]["state"], "live", "{resp}");
    assert_eq!(
        resp["notes"]["file"],
        "F-F_Research_Data_5_Factors_2x3_daily"
    );
    assert_eq!(resp["notes"]["freq"], "D");
    assert_eq!(resp["notes"]["model"], "5F");
    // factors: newest first, percent → decimal.
    let dates = col(&resp, "factors", "date");
    assert_eq!(dates.len(), 100);
    assert_eq!(dates[0], "2026-12-09");
    assert!(dates[0].as_str() > dates[1].as_str());
    assert!((f(&col(&resp, "factors", "rf")[0]) - 0.0002).abs() < 1e-12);
    assert!((f(&col(&resp, "factors", "rmw")[0]) - 0.001).abs() < 1e-12);
    // growth over the same 100 days; stats annualised with 252 sessions.
    assert_eq!(col(&resp, "growth", "mkt").len(), 100);
    let rf = row_of(&resp, "stats", "factor", "RF");
    assert!((f(&col(&resp, "stats", "ann_mean")[rf]) - 0.0002 * 252.0).abs() < 1e-9);

    // Emerging is monthly only: a daily request is answered from the monthly file.
    let em = get(
        &t,
        "fama",
        json!({ "region": "EM", "freq": "D", "model": "3F" }),
    )
    .await;
    assert_eq!(em["notes"]["file"], "Emerging_5_Factors");
    assert_eq!(em["notes"]["freq"], "M");
    let d = col(&em, "factors", "date");
    assert_eq!(d.len(), 82, "7 years minus Nov–Dec 2026");
    assert_eq!(
        d[0], "2026-10-31",
        "a monthly row is dated at its month end"
    );
    let rf = row_of(&em, "stats", "factor", "RF");
    assert!((f(&col(&em, "stats", "ann_mean")[rf]) - 0.003 * 12.0).abs() < 1e-9);

    // An unpublished combination and a bad region are rejected.
    let body = json!({ "board": "fama", "key": "*", "params": { "region": "XX" }, "as_of": NOW });
    assert!(call(&t, body).await.is_err());
}
