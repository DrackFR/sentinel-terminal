//! PersonalBB parity batch O through the real host path (`company.data`): `WACC`, `DCF`,
//! `DCFMC`, `FFLD`, `SCORE`, `ERNM`, `EST` and `MODL`, with the Rule D3 `as_of` cutoff,
//! the point-in-time surprise and the missing-key path. Synthetic payloads only (a
//! fictitious issuer `ZZAA3`, never vendor captures), served by a URL-routing fake
//! transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use jiff::civil::{date, Date, Weekday};
use jiff::ToSpan;
use sentinel_core::shp1::ClientRole;
use sentinel_core::valuation as val;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: 2026-12-09, 15:00 in São Paulo.
const NOW: &str = "2026-12-09T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-09T17:00:00Z";
const T: &str = "ZZAA3";
const M: f64 = 1.0e6;
const SHARES: f64 = 100.0 * M;
const PRICE: f64 = 30.0;

/// Revenue of a fiscal year (2020 = 1000, +10% a year), in currency units.
fn rev(year: i16) -> f64 {
    1000.0 * M * 1.1f64.powi(i32::from(year - 2020))
}

/// One period's four statements from its revenue (`scale` = 1 for a year, 1/4 for a
/// quarter; balances are always the year-end ones of the given year's revenue).
fn rows(endpoint: &str, end: &str, filed: &str, r: f64, bal_rev: f64, kind: &str) -> Value {
    let ebit = 0.2 * r;
    let pbt = ebit - 20.0 * M;
    let ni = 0.7 * pbt;
    let base = json!({ "endDate": format!("{end}T00:00:00.000Z"), "filingDate": filed,
                       "type": kind, "consolidationType": "consolidated" });
    let mut v = base.as_object().unwrap().clone();
    let more = match endpoint {
        "income-statement" => json!({
            "totalRevenue": r, "grossProfit": 0.4 * r + 10.0 * M, "ebit": ebit,
            "incomeBeforeTax": pbt, "incomeTaxExpense": -0.3 * pbt, "netIncome": ni,
            "netIncomeApplicableToCommonShares": ni, "financialExpenses": -45.0 * M,
            "salesExpenses": -0.05 * r, "sellingGeneralAdministrative": -0.05 * r,
            "basicEarningsPerShare": ni / SHARES }),
        "balance-sheet" => json!({
            "totalAssets": 3.0 * bal_rev + 100.0 * M,
            "totalCurrentAssets": 0.3 * bal_rev + 100.0 * M, "cash": 100.0 * M,
            "shortTermInvestments": 0.0, "currentLiabilities": 0.2 * bal_rev + 50.0 * M,
            "loansAndFinancing": 50.0 * M, "longTermLoansAndFinancing": 400.0 * M,
            "shareholdersEquity": 1.2 * bal_rev, "totalLiab": 1.8 * bal_rev + 100.0 * M,
            "profitReserves": 0.5 * bal_rev, "accumulatedProfitsOrLosses": 0.0,
            "netReceivables": 0.15 * bal_rev, "propertyPlantEquipment": bal_rev }),
        "cash-flow" => json!({ "capitalExpenditures": -0.06 * r, "operatingCashFlow": 0.22 * r }),
        "value-added" => {
            json!({ "depreciationAndAmortization": -0.05 * r, "dividends": -0.3 * ni })
        }
        _ => json!({}),
    };
    v.extend(more.as_object().unwrap().clone());
    Value::Object(v)
}

const QUARTERS: [(&str, &str); 7] = [
    ("2025-03-31", "2025-05-06"),
    ("2025-06-30", "2025-08-05"),
    ("2025-09-30", "2025-11-04"),
    ("2025-12-31", "2026-02-20"),
    ("2026-03-31", "2026-05-06"),
    ("2026-06-30", "2026-08-05"),
    ("2026-09-30", "2026-11-04"),
];

