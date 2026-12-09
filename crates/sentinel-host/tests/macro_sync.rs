//! Vertical slice 3, PR2: `provider.trigger_macro_sync` for BR (BCB SGS + Focus annual,
//! IBGE SIDRA + release calendar), offline over a routing transport double with
//! synthetic payloads only. Every test that constructs a `ParquetWriter` (through the
//! host) lives under `tests/` (W1 rule 4).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arrow_array::{
    Array, Date32Array, Float64Array, RecordBatch, StringArray, TimestampNanosecondArray,
};
use common::*;
use jiff::civil::Date;
use jiff::Timestamp;
use jiff::ToSpan;
use sentinel_core::econ_calendar::CalendarRegion;
use sentinel_core::shp1::{ClientRole, HostEvent};
use sentinel_core::SeriesId;
use sentinel_providers::http::{GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use sentinel_storage::AnalyticalStore;
use serde_json::{json, Value};

/// 09:05 in São Paulo on the day the November IPCA is released at 09:00 (12:00Z).
const NOW: &str = "2026-12-11T12:05:00Z";
const IPCA_MM: &str = "ibge.sidra.1737.63";
const IGPM: &str = "bcb.sgs.189";
const SELIC: &str = "bcb.sgs.432";
const FOCUS_IPCA_2027: &str = "bcb.focus.anuais.IPCA.2027";

// --------------------------------------------------------------------- transport double

type Fut<'a> = Pin<Box<dyn Future<Output = Result<RawResponse, ProviderError>> + Send + 'a>>;

/// Routes BCB/IBGE requests to synthetic bodies by a short key (`sgs:<code>`,
/// `focus:<Indicador>:<year>`, `sidra:<agregado>:<variavel>`, `cal`). Unknown keys answer
/// an empty payload of the right shape. SGS bodies are served only to the window that
/// ends in the current year (older windows are empty), calendar bodies only to page 1.
#[derive(Default)]
struct BrDouble {
    bodies: Mutex<HashMap<String, Value>>,
    delay: Mutex<Option<(String, Duration)>>,
    seen: Mutex<Vec<String>>,
}

impl BrDouble {
    fn set(&self, key: &str, body: Value) {
        self.bodies.lock().unwrap().insert(key.to_owned(), body);
    }

    fn requests(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    fn route(path: &str, query: &HashMap<String, String>) -> (String, Value) {
        if let Some(rest) = path.strip_prefix("/dados/serie/bcdata.sgs.") {
            let code = rest.trim_end_matches("/dados");
            let last_window = query
                .get("dataFinal")
                .is_some_and(|d| d.ends_with("/2026") || d.ends_with("/2027"));
            let key = if last_window {
                format!("sgs:{code}")
            } else {
                "none".to_owned()
            };
            return (key, json!([]));
        }
        if path.ends_with("/ExpectativasMercadoAnuais") {
            let filter = query.get("$filter").cloned().unwrap_or_default();
            let quoted: Vec<&str> = filter.split('\'').collect();
            // Indicador eq '<name>' and baseCalculo eq 0 and DataReferencia eq '<year>' ...
            let key = format!("focus:{}:{}", quoted[1], quoted[3]);
            return (key, json!({"value": []}));
        }
        if path.starts_with("/api/v3/calendario") {
            let key = if query.get("page").map(String::as_str) == Some("1") {
                "cal".to_owned()
            } else {
                "none".to_owned()
            };
            return (key, json!({"items": []}));
        }
        if let Some(rest) = path.strip_prefix("/api/v3/agregados/") {
            let parts: Vec<&str> = rest.split('/').collect();
            return (format!("sidra:{}:{}", parts[0], parts[4]), json!([]));
        }
        ("unknown".to_owned(), json!(null))
    }
}

impl HttpTransport for BrDouble {
    fn execute<'a>(&'a self, req: &'a GatewayRequest) -> Fut<'a> {
        Box::pin(async move {
            let url = req.resolved_url();
            let query: HashMap<String, String> = url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            let (key, empty) = Self::route(url.path(), &query);
            self.seen.lock().unwrap().push(key.clone());
            let delay = self
                .delay
                .lock()
                .unwrap()
                .as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, d)| *d);
            if let Some(delay) = delay {
                tokio::time::sleep(delay).await;
            }
            let body = self.bodies.lock().unwrap().get(&key).cloned();
            Ok(RawResponse::ok(
                serde_json::to_vec(&body.unwrap_or(empty)).unwrap(),
            ))
        })
    }
}

