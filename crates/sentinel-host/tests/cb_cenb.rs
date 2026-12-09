//! The `CENB` central bank monitor through the real host path (SPEC-0021 Amendment A4):
//! `cb.snapshot` for the BCB (SGS + Focus, keyless), the Fed (FRED, BYOK from the
//! vault) and the ECB (the DBnomics mirror), the decisions derived from the
//! policy-rate series, the curated calendar, the forecast grid and the Rule D3 `as_of`
//! cutoff. Synthetic payloads only (never real captures), served by a URL-routing fake
//! transport.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Tuesday 2026-12-08, 18:00 UTC.
const NOW: &str = "2026-12-08T18:00:00Z";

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

// ----------------------------------------------------------------------- BCB

fn sgs(code: &str) -> Value {
    let rows: &[(&str, &str)] = match code {
        "432" => &[
            ("31/12/2025", "15.00"),
            ("18/03/2026", "15.00"),
            ("19/03/2026", "14.50"),
            ("07/05/2026", "14.50"),
            ("18/06/2026", "14.25"),
            ("07/12/2026", "14.25"),
        ],
        "1178" => &[("07/12/2026", "14.15")],
        "13522" => &[
            ("01/12/2024", "4.83"),
            ("01/12/2025", "4.50"),
            ("01/10/2026", "4.10"),
        ],
        "1" => &[("07/12/2026", "5.3012")],
        "13621" => &[("01/10/2026", "350000")],
        "7326" => &[("01/01/2025", "3.4")],
        _ => &[],
    };
    Value::Array(
        rows.iter()
            .map(|(d, v)| json!({ "data": d, "valor": v }))
            .collect(),
    )
}

fn focus(indicator: &str, year: &str) -> Value {
    let median = match (indicator, year) {
        ("IPCA", "2027") => Some(4.0),
        ("Selic", "2027") => Some(12.25),
        ("PIB Total", "2026") => Some(2.1),
        _ => None,
    };
    let rows: Vec<Value> = median
        .into_iter()
        .map(|m| {
            json!({ "Indicador": indicator, "Data": "2026-12-04", "DataReferencia": year,
                    "Mediana": m, "baseCalculo": 0 })
        })
        .collect();
    json!({ "value": rows })
}

// ---------------------------------------------------------------------- FRED

fn fred(series: &str) -> Value {
    let rows: &[(&str, &str, f64)] = match series {
        "DFEDTARU" => &[
            ("2025-12-11", "2025-12-12", 3.75),
            ("2026-06-18", "2026-06-19", 3.50),
            ("2026-12-07", "2026-12-07", 3.50),
        ],
        "DFEDTARL" => &[
            ("2025-12-11", "2025-12-12", 3.50),
            ("2026-06-18", "2026-06-19", 3.25),
            ("2026-12-07", "2026-12-07", 3.25),
        ],
        "EFFR" => &[("2026-12-07", "2026-12-07", 3.33)],
        "IORB" => &[
            ("2026-06-18", "2026-06-19", 3.40),
            ("2026-12-07", "2026-12-07", 3.40),
        ],
        "WALCL" => &[("2026-12-02", "2026-12-04", 6_500_000.0)],
        "RRPONTSYD" => &[("2026-12-07", "2026-12-07", 150.0)],
        "CPIAUCSL" => &[
            ("2025-10-01", "2025-11-13", 320.0),
            ("2026-10-01", "2026-11-13", 329.6),
        ],
        "PCEPILFE" => &[
            ("2025-10-01", "2025-11-26", 125.0),
            ("2026-10-01", "2026-11-25", 128.5),
        ],
        "PCEPI" => &[
            ("2024-12-01", "2025-01-31", 123.0),
            ("2025-12-01", "2026-01-30", 126.075),
        ],
        "UNRATE" => &[
            ("2025-12-01", "2026-01-09", 4.2),
            ("2026-11-01", "2026-12-04", 4.4),
        ],
        "GDPC1" => &[
            ("2024-10-01", "2025-01-30", 23_000.0),
            ("2025-10-01", "2026-01-29", 23_460.0),
        ],
        "FEDTARMD" => &[
            ("2026-01-01", "2026-09-17", 3.6),
            ("2027-01-01", "2026-09-17", 3.1),
        ],
        "GDPC1MD" => &[("2027-01-01", "2026-09-17", 1.8)],
        "UNRATEMD" => &[("2027-01-01", "2026-09-17", 4.4)],
        "PCECTPIMD" => &[("2027-01-01", "2026-09-17", 2.4)],
        _ => &[],
    };
    let obs: Vec<Value> = rows
        .iter()
        .map(|(date, rt, v)| {
            json!({ "realtime_start": rt, "realtime_end": "9999-12-31", "date": date,
                    "value": format!("{v}") })
        })
        .collect();
    json!({ "count": obs.len(), "offset": 0, "limit": 100_000, "observations": obs })
}