fn statement(endpoint: &str, period: &str) -> Value {
    let data: Vec<Value> = if period == "quarterly" {
        QUARTERS
            .iter()
            .rev()
            .map(|(end, filed)| {
                let y: i16 = end[..4].parse().unwrap();
                rows(endpoint, end, filed, rev(y) / 4.0, rev(y), "quarterly")
            })
            .collect()
    } else {
        (2020..=2025)
            .rev()
            .map(|y: i16| {
                rows(
                    endpoint,
                    &format!("{y}-12-31"),
                    &format!("{}-02-20", y + 1),
                    rev(y),
                    rev(y),
                    "yearly",
                )
            })
            .collect()
    };
    json!({ "results": [{ "requestedSymbol": T, "symbol": T, "data": data }] })
}

/// Weekdays from 2025-01-02 to 2026-12-09: 20.0, ×1.05 / ×0.97 alternately on the first
/// session after each filing (results after the close).
fn daily() -> Vec<(Date, f64)> {
    let releases: Vec<Date> = QUARTERS.iter().map(|q| q.1.parse().unwrap()).collect();
    let mut out = Vec::new();
    let mut d = date(2025, 1, 2);
    let mut px = 20.0;
    let mut k = 0;
    let mut pending = false;
    while d <= date(2026, 12, 9) {
        if !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
            if pending {
                px *= if k % 2 == 0 { 1.05 } else { 0.97 };
                k += 1;
                pending = false;
            }
            out.push((d, px));
            if releases.contains(&d) {
                pending = true;
            }
        }
        d = d.saturating_add(1.day());
    }
    out
}

/// 110 weekly closes: the market moves by a fixed pattern, the stock by 1.2 times it.
fn weekly(stock: bool) -> Vec<(Date, f64)> {
    let mut d = date(2024, 12, 10);
    let (mut m, mut a) = (100.0, 20.0);
    let mut out = Vec::new();
    for i in 0..110 {
        out.push((d, if stock { a } else { m }));
        let r = f64::from((i * 7) % 11 - 5) / 100.0;
        m *= 1.0 + r;
        a *= 1.0 + 1.2 * r;
        d = d.saturating_add(7.days());
    }
    out
}

fn monthly() -> Vec<(Date, f64)> {
    (0..60)
        .map(|i: i16| {
            let d = date(2022 + i / 12, (i % 12 + 1) as i8, 1);
            (d, 20.0 + f64::from(i) * 0.1)
        })
        .collect()
}

