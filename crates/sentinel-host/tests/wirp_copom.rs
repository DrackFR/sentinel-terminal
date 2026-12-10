//! `WIRP.BR` / `WIRP PREM` (SPEC-0030 §4.6) through the real host path: `market.rates`
//! fetches the DI1 chain from the personal-use TradingView scanner, SGS 432 / 4389 and the
//! Focus Selic medians from the BCB over a fake transport with synthetic bodies, and
//! bootstraps the Copom-implied Selic path with `sentinel_core::rates::copom`.
//!
//! The synthetic DI1 rates are generated from a known target path on the ANBIMA calendar
//! (CDI = target − 0.10, the spread the SGS bodies imply), so the expected implied
//! targets, moves, step probabilities and premiums are exact by construction.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::*;
use jiff::civil::Date;
use sentinel_core::calendar::Anbima;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now": Tuesday 2026-12-08, 18:00 UTC (15:00 in São Paulo): DI1 session 2026-12-08.
const NOW: &str = "2026-12-08T18:00:00Z";
const MONTHS: &str = "FGHJKMNQUVXZ";

/// The target path the DI1 curve prices: `(decision date, target after it)`; the target
/// in force on the session is 14.25. Every later scheduled meeting holds at 13.00.
const PATH: [((i16, i8, i8), f64); 4] = [
    ((2026, 12, 9), 14.25),
    ((2027, 1, 27), 14.0),
    ((2027, 3, 17), 13.5),
    ((2027, 4, 28), 13.0),
];
const TARGET_0: f64 = 14.25;
/// CDI − target, percentage points (SGS 4389 bodies below: 14.15 vs 14.25).
const SPREAD: f64 = -0.10;

fn session() -> Date {
    Date::new(2026, 12, 8).unwrap()
}

/// First ANBIMA business day of a month (DI1 maturity).
fn first_business_day(year: i16, month: i8) -> Date {
    let mut d = Date::new(year, month, 1).unwrap();
    while !Anbima::is_business_day(d).unwrap() {
        d = d.tomorrow().unwrap();
    }
    d
}

/// The DI1 rate to `maturity`: the business-day-weighted geometric average of the CDI
/// regimes (each meeting takes effect the next business day).
fn di1_rate(maturity: Date) -> f64 {
    let d0 = session();
    let du = |to: Date| f64::from(Anbima::business_days(d0, to).unwrap());
    let mut edges: Vec<(f64, f64)> = vec![(0.0, TARGET_0 + SPREAD)];
    for ((y, m, d), target) in PATH {
        let effective = Anbima::add_business_days(Date::new(y, m, d).unwrap(), 1).unwrap();
        edges.push((du(effective), target + SPREAD));
    }
    let n = du(maturity);
    let mut log = 0.0;
    for (i, (start, cdi)) in edges.iter().enumerate() {
        let end = edges.get(i + 1).map_or(f64::INFINITY, |e| e.0).min(n);
        if end > *start {
            log += (end - start) / 252.0 * (1.0 + cdi / 100.0).ln();
        }
    }
    ((log * 252.0 / n).exp() - 1.0) * 100.0
}

#[derive(Default)]
struct Router {
    /// Serve SGS 4389 (the CDI); without it the spread is unknown.
    no_cdi: bool,
}