// --------------------------------------------------------------------- fixtures

fn sgs(rows: &[(&str, &str)]) -> Value {
    Value::Array(
        rows.iter()
            .map(|(d, v)| json!({"data": d, "valor": v}))
            .collect(),
    )
}

fn sidra(variable: &str, serie: &[(&str, &str)]) -> Value {
    let serie: serde_json::Map<String, Value> = serie
        .iter()
        .map(|(p, v)| ((*p).to_owned(), json!(v)))
        .collect();
    json!([{"id": variable, "variavel": "x", "unidade": "%", "resultados": [
        {"classificacoes": [], "series": [{"localidade": {"id": "1"}, "serie": serie}]}
    ]}])
}

fn focus(indicator: &str, year: &str, rows: &[(&str, f64)]) -> Value {
    json!({"value": rows.iter().map(|(d, m)| json!({
        "Indicador": indicator, "Data": d, "DataReferencia": year,
        "Mediana": m, "baseCalculo": 0
    })).collect::<Vec<_>>()})
}

/// The IBGE calendar: the November IPCA (09:00 BRT on 11/12/2026), the December IPCA
/// (12/01/2027) and an untrusted-time PMS row.
fn calendar() -> Value {
    json!({"items": [
        {"data_divulgacao": "11/12/2026 12:00:00", "nome_produto": "Índice Nacional de Preços ao Consumidor Amplo",
         "ano_referencia_inicio": 2026, "mes_referencia_inicio": 11, "ano_referencia_fim": 0, "mes_referencia_fim": 0},
        {"data_divulgacao": "12/01/2027 12:00:00", "nome_produto": "Índice Nacional de Preços ao Consumidor Amplo",
         "ano_referencia_inicio": 2026, "mes_referencia_inicio": 12, "ano_referencia_fim": 0, "mes_referencia_fim": 0},
        {"data_divulgacao": "15/01/2027 00:00:00", "nome_produto": "Pesquisa Mensal de Serviços",
         "ano_referencia_inicio": 2026, "mes_referencia_inicio": 11}
    ]})
}

fn base_payloads(double: &BrDouble) {
    double.set(
        &format!("sgs:{}", 432),
        sgs(&[("10/12/2026", "13.75"), ("11/12/2026", "13.75")]),
    );
    double.set(
        "sgs:189",
        sgs(&[
            ("01/10/2026", "0.20"),
            ("01/11/2026", "0.27"),
            ("01/12/2026", "0.30"),
        ]),
    );
    double.set(
        "sidra:1737:63",
        sidra(
            "63",
            &[("202512", "0.33"), ("202610", "0.14"), ("202611", "0.18")],
        ),
    );
    double.set(
        "focus:IPCA:2027",
        focus("IPCA", "2027", &[("2026-11-27", 4.1), ("2026-12-04", 4.0)]),
    );
    double.set("cal", calendar());
}

async fn boot(now: &str, double: &Arc<BrDouble>) -> TestHost {
    Setup::new(now)
        .transport(Arc::clone(double) as Arc<dyn HttpTransport>)
        .boot()
        .await
}

async fn macro_sync(
    t: &TestHost,
    dataset: &str,
    region: &str,
    force: bool,
) -> Result<Value, sentinel_core::shp1::ErrorPayload> {
    t.handle
        .call(
            ClientRole::Desktop,
            "provider.trigger_macro_sync",
            json!({"dataset": dataset, "region": region, "force": force}),
        )
        .await
}