// ------------------------------------------------------------------- DBnomics

fn dbn(provider: &str, dataset: &str, series: &str) -> Option<Value> {
    let (freq, rows): (&str, &[(&str, &str, f64)]) = match series {
        "D.U2.EUR.4F.KR.DFR.LEV" => (
            "daily",
            &[
                ("2025-06-11", "2025-06-11", 2.00),
                ("2026-01-02", "2026-01-02", 2.00),
                ("2026-06-10", "2026-06-10", 1.75),
                ("2026-12-07", "2026-12-07", 1.75),
            ],
        ),
        "D.U2.EUR.4F.KR.MRR_FR.LEV" => ("daily", &[("2026-12-07", "2026-12-07", 1.90)]),
        "D.U2.EUR.4F.KR.MLFR.LEV" => (
            "daily",
            &[
                ("2026-06-10", "2026-06-10", 2.15),
                ("2026-12-07", "2026-12-07", 2.15),
            ],
        ),
        "B.EU000A2X2A25.WT" => ("daily", &[("2026-12-07", "2026-12-07", 1.66)]),
        "W.U2.C.T000000.Z5.Z01" => ("weekly", &[("2026-W48", "2026-11-27", 6_300_000.0)]),
        "M.RCH_A.CP00.EA" => (
            "monthly",
            &[
                ("2025-12", "2025-12-01", 2.0),
                ("2026-10", "2026-10-01", 2.1),
            ],
        ),
        _ => return None,
    };
    Some(json!({
        "_meta": { "version": "22.1.0" },
        "provider": { "code": provider, "name": "Synthetic", "terms_of_use": "https://example.org/terms" },
        "series": { "num_found": 1, "limit": 1000, "offset": 0, "docs": [{
            "provider_code": provider,
            "dataset_code": dataset,
            "dataset_name": "Synthetic",
            "series_code": series,
            "series_name": "Synthetic series",
            "@frequency": freq,
            "indexed_at": "2026-12-08T07:00:00Z",
            "dimensions": {},
            "period": rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            "period_start_day": rows.iter().map(|r| r.1).collect::<Vec<_>>(),
            "value": rows.iter().map(|r| r.2).collect::<Vec<_>>(),
        }]}
    }))
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        self.seen.lock().unwrap().push(url.to_string());
        let query: HashMap<String, String> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let path = url.path().to_owned();
        let body = if let Some(rest) = path.strip_prefix("/dados/serie/bcdata.sgs.") {
            Some(sgs(rest.trim_end_matches("/dados")))
        } else if path.ends_with("/ExpectativasMercadoAnuais") {
            let filter = query.get("$filter").cloned().unwrap_or_default();
            let quoted: Vec<&str> = filter.split('\'').collect();
            Some(focus(quoted[1], quoted[3]))
        } else if path.ends_with("/fred/series/observations") {
            Some(fred(&query["series_id"]))
        } else if let Some(rest) = path.strip_prefix("/v22/series/") {
            let parts: Vec<&str> = rest.split('/').collect();
            dbn(parts[0], parts[1], parts[2])
        } else {
            None
        };
        Box::pin(async move {
            Ok(match body {
                Some(b) => RawResponse::ok(serde_json::to_vec(&b).unwrap()),
                None => RawResponse {
                    status: 404,
                    retry_after: None,
                    body: b"{}".to_vec(),
                },
            })
        })
    }
}

async fn snapshot(t: &TestHost, bank: &str, as_of: &str) -> Value {
    t.handle
        .call(
            ClientRole::Desktop,
            "cb.snapshot",
            json!({ "bank": bank, "as_of": as_of }),
        )
        .await
        .unwrap()
}