fn hist_json(sym: &str, px: &[(Date, f64)]) -> Value {
    let tz = jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap();
    let rows: Vec<Value> = px
        .iter()
        .map(|(d, c)| {
            let ts = tz
                .to_ambiguous_timestamp(d.at(0, 0, 0, 0))
                .compatible()
                .unwrap()
                .as_second();
            json!({ "date": ts, "close": c, "adjustedClose": c })
        })
        .collect();
    json!({ "results": [{ "requestedSymbol": sym, "data": { "historicalDataPrice": rows } }] })
}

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
        let q = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        };
        let path = url.path().trim_start_matches("/api/").to_owned();
        let one = |data: Value| json!({ "results": [{ "requestedSymbol": T, "data": data }] });
        let body: Option<Value> = match (url.host_str().unwrap_or_default(), path.as_str()) {
            (
                "brapi.dev",
                p @ ("v2/stocks/income-statement"
                | "v2/stocks/balance-sheet"
                | "v2/stocks/cash-flow"
                | "v2/stocks/value-added"),
            ) => Some(statement(p.trim_start_matches("v2/stocks/"), &q("period"))),
            ("brapi.dev", "v2/stocks/quote") => Some(one(json!({
                "regularMarketPrice": PRICE, "longName": "SINTETICA AA S.A.", "currency": "BRL",
                "marketCap": PRICE * SHARES }))),
            ("brapi.dev", "v2/stocks/statistics") => Some(one(json!({
                "sharesOutstanding": SHARES, "marketCap": PRICE * SHARES, "beta": 0.9,
                "trailingPE": 12.0 }))),
            ("brapi.dev", "v2/stocks/financial-data") => Some(one(json!({
                "targetLowPrice": 25.0, "targetMeanPrice": 32.0, "targetHighPrice": 40.0,
                "numberOfAnalystOpinions": 5, "totalDebt": 450.0 * M, "totalCash": 100.0 * M }))),
            ("brapi.dev", "v2/stocks/historical") => {
                let sym = q("symbols");
                let px = match (q("interval").as_str(), q("range").as_str()) {
                    ("1wk", _) => weekly(sym != "^BVSP"),
                    ("1mo", _) => monthly(),
                    (_, "1y") => daily()
                        .into_iter()
                        .filter(|(d, _)| *d > date(2025, 12, 9))
                        .collect(),
                    _ => daily(),
                };
                Some(hist_json(&sym, &px))
            }
            ("brapi.dev", "quote/list") => Some(json!({ "stocks": [] })),
            ("brapi.dev", "v2/futures/term-structure") => Some(json!({ "contracts": [
                { "symbol": "DI1F27", "expirationDate": "2027-01-04", "settlementRate": 13.0 },
                { "symbol": "DI1F31", "expirationDate": "2031-01-02", "settlementRate": 12.0 },
                { "symbol": "DI1F37", "expirationDate": "2037-01-02", "settlementRate": 12.0 } ] })),
            ("brapi.dev", "v2/options/expirations") => Some(json!({
                "expirations": ["2027-01-15", "2027-03-19", "2027-04-16"] })),
            ("brapi.dev", "v2/options/chain") => Some(json!({
                "underlying": T, "expirationDate": q("expirationDate"), "date": "2026-12-09",
                "series": [
                    { "symbol": "ZZAAC300", "side": "call", "strike": 30, "close": 2.0 },
                    { "symbol": "ZZAAO300", "side": "put", "strike": 30, "close": 1.6 },
                    { "symbol": "ZZAAC320", "side": "call", "strike": 32, "close": 1.0 },
                    { "symbol": "ZZAAC280", "side": "call", "strike": 28, "close": 3.5 } ] })),
            _ => None,
        };
        Box::pin(async move {
            Ok(match body {
                Some(b) => RawResponse::ok(b.to_string().into_bytes()),
                None => RawResponse {
                    status: 404,
                    retry_after: None,
                    body: b"{}".to_vec(),
                },
            })
        })
    }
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

fn req(kind: &str, params: Value, as_of: &str) -> Value {
    json!({ "kind": kind, "symbols": [T], "params": params, "as_of": as_of })
}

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