/// Runs one sync to its end: `(rows, partition_paths)`.
async fn run(t: &TestHost, dataset: &str, force: bool) -> (u64, Vec<String>) {
    let mut events = t.handle.events();
    let resp = macro_sync(t, dataset, "BR", force).await.unwrap();
    assert_eq!(state(&resp), "accepted", "{resp}");
    match wait_job(&mut events, &job_id(&resp)).await {
        HostEvent::DataReady {
            row_count,
            partition_paths,
            dataset: ds,
            ..
        } => {
            assert_eq!(ds, dataset);
            (row_count, partition_paths)
        }
        other => panic!("job failed: {other:?}"),
    }
}

/// Every stored vintage of `series`: `(observation_date, value, known_at, vintage_id)`.
async fn vintages(t: &TestHost, series: &str) -> Vec<(String, f64, Timestamp, String)> {
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let batch = store
        .query_macro_vintages_arrow(
            &SeriesId::new(series).unwrap(),
            None,
            None,
            ts("2100-01-01T00:00:00Z"),
        )
        .await
        .unwrap();
    let b: &RecordBatch = batch.record_batch();
    let col = |n: &str| b.column_by_name(n).unwrap().clone();
    let days = col("observation_date");
    let days = days.as_any().downcast_ref::<Date32Array>().unwrap();
    let values = col("value");
    let values = values.as_any().downcast_ref::<Float64Array>().unwrap();
    let known = col("known_at");
    let known = known
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    let ids = col("vintage_id");
    let ids = ids.as_any().downcast_ref::<StringArray>().unwrap();
    (0..b.num_rows())
        .map(|i| {
            (
                Date::constant(1970, 1, 1)
                    .checked_add(i64::from(days.value(i)).days())
                    .unwrap()
                    .to_string(),
                values.value(i),
                Timestamp::from_nanosecond(i128::from(known.value(i))).unwrap(),
                ids.value(i).to_owned(),
            )
        })
        .collect()
}

fn macro_files(t: &TestHost) -> BTreeSet<std::path::PathBuf> {
    t.parquet_files()
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("macro_pit_vintages"))
        .collect()
}

// --------------------------------------------------------------------- tests

/// Brief PR2 tests: a second sync on the same payload writes 0 rows; a changed value
/// writes exactly 1 row; a preliminary → final change writes a new vintage; one file per
/// observation year per job; every row has `known_at <= captured_at`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn macro_series_fold_against_stored_heads() {
    let double = Arc::new(BrDouble::default());
    base_payloads(&double);
    let t = boot(NOW, &double).await;

    // 1. First sync: 2 (Selic) + 3 (IGP-M) + 3 (IPCA) + 2 (Focus) rows over two
    //    observation years (2025, 2026), so exactly two files for the whole job.
    let before = macro_files(&t);
    let (rows, paths) = run(&t, "macro_series", false).await;
    assert_eq!(rows, 10);
    assert_eq!(paths.len(), 2, "{paths:?}");
    let written: BTreeSet<_> = macro_files(&t).difference(&before).cloned().collect();
    assert_eq!(written.len(), 2);
    assert!(paths.iter().all(|p| p.starts_with("macro_pit_vintages/")));
    for series in [SELIC, IGPM, IPCA_MM, FOCUS_IPCA_2027] {
        for (_, _, known, _) in vintages(&t, series).await {
            assert!(known <= ts(NOW), "{series}: known_at after the capture");
        }
    }
    // Focus: one observation per survey date.
    let focus_rows = vintages(&t, FOCUS_IPCA_2027).await;
    let days: Vec<&str> = focus_rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(days, ["2026-11-27", "2026-12-04"]);

    // 2. The same payload again (force bypasses the cooldown): nothing is written.
    t.clock.set(ts("2026-12-11T13:00:00Z"));
    let files = macro_files(&t);
    let (rows, paths) = run(&t, "macro_series", true).await;
    assert_eq!((rows, paths.len()), (0, 0));
    assert_eq!(macro_files(&t), files, "no file on an unchanged payload");

    // 3. One changed value: exactly one row.
    double.set(
        "sgs:189",
        sgs(&[
            ("01/10/2026", "0.20"),
            ("01/11/2026", "0.28"),
            ("01/12/2026", "0.30"),
        ]),
    );
    t.clock.set(ts("2026-12-11T14:00:00Z"));
    let (rows, paths) = run(&t, "macro_series", true).await;
    assert_eq!((rows, paths.len()), (1, 1));
    let igpm = vintages(&t, IGPM).await;
    let november: Vec<_> = igpm.iter().filter(|r| r.0 == "2026-11-01").collect();
    assert_eq!(november.len(), 2);
    assert_eq!(november[1].1, 0.28);
    assert!(november[1]
        .3
        .starts_with("bcb-sgs-189-cap-20261211T140000Z-"));

    // 4. January: December's IGP-M is final with the same value: a new vintage.
    t.clock.set(ts("2027-01-05T12:00:00Z"));
    let (rows, _) = run(&t, "macro_series", true).await;
    assert_eq!(rows, 1);
    let december: Vec<_> = vintages(&t, IGPM)
        .await
        .into_iter()
        .filter(|r| r.0 == "2026-12-01")
        .collect();
    assert_eq!(december.len(), 2);
    assert_eq!(december[0].1, december[1].1);
    assert_eq!(december[1].2, ts("2027-01-05T12:00:00Z"));
}