async fn settled(t: &TestHost, bank: &str) -> Value {
    for _ in 0..200 {
        let resp = snapshot(t, bank, NOW).await;
        if resp["refreshing"] == json!(false) {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("the {bank} refresh never settled");
}

fn metric<'a>(resp: &'a Value, key: &str) -> &'a Value {
    resp["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["key"] == key)
        .unwrap_or_else(|| panic!("{key} missing in {resp}"))
}

fn forecast(resp: &Value, row: &str, year: i64) -> Value {
    resp["forecasts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["row"] == row && f["year"] == year)
        .unwrap_or_else(|| panic!("{row} {year} missing"))["value"]
        .clone()
}

fn near(v: &Value, want: f64) {
    let got = v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"));
    assert!((got - want).abs() < 1e-9, "{got} != {want}");
}

#[tokio::test(start_paused = true)]
async fn cmd_cenb_central_banks_snapshot_metrics_decisions_calendar_and_cutoff() {
    let router = Arc::new(Router::default());
    let t = Setup::new(NOW).transport(router.clone()).boot().await;

    // ---- BCB (keyless) -----------------------------------------------------------
    let bcb = settled(&t, "BCB").await;
    assert_eq!(bcb["bank"], "BCB");
    assert_eq!(bcb["instrument"], "Selic target");
    assert_eq!(metric(&bcb, "policy_rate")["value"], 14.25);
    assert_eq!(metric(&bcb, "policy_rate")["date"], "2026-12-07");
    assert_eq!(metric(&bcb, "policy_rate")["source"], "bcb.sgs.432");
    assert_eq!(metric(&bcb, "policy_rate")["known_at"], NOW);
    assert_eq!(metric(&bcb, "effective_rate")["value"], 14.15);
    assert_eq!(metric(&bcb, "cpi_yoy")["value"], 4.10);
    assert_eq!(metric(&bcb, "fx_ref")["value"], 5.3012);
    near(&metric(&bcb, "reserves")["value"], 350.0);
    assert_eq!(metric(&bcb, "exp_cpi")["value"], 4.0);
    assert_eq!(metric(&bcb, "exp_cpi")["label"], "Focus IPCA 2027");
    assert_eq!(metric(&bcb, "exp_policy")["value"], 12.25);
    let decisions = bcb["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 2, "holds are not decisions");
    assert_eq!(decisions[0]["decision_date"], "2026-06-18");
    assert_eq!(decisions[0]["rate"], 14.25);
    assert_eq!(decisions[0]["change_bp"], -25.0);
    assert_eq!(decisions[1]["change_bp"], -50.0);
    let calendar = bcb["calendar"].as_array().unwrap();
    assert_eq!(calendar.len(), 9);
    assert_eq!(calendar[0]["kind"], "decision");
    assert_eq!(calendar[0]["event_ts_utc"], "2026-12-09T21:30:00Z");
    assert_eq!(calendar[0]["status"], "scheduled");
    assert_eq!(forecast(&bcb, "gdp", 2025), 3.4);
    assert_eq!(forecast(&bcb, "cpi", 2025), 4.50);
    assert_eq!(forecast(&bcb, "cpi", 2024), 4.83);
    assert_eq!(forecast(&bcb, "policy_rate", 2025), 15.0);
    assert!(forecast(&bcb, "policy_rate", 2022).is_null());
    assert_eq!(forecast(&bcb, "gdp", 2026), 2.1);
    assert!(forecast(&bcb, "unemployment", 2026).is_null());

    // Rule D3: the SGS values are known from their first capture only.
    let past = snapshot(&t, "BCB", "2026-12-08T17:00:00Z").await;
    assert!(metric(&past, "policy_rate")["value"].is_null());
    assert_eq!(metric(&past, "policy_rate")["reason"], "NOT_KNOWN_AS_OF");
    assert!(past["decisions"].as_array().unwrap().is_empty());
    assert_eq!(past["calendar"].as_array().unwrap().len(), 9);

    // Hourly cadence: a second ask is served from memory.
    let before = router.count("bcdata.sgs");
    let _ = snapshot(&t, "BCB", NOW).await;
    assert_eq!(router.count("bcdata.sgs"), before);

    // ---- ECB (DBnomics mirror, keyless) --------------------------------------------
    let ecb = settled(&t, "ECB").await;
    assert_eq!(ecb["instrument"], "Deposit facility rate");
    assert_eq!(metric(&ecb, "policy_rate")["value"], 1.75);
    assert_eq!(metric(&ecb, "mro_rate")["value"], 1.90);
    assert_eq!(metric(&ecb, "lending_rate")["value"], 2.15);
    assert_eq!(metric(&ecb, "effective_rate")["value"], 1.66);
    near(&metric(&ecb, "balance_sheet")["value"], 6_300.0);
    assert_eq!(metric(&ecb, "cpi_yoy")["value"], 2.1);
    let decisions = ecb["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0]["decision_date"], "2026-06-10");
    assert_eq!(decisions[0]["change_bp"], -25.0);
    assert_eq!(decisions[0]["lending"], 2.15);
    assert_eq!(forecast(&ecb, "cpi", 2025), 2.0);
    assert_eq!(ecb["calendar"][0]["event_ts_utc"], "2026-12-17T13:15:00Z");

    // ---- Fed (FRED BYOK): locked vault, then no key, then the key -------------------
    let fed = settled(&t, "FED").await;
    assert_eq!(metric(&fed, "policy_rate")["reason"], "VAULT_LOCKED");
    assert!(metric(&fed, "policy_rate")["value"].is_null());
    assert_eq!(fed["calendar"][0]["event_ts_utc"], "2026-12-09T19:00:00Z");
    assert_eq!(router.count("stlouisfed"), 0);
    t.unlock().await;
    t.clock.advance(jiff::SignedDuration::from_secs(20));
    let fed = settled(&t, "FED").await;
    assert_eq!(metric(&fed, "policy_rate")["reason"], "MISSING_CREDENTIAL");
    t.put_key("fred_alfred", CANARY).await;
    t.clock.advance(jiff::SignedDuration::from_secs(20));
    let fed = settled(&t, "FED").await;
    assert_eq!(fed["instrument"], "Fed funds target range");
    assert_eq!(metric(&fed, "policy_rate")["value"], 3.50);
    assert_eq!(metric(&fed, "policy_lower")["value"], 3.25);
    assert_eq!(metric(&fed, "effective_rate")["value"], 3.33);
    assert_eq!(metric(&fed, "deposit_rate")["value"], 3.40);
    near(&metric(&fed, "balance_sheet")["value"], 6_500.0);
    assert_eq!(metric(&fed, "repo_facility")["value"], 150.0);
    near(&metric(&fed, "cpi_yoy")["value"], 3.0);
    near(&metric(&fed, "core_pce_yoy")["value"], 2.8);
    assert_eq!(metric(&fed, "unemployment")["value"], 4.4);
    assert_eq!(metric(&fed, "exp_policy")["value"], 3.1);
    assert_eq!(metric(&fed, "exp_cpi")["value"], 2.4);
    let decisions = fed["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0]["decision_date"], "2026-06-18");
    assert_eq!(decisions[0]["rate"], 3.375);
    assert_eq!(decisions[0]["change_bp"], -25.0);
    assert_eq!(decisions[0]["upper"], 3.50);
    assert_eq!(decisions[0]["lower"], 3.25);
    assert_eq!(decisions[0]["deposit"], 3.40);
    near(&forecast(&fed, "gdp", 2025), 2.0);
    near(&forecast(&fed, "cpi", 2025), 2.5);
    assert_eq!(forecast(&fed, "unemployment", 2025), 4.2);
    assert_eq!(forecast(&fed, "policy_rate", 2025), 3.75);
    assert_eq!(forecast(&fed, "policy_rate", 2027), 3.1);
    assert_eq!(forecast(&fed, "gdp", 2027), 1.8);
    assert!(
        !fed.to_string().contains(CANARY),
        "the key never leaves the vault"
    );
}

#[tokio::test]
async fn cenb_snapshot_rejects_an_unknown_bank_and_a_bad_cutoff() {
    let router = Arc::new(Router::default());
    let t = Setup::new(NOW).transport(router.clone()).boot().await;
    for body in [
        json!({ "bank": "BOJ", "as_of": NOW }),
        json!({ "bank": "FED", "as_of": "yesterday" }),
    ] {
        let err = t
            .handle
            .call(ClientRole::Desktop, "cb.snapshot", body)
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT");
    }
}