fn rows_of(resp: &Value, table: &str) -> Vec<serde_json::Map<String, Value>> {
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

fn fnum(resp: &Value, label: &str) -> f64 {
    let s = fact(resp, label).unwrap_or_else(|| panic!("no fact {label}: {resp}"));
    s.trim_end_matches('%')
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn live(resp: &Value) {
    assert_eq!(resp["source"]["state"], "live", "{resp}");
    assert_eq!(resp["source"]["known_at"], NOW);
    assert_eq!(resp["source"]["personal_use"], false);
}

/// The WACC the fixture implies: rf 12% (flat DI1 between 4 and 10 years), β 1.2, ERP 5%,
/// Kd 45/450 = 10%, t 34%, E = 3 000 M, D = 450 − 100 = 350 M.
fn expected_wacc() -> val::WaccOut {
    val::wacc(&val::WaccInputs {
        rf: 0.12,
        beta: 1.2,
        erp: 0.05,
        crp: 0.0,
        kd: 0.10,
        tax: 0.34,
        e: PRICE * SHARES,
        d: 350.0 * M,
    })
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn cmd_wacc_capm_di1_ols_beta_and_filed_cost_of_debt() {
    let r = Arc::new(Router::default());
    let t = boot(&r, true).await;
    let resp = settled(&t, req("wacc", json!({}), NOW)).await;
    live(&resp);
    let w = expected_wacc();
    assert!(
        (fnum(&resp, "WACC") - w.wacc * 100.0).abs() < 0.006,
        "{resp}"
    );
    assert!((fnum(&resp, "Cost of equity (Ke)") - 18.0).abs() < 0.006);
    let inputs = rows_of(&resp, "inputs");
    let by = |label: &str| inputs.iter().find(|r| r["input"] == label).unwrap().clone();
    assert_eq!(by("Risk-free rate (10y)")["basis"], "market");
    assert!((by("Risk-free rate (10y)")["value"].as_f64().unwrap() - 0.12).abs() < 1e-9);
    assert!((by("Beta")["value"].as_f64().unwrap() - 1.2).abs() < 1e-9);
    assert_eq!(by("Cost of debt (pre-tax)")["basis"], "filings");
    assert_eq!(by("Equity risk premium")["basis"], "convention");
    assert!(r.count("term-structure?asset=DI1") >= 1);
    assert!(r.count("BVSP") >= 1);

    // A typed input wins and is labelled.
    let typed = settled(&t, req("wacc", json!({ "beta": "1.0", "rf": "10" }), NOW)).await;
    assert!((fnum(&typed, "Cost of equity (Ke)") - 15.0).abs() < 0.006);
    let inputs = rows_of(&typed, "inputs");
    assert!(inputs
        .iter()
        .any(|r| r["input"] == "Beta" && r["basis"] == "user"));

    // Rule D3: a cutoff before the capture withholds the view.
    let early = t
        .handle
        .call(
            ClientRole::Desktop,
            "company.data",
            req("wacc", json!({}), BEFORE),
        )
        .await
        .unwrap();
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(early["facts"].as_array().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn cmd_wacc_without_a_brapi_key_fetches_nothing() {
    let r = Arc::new(Router::default());
    let t = boot(&r, false).await;
    let resp = settled(&t, req("wacc", json!({}), NOW)).await;
    assert_eq!(resp["source"]["reason"], "MISSING_CREDENTIAL", "{resp}");
    assert_eq!(r.count("brapi.dev"), 0);
}

/// The base case the fixture implies (5-year medians, growth fading 10% → 4%).
fn expected_case(wacc: f64) -> val::DcfCase {
    let rev0 = rev(2025);
    val::DcfCase {
        revenue0: rev0,
        nwc0: Some(0.1 * rev0),
        drivers: val::Drivers {
            growth: val::fade(0.10, 0.04, 5),
            margin: vec![0.2; 5],
            da: vec![0.05; 5],
            capex: vec![0.06; 5],
            nwc: vec![0.1; 5],
            tax: vec![0.3; 5],
        },
        wacc,
        terminal: val::Terminal::Gordon(0.04),
        stub: 22.0 / 365.25,
        mid: true,
        net_debt: 350.0 * M,
        minorities: 0.0,
        nonop: 0.0,
        shares: SHARES,
    }
}

#[tokio::test(start_paused = true)]
async fn cmd_dcf_fcff_value_matches_the_core_model_with_scenarios_and_reverse() {
    let r = Arc::new(Router::default());
    let t = boot(&r, true).await;
    let resp = settled(&t, req("dcf", json!({}), NOW)).await;
    live(&resp);
    let expected = expected_case(expected_wacc().wacc).per_share().unwrap();
    let got = fnum(&resp, "Value per share");
    assert!((got - expected).abs() < 0.006, "{got} vs {expected}");
    assert_eq!(
        fact(&resp, "Model").unwrap(),
        "FCFF (free cash flow to the firm)"
    );
    let proj = rows_of(&resp, "projection");
    assert_eq!(proj.len(), 6);
    assert_eq!(proj[0]["year"], "2026E");
    assert!((proj[0]["revenue"].as_f64().unwrap() - rev(2025) * 1.1).abs() < 1.0);
    assert_eq!(proj[5]["year"], "Terminal");
    let sc = rows_of(&resp, "scenarios");
    let v: Vec<f64> = sc.iter().map(|r| r["value"].as_f64().unwrap()).collect();
    assert!(v[0] < v[1] && v[1] < v[2]);
    assert_eq!(rows_of(&resp, "sensitivity").len(), 5);
    assert!(fact(&resp, "Price implies flat growth").is_some());
    let drivers = rows_of(&resp, "drivers");
    assert!((drivers[0]["median"].as_f64().unwrap() - 0.10).abs() < 1e-9);

    // Overrides: a typed WACC and the exit-multiple method.
    let typed = settled(&t, req("dcf", json!({ "wacc": "12" }), NOW)).await;
    let e12 = expected_case(0.12).per_share().unwrap();
    assert!((fnum(&typed, "Value per share") - e12).abs() < 0.006);
    let exit = settled(
        &t,
        req("dcf", json!({ "method": "exit", "exit": "6" }), NOW),
    )
    .await;
    assert_eq!(fact(&exit, "Exit EV/EBITDA").unwrap(), "6.0x");
}

#[tokio::test(start_paused = true)]
async fn cmd_dcfmc_distribution_is_deterministic_with_percentiles_and_tornado() {
    let r = Arc::new(Router::default());
    let t = boot(&r, true).await;
    let resp = settled(&t, req("dcfmc", json!({ "n": "500" }), NOW)).await;
    live(&resp);
    let p = rows_of(&resp, "percentiles");
    let vals: Vec<f64> = p.iter().map(|r| r["value"].as_f64().unwrap()).collect();
    assert!(vals.windows(2).all(|w| w[0] <= w[1]), "{vals:?}");
    let hist = rows_of(&resp, "histogram");
    let total: f64 = hist.iter().map(|r| r["count"].as_f64().unwrap()).sum();
    assert!(fact(&resp, "Draws")
        .unwrap()
        .starts_with(&format!("{total} valid of 500")));
    assert_eq!(rows_of(&resp, "tornado").len(), 5);
    // The same seed gives the same distribution (a new key: another seed parameter).
    let again = settled(&t, req("dcfmc", json!({ "n": "500", "seed": "7" }), NOW)).await;
    assert_eq!(rows_of(&again, "percentiles"), p);
}

#[tokio::test(start_paused = true)]
async fn cmd_ffld_ranges_by_method_with_unavailable_reasons() {
    let r = Arc::new(Router::default());
    let t = boot(&r, true).await;
    let resp = settled(&t, req("ffld", json!({}), NOW)).await;
    live(&resp);
    let bars = rows_of(&resp, "bars");
    let method = |m: &str| {
        bars.iter()
            .find(|b| b["method"].as_str().unwrap().starts_with(m))
            .cloned()
    };
    let targets = method("Analyst targets").unwrap();
    assert_eq!(targets["low"], 25.0);
    assert_eq!(targets["high"], 40.0);
    assert!(method("DCF (WACC").is_some());
    assert!(method("DCF bear").is_some());
    assert!(method("52-week range").is_some());
    let own = method("Own 5-year P/E range").unwrap();
    assert!(own["low"].as_f64().unwrap() <= own["high"].as_f64().unwrap());
    for b in &bars {
        assert!(
            b["low"].as_f64().unwrap() <= b["high"].as_f64().unwrap(),
            "{b:?}"
        );
    }
    // No peers in the sector list: the peer methods are listed with the reason, never drawn.
    let un = rows_of(&resp, "unavailable");
    assert!(un.iter().any(|u| u["method"] == "Peers P/E"), "{un:?}");
    assert_eq!(fact(&resp, "Price").unwrap(), "30.00");
}

fn fin(y: i16) -> val::FinYear {
    let r = rev(y);
    let ni = 0.7 * (0.2 * r - 20.0 * M);
    val::FinYear {
        revenue: Some(r),
        gross_profit: Some(0.4 * r + 10.0 * M),
        ebit: Some(0.2 * r),
        net_income: Some(ni),
        cfo: Some(0.22 * r),
        total_assets: Some(3.0 * r + 100.0 * M),
        current_assets: Some(0.3 * r + 100.0 * M),
        current_liabilities: Some(0.2 * r + 50.0 * M),
        long_term_debt: Some(400.0 * M),
        retained_earnings: Some(0.5 * r),
        equity: Some(1.2 * r),
        total_liabilities: Some(1.8 * r + 100.0 * M),
        receivables: Some(0.15 * r),
        ppe: Some(r),
        da: Some(0.05 * r),
        sga: Some(0.1 * r),
    }
}

#[tokio::test(start_paused = true)]
async fn cmd_score_piotroski_altman_beneish_by_year() {
    let r = Arc::new(Router::default());
    let t = boot(&r, true).await;
    let resp = settled(&t, req("score", json!({}), NOW)).await;
    live(&resp);
    let (_, passed, computed) = val::piotroski(&fin(2025), &fin(2024), Some(&fin(2023)), None);
    assert_eq!(
        fact(&resp, "Piotroski F").unwrap(),
        format!("{passed}/{computed}")
    );
    assert_eq!((passed, computed), (6, 8));
    let z = val::altman(&fin(2025), val::AltmanVariant::Ems, None)
        .z
        .unwrap();
    let alt = fact(&resp, "Altman Z''-EMS").unwrap();
    assert!(alt.starts_with(&format!("{z:.2}")), "{alt} vs {z}");
    let (_, m, _) = val::beneish(&fin(2025), &fin(2024));
    assert!(fact(&resp, "Beneish M")
        .unwrap()
        .starts_with(&format!("{:.2}", m.unwrap())));
    let summary = rows_of(&resp, "summary");
    assert_eq!(summary.len(), 5);
    assert_eq!(summary[0]["year"], "2025-12-31");
    let p = rows_of(&resp, "piotroski");
    assert_eq!(p.len(), 9);
    assert_eq!(p[6]["pass"], Value::Null);
}

#[tokio::test(start_paused = true)]
async fn cmd_ernm_straddle_implied_move_against_past_results_moves() {
    let r = Arc::new(Router::default());
    let t = boot(&r, true).await;
    let resp = settled(&t, req("ernm", json!({}), NOW)).await;
    live(&resp);
    // The DFP filed 2026-02-20 + 52 weeks → 2027-02-19 (Friday), day 0 Monday 2027-02-22.
    assert!(fact(&resp, "Next results")
        .unwrap()
        .starts_with("2027-02-19 (estimated"));
    assert_eq!(
        fact(&resp, "Reaction session (day 0)").unwrap(),
        "2027-02-22"
    );
    let s = rows_of(&resp, "straddle");
    assert_eq!(s.len(), 2);
    assert_eq!(s[0]["expiry"], "2027-03-19");
    // ATM 30: 2.0 + 1.6 = 3.6 → 12% of 30 (the 32 and 28 strikes lack a put).
    assert_eq!(s[0]["strike"], 30.0);
    assert!((s[0]["implied_move"].as_f64().unwrap() - 0.12).abs() < 1e-12);
    let h = rows_of(&resp, "history");
    assert_eq!(h.len(), 7);
    // Newest first: the 7th release moved ×1.05 (k = 6, even).
    assert!((h[0]["move"].as_f64().unwrap() - 0.05).abs() < 1e-9);
    assert!((h[1]["move"].as_f64().unwrap() + 0.03).abs() < 1e-9);
    assert_eq!(fact(&resp, "Past moves above implied").unwrap(), "0.00%");

    // A typed past date: no implied move from post-event prices.
    let past = settled(&t, req("ernm", json!({ "date": "2026-11-04" }), NOW)).await;
    assert!(rows_of(&past, "straddle").is_empty());
}

async fn put_est(t: &TestHost, key: &str, v: Value) {
    t.handle
        .call(
            ClientRole::Desktop,
            "user.state",
            json!({ "action": "put", "ns": "estimates", "key": key, "value_json": v.to_string() }),
        )
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn cmd_est_surprise_uses_the_revision_made_before_the_filing() {
    let r = Arc::new(Router::default());
    let t = boot(&r, true).await;
    put_est(&t, "ZZAA3/1", json!({ "metric": "revenue", "period": "2025", "value": 1500.0 * M, "as_of": "2025-10-01", "source": "me" })).await;
    // Revised after the DFP was filed (2026-02-20): never used for the surprise.
    put_est(&t, "ZZAA3/2", json!({ "metric": "revenue", "period": "2025", "value": 1700.0 * M, "as_of": "2026-03-01", "source": "me", "supersedes": "ZZAA3/1" })).await;
    put_est(&t, "ZZAA3/3", json!({ "metric": "net_income", "period": "2026Q3", "value": 50.0 * M, "as_of": "2026-10-01", "source": "house" })).await;
    put_est(
        &t,
        "ZZAA3/4",
        json!({ "metric": "ebit", "period": "2026", "value": 300.0 * M, "as_of": "2026-06-01" }),
    )
    .await;
    put_est(&t, "ZZAA3/5", json!({ "metric": "ebit", "period": "2026", "value": 0, "as_of": "2026-06-02", "deleted": true, "supersedes": "ZZAA3/4" })).await;
    let resp = settled(&t, req("est", json!({}), NOW)).await;
    live(&resp);
    let e = rows_of(&resp, "estimates");
    assert_eq!(e.len(), 2, "{e:?}");
    let revenue = e.iter().find(|r| r["metric"] == "Net revenue").unwrap();
    assert_eq!(revenue["value"], 1700.0 * M);
    assert_eq!(revenue["revisions"], 1.0);
    let s = rows_of(&resp, "surprise");
    let sr = s.iter().find(|r| r["metric"] == "Net revenue").unwrap();
    assert_eq!(sr["estimate"], 1500.0 * M);
    assert_eq!(sr["est_as_of"], "2025-10-01");
    assert_eq!(sr["filed"], "2026-02-20");
    assert!(
        (sr["surprise"].as_f64().unwrap() - (rev(2025) - 1500.0 * M) / (1500.0 * M)).abs() < 1e-9
    );
    let q = s.iter().find(|r| r["period"] == "2026Q3").unwrap();
    let ni_q = 0.7 * (0.2 * rev(2026) / 4.0 - 20.0 * M);
    assert!((q["actual"].as_f64().unwrap() - ni_q).abs() < 1.0);

    // A new row is seen at once (the cached view is keyed by the rows).
    put_est(
        &t,
        "ZZAA3/6",
        json!({ "metric": "eps", "period": "2026", "value": 2.0, "as_of": "2026-12-01" }),
    )
    .await;
    let again = settled(&t, req("est", json!({}), NOW)).await;
    assert_eq!(rows_of(&again, "estimates").len(), 3);
}

#[tokio::test(start_paused = true)]
async fn cmd_modl_consensus_by_metric_and_period_from_recorded_sources() {
    let r = Arc::new(Router::default());
    let t = boot(&r, false).await;
    put_est(&t, "ZZAA3/1", json!({ "metric": "revenue", "period": "2026", "value": 1600.0, "as_of": "2026-10-01", "source": "me" })).await;
    put_est(&t, "ZZAA3/2", json!({ "metric": "revenue", "period": "2026", "value": 1800.0, "as_of": "2026-11-01", "source": "house A" })).await;
    put_est(&t, "ZZAA3/3", json!({ "metric": "eps", "period": "2027", "value": 2.5, "as_of": "2026-11-01", "source": "house A" })).await;
    let resp = settled(&t, req("modl", json!({}), NOW)).await;
    assert_eq!(resp["source"]["state"], "live", "{resp}");
    let c = rows_of(&resp, "consensus");
    assert_eq!(c.len(), 2);
    assert_eq!(c[0]["metric"], "Net revenue");
    assert_eq!(c[0]["n"], 2.0);
    assert_eq!(c[0]["mean"], 1700.0);
    assert_eq!(c[0]["low"], 1600.0);
    assert_eq!(c[0]["high"], 1800.0);
    assert_eq!(rows_of(&resp, "by_source").len(), 3);
    // MODL reads no vendor: works without the brapi key.
    assert_eq!(r.count("brapi.dev"), 0);
    let only = settled(&t, req("modl", json!({ "metric": "eps" }), NOW)).await;
    assert_eq!(rows_of(&only, "consensus").len(), 1);
}