/// Brief PR2 test: an IBGE release at 09:00 captured at 09:05 gets `known_at = 09:00`
/// with basis `off`; prints without a release in the calendar get the capture (`cap`);
/// a capture more than 35 days after the release gets `cap`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ibge_official_basis_within_35_days_only() {
    let double = Arc::new(BrDouble::default());
    base_payloads(&double);
    let t = boot(NOW, &double).await;
    run(&t, "macro_series", false).await;
    let ipca = vintages(&t, IPCA_MM).await;
    let november = ipca.iter().find(|r| r.0 == "2026-11-01").unwrap();
    assert_eq!(november.2, ts("2026-12-11T12:00:00Z"));
    assert!(
        november.3.starts_with("ibge-1737-63-off-20261211T120000Z-"),
        "{}",
        november.3
    );
    let october = ipca.iter().find(|r| r.0 == "2026-10-01").unwrap();
    assert_eq!(october.2, ts(NOW));
    assert!(october.3.starts_with("ibge-1737-63-cap-"), "{}", october.3);

    // 40 days later, a first capture of the same print is capture-basis.
    let late = boot("2027-01-20T12:00:00Z", &double).await;
    run(&late, "macro_series", false).await;
    let ipca = vintages(&late, IPCA_MM).await;
    let november = ipca.iter().find(|r| r.0 == "2026-11-01").unwrap();
    assert_eq!(november.2, ts("2027-01-20T12:00:00Z"));
    assert!(
        november.3.starts_with("ibge-1737-63-cap-"),
        "{}",
        november.3
    );
}

/// Brief PR2 test: a calendar with unchanged content writes nothing; the IPCA release
/// reads back at 09:00 BRT and an untrusted time stays date-only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn econ_calendar_versions_only_on_changed_content() {
    let double = Arc::new(BrDouble::default());
    base_payloads(&double);
    let t = boot(NOW, &double).await;
    let (rows, paths) = run(&t, "econ_calendar", false).await;
    assert_eq!((rows, paths.len()), (3, 1));
    assert!(paths[0].starts_with("econ_calendar/provider=ibge/"));
    let files = t.parquet_files();
    t.clock.set(ts("2026-12-12T12:00:00Z"));
    let (rows, paths) = run(&t, "econ_calendar", true).await;
    assert_eq!((rows, paths.len()), (0, 0));
    assert_eq!(t.parquet_files(), files);

    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let batch = store
        .query_econ_calendar_arrow(
            ts("2027-01-01T00:00:00Z"),
            ts("2027-02-01T00:00:00Z"),
            &[CalendarRegion::Br],
            ts("2026-12-12T12:00:00Z"),
        )
        .await
        .unwrap();
    let b = batch.record_batch();
    assert_eq!(b.num_rows(), 2);
    let precision = b.column_by_name("precision").unwrap();
    let precision = precision.as_any().downcast_ref::<StringArray>().unwrap();
    let titles = b.column_by_name("title").unwrap();
    let titles = titles.as_any().downcast_ref::<StringArray>().unwrap();
    let scheduled = b.column_by_name("scheduled_utc").unwrap();
    let scheduled = scheduled
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    for i in 0..b.num_rows() {
        if titles.value(i).starts_with("Índice") {
            assert_eq!(precision.value(i), "instant");
            assert_eq!(
                i128::from(scheduled.value(i)),
                ts("2027-01-12T12:00:00Z").as_nanosecond()
            );
        } else {
            assert_eq!(precision.value(i), "day");
        }
    }
    // Before the first capture, nothing is known.
    let none = store
        .query_econ_calendar_arrow(
            ts("2027-01-01T00:00:00Z"),
            ts("2027-02-01T00:00:00Z"),
            &[],
            ts("2026-12-11T12:04:59Z"),
        )
        .await
        .unwrap();
    assert_eq!(none.record_batch().num_rows(), 0);
}