fn scan(body: &Value) -> Vec<u8> {
    let tickers = body["symbols"]["tickers"].as_array().unwrap();
    let columns: Vec<&str> = body["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    let rows: Vec<Value> = tickers
        .iter()
        .filter_map(|t| {
            let t = t.as_str()?;
            let tail = t.strip_prefix("BMFBOVESPA:DI1")?;
            let month = i8::try_from(MONTHS.find(&tail[..1])? + 1).ok()?;
            let year: i16 = tail[1..].parse().ok()?;
            let maturity = first_business_day(year, month);
            let close = di1_rate(maturity);
            let expiration =
                i32::from(year) * 10_000 + i32::from(month) * 100 + i32::from(maturity.day());
            let cells: Vec<Value> = columns
                .iter()
                .map(|c| match *c {
                    "close" => json!(close),
                    "expiration" => json!(expiration),
                    _ => Value::Null,
                })
                .collect();
            Some(json!({ "s": t, "d": cells }))
        })
        .collect();
    serde_json::to_vec(&json!({ "totalCount": rows.len(), "data": rows })).unwrap()
}

fn sgs(code: &str, no_cdi: bool) -> Value {
    match code {
        "432" => json!([{ "data": "05/11/2026", "valor": "14.25" }]),
        "4389" if !no_cdi => json!([
            { "data": "01/12/2026", "valor": "14.15" },
            { "data": "02/12/2026", "valor": "14.15" },
            { "data": "03/12/2026", "valor": "14.15" },
            { "data": "04/12/2026", "valor": "14.15" },
            { "data": "07/12/2026", "valor": "14.15" }
        ]),
        _ => json!([]),
    }
}

/// Focus medians: R8/2026 hold, R1/2027 13.75 (the market prices 25 bp less easing),
/// R2/2027 from a survey 18 days old (stale), nothing for later meetings.
fn focus_selic(meeting: &str) -> Value {
    let row = match meeting {
        "R8/2026" => Some(("2026-12-04", 14.25)),
        "R1/2027" => Some(("2026-12-04", 13.75)),
        "R2/2027" => Some(("2026-11-20", 13.5)),
        _ => None,
    };
    let rows: Vec<Value> = row
        .into_iter()
        .map(|(date, m)| {
            json!({ "Indicador": "Selic", "Data": date, "Reuniao": meeting,
                    "Mediana": m, "baseCalculo": 0 })
        })
        .collect();
    json!({ "value": rows })
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        let body_json: Option<Value> = req.json_body().map(|b| serde_json::from_slice(b).unwrap());
        let query: HashMap<String, String> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let path = url.path().to_owned();
        let body: Option<Vec<u8>> = if path.ends_with("/scan") {
            body_json.as_ref().map(scan)
        } else if let Some(rest) = path.strip_prefix("/dados/serie/bcdata.sgs.") {
            Some(serde_json::to_vec(&sgs(rest.trim_end_matches("/dados"), self.no_cdi)).unwrap())
        } else if path.ends_with("/ExpectativasMercadoSelic") {
            let filter = query.get("$filter").cloned().unwrap_or_default();
            let meeting = filter
                .split("Reuniao eq '")
                .nth(1)
                .and_then(|r| r.split('\'').next())
                .unwrap_or_default()
                .to_owned();
            Some(serde_json::to_vec(&focus_selic(&meeting)).unwrap())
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

async fn boot(router: Router) -> TestHost {
    let mut setup = Setup::new(NOW).transport(Arc::new(router));
    setup.config.personal_use_sources_enabled = true;
    let t = setup.boot().await;
    t.unlock().await;
    t
}

async fn wirp_br(t: &TestHost) -> Value {
    for _ in 0..400 {
        let resp = t
            .handle
            .call(
                ClientRole::Desktop,
                "market.rates",
                json!({ "key": "WIRP.BR", "as_of": NOW }),
            )
            .await
            .unwrap();
        if resp["refreshing"] == json!(false)
            && resp["curves"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["source"]["state"] != "pending")
        {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("WIRP.BR never settled");
}

fn market(resp: &Value) -> &Value {
    resp["curves"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "market")
        .unwrap()
}

fn point<'a>(curve: &'a Value, label: &str) -> &'a Value {
    curve["points"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["label"] == label)
        .unwrap_or_else(|| panic!("{label} missing in {curve}"))
}

fn near(v: &Value, want: f64) {
    let got = v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"));
    assert!((got - want).abs() < 1e-6, "{got} != {want}");
}

fn step(p: &Value, grid: f64) -> &Value {
    p["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["grid_bp"].as_f64() == Some(grid))
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn cmd_wirp_copom_implied_path_moves_steps_and_prem() {
    let t = boot(Router::default()).await;
    let resp = wirp_br(&t).await;
    near(&resp["policy_rate"], 14.25);
    let m = market(&resp);
    // Personal-use DI1 data keeps its label; the path states its spread and hypotheses.
    assert_eq!(m["source"]["personal_use"], true);
    assert_eq!(m["source"]["source"], "tradingview");
    assert_eq!(m["label"], "Market-implied Selic (DI1 bootstrap)");
    assert_eq!(m["date"], "2026-12-08");
    near(&m["spread_bp"], -10.0);
    let hyp: Vec<&str> = m["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h.as_str().unwrap())
        .collect();
    assert_eq!(hyp.len(), 9);
    assert!(hyp[1].starts_with("H2: Constant CDI"));
    assert!(hyp[8].starts_with("H9:"));

    // R8/2026 holds: target 14.25, move 0, certain on both grids; Focus 14.25 ⇒ PREM 0.
    let r8 = point(m, "R8/2026");
    assert_eq!(r8["date"], "2026-12-09");
    near(&r8["value"], 14.25);
    near(&r8["move_bp"], 0.0);
    near(&step(r8, 25.0)["lo_bp"], 0.0);
    near(&step(r8, 25.0)["p_lo"], 1.0);
    near(&r8["prem_bp"], 0.0);

    // R1/2027 cuts 25: 14.00, −25 bp vs now and vs R8; 25 grid: certain at −25;
    // 50 grid: lo −50, P(hi = 0) = 25/50 = 0.5. Focus 13.75 ⇒ PREM (14.00 − 13.75) × 100
    // = +25 bp (the market prices less easing than the survey).
    let r1 = point(m, "R1/2027");
    near(&r1["value"], 14.0);
    near(&r1["change_bp"], -25.0);
    near(&r1["move_bp"], -25.0);
    near(&step(r1, 25.0)["lo_bp"], -25.0);
    near(&step(r1, 25.0)["p_lo"], 1.0);
    near(&step(r1, 50.0)["lo_bp"], -50.0);
    near(&step(r1, 50.0)["p_hi"], 0.5);
    near(&r1["prem_bp"], 25.0);
    assert!(r1["prem_note"].is_null());

    // R2/2027 cuts 50 (13.50, −75 vs now); its survey is 18 days old ⇒ no premium.
    let r2 = point(m, "R2/2027");
    near(&r2["value"], 13.5);
    near(&r2["change_bp"], -75.0);
    near(&r2["move_bp"], -50.0);
    assert!(r2["prem_bp"].is_null());
    assert_eq!(r2["prem_note"], "STALE_SURVEY");

    // R3/2027 cuts 50 to 13.00, no survey; later meetings hold.
    let r3 = point(m, "R3/2027");
    near(&r3["value"], 13.0);
    near(&r3["move_bp"], -50.0);
    assert_eq!(r3["prem_note"], "SURVEY_UNAVAILABLE");
    for label in ["R4/2027", "R5/2027", "R6/2027", "R7/2027"] {
        let p = point(m, label);
        near(&p["value"], 13.0);
        near(&p["move_bp"], 0.0);
        assert!(p["note"].is_null(), "{label}: {p}");
    }
    // The last 2027 meeting (Dec 8) still has the January 2028 contract after it.
    near(&point(m, "R8/2027")["value"], 13.0);

    // The survey curve is still served next to the path.
    let survey = resp["curves"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "survey")
        .unwrap();
    near(&point(survey, "R1/2027")["value"], 13.75);
    drop(t);

    // No CDI series: no spread, so no path at all (never a default spread).
    let t = boot(Router { no_cdi: true }).await;
    let resp = wirp_br(&t).await;
    let m = market(&resp);
    assert_eq!(m["source"]["reason"], "SPREAD_UNAVAILABLE");
    assert!(m["points"].as_array().unwrap().is_empty());
}