/// Brief PR2 test: cooldown, single-flight and `force` limits, the closed values, the
/// role and the US refusal (`NO_ROUTE` until the FRED branch).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cooldown_single_flight_and_force() {
    let double = Arc::new(BrDouble::default());
    base_payloads(&double);
    *double.delay.lock().unwrap() =
        Some(("sidra:5932:6564".to_owned(), Duration::from_millis(1500)));
    let t = boot(NOW, &double).await;
    let mut events = t.handle.events();

    let first = macro_sync(&t, "macro_series", "BR", false).await.unwrap();
    assert_eq!(state(&first), "accepted");
    // Single flight per (dataset, region): `force` never bypasses it.
    for force in [false, true] {
        let again = macro_sync(&t, "macro_series", "BR", force).await.unwrap();
        assert_eq!(state(&again), "joined");
        assert_eq!(job_id(&again), job_id(&first));
    }
    // Another dataset is another key; it waits for the one host-wide macro job slot.
    let calendar = macro_sync(&t, "econ_calendar", "BR", false).await.unwrap();
    assert_eq!(state(&calendar), "accepted");
    assert_ne!(job_id(&calendar), job_id(&first));

    // Refusals.
    let us = macro_sync(&t, "macro_series", "US", false)
        .await
        .unwrap_err();
    assert_eq!(us.code, "NO_ROUTE");
    for bad in [
        json!({"dataset": "ohlcv_daily", "region": "BR", "force": false}),
        json!({"dataset": "macro_series", "region": "br", "force": false}),
        json!({"dataset": "macro_series", "region": "BR", "force": false, "series": "x"}),
    ] {
        let err = t
            .handle
            .call(ClientRole::Desktop, "provider.trigger_macro_sync", bad)
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT");
    }
    let squant = t
        .handle
        .call(
            ClientRole::Squant,
            "provider.trigger_macro_sync",
            json!({"dataset": "macro_series", "region": "BR", "force": false}),
        )
        .await
        .unwrap_err();
    assert_eq!(squant.code, "FORBIDDEN_ROLE");

    assert!(matches!(
        wait_job(&mut events, &job_id(&first)).await,
        HostEvent::DataReady { .. }
    ));
    assert!(matches!(
        wait_job(&mut events, &job_id(&calendar)).await,
        HostEvent::DataReady { .. }
    ));

    // Cooldown: fresh without force, a new job with it.
    let requests = double.requests();
    let fresh = macro_sync(&t, "macro_series", "BR", false).await.unwrap();
    assert_eq!(state(&fresh), "fresh");
    assert_eq!(job_id(&fresh), "");
    assert_eq!(
        double.requests(),
        requests,
        "a fresh answer calls no vendor"
    );
    // 6 h later the series cooldown is over; the calendar's 24 h is not.
    t.clock.set(ts("2026-12-11T18:05:01Z"));
    assert_eq!(
        state(&macro_sync(&t, "econ_calendar", "BR", false).await.unwrap()),
        "fresh"
    );
    let after = macro_sync(&t, "macro_series", "BR", false).await.unwrap();
    assert_eq!(state(&after), "accepted");
    wait_job(&mut events, &job_id(&after)).await;
    let forced = macro_sync(&t, "econ_calendar", "BR", true).await.unwrap();
    assert_eq!(state(&forced), "accepted");
    wait_job(&mut events, &job_id(&forced)).await;
}
