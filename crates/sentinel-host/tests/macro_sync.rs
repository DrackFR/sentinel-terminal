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
    Array, BooleanArray, Date32Array, Float64Array, Int32Array, ListArray, RecordBatch,
    StringArray, TimestampNanosecondArray,
};
use common::*;
use jiff::civil::{Date, DateTime};
use jiff::Timestamp;
use jiff::ToSpan;
use sentinel_core::econ_calendar::{
    display_state, CalendarKnownAtBasis, CalendarRegion, CalendarScope, CancellationEvidence,
    ChangeKind, DisplayState, KeyStrength, PublicationEvidence, ReferencePeriod,
    ReleaseEventContent, ReleaseEventKey, ReleaseEventVersion, ReleaseKind, ReleaseObservationLink,
    ReleaseStatus, SchedulePrecision, ScheduledFor, TzName, IBGE_SCOPE,
};
use sentinel_core::macro_catalog::{MacroRegion, MACRO_CATALOG};
use sentinel_core::shp1::{ClientRole, HostEvent};
use sentinel_core::{
    parquet_partition_path, AssetClass, MacroObservation, PointInTimeQuery, ProviderId, SeriesId,
    VintageId,
};
use sentinel_providers::http::{GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use sentinel_storage::AnalyticalStore;
use serde_json::{json, Value};

/// 09:05 in São Paulo on the day the November IPCA is released at 09:00 (12:00Z).
const NOW: &str = "2026-12-11T12:05:00Z";
const IPCA_MM: &str = "ibge.sidra.1737.63";
const IPCA_12M: &str = "ibge.sidra.1737.2265";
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
        "sidra:1737:2265",
        sidra(
            "2265",
            &[("202512", "4.83"), ("202610", "4.63"), ("202611", "4.46")],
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

    // 1. First sync: 2 (Selic) + 3 (IGP-M) + 3 (IPCA m/m) + 3 (IPCA 12m) + 2 (Focus) rows
    //    over two observation years (2025, 2026), so exactly two files for the whole job.
    let before = macro_files(&t);
    let (rows, paths) = run(&t, "macro_series", false).await;
    assert_eq!(rows, 13);
    assert_eq!(paths.len(), 2, "{paths:?}");
    let written: BTreeSet<_> = macro_files(&t).difference(&before).cloned().collect();
    assert_eq!(written.len(), 2);
    assert!(paths.iter().all(|p| p.starts_with("macro_pit_vintages/")));
    for series in [SELIC, IGPM, IPCA_MM, IPCA_12M, FOCUS_IPCA_2027] {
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

    // Refusals: US needs an unlocked vault and a stored FRED key (zero transport calls).
    let us_locked = macro_sync(&t, "macro_series", "US", false)
        .await
        .unwrap_err();
    assert_eq!(us_locked.code, "VAULT_LOCKED");
    t.unlock().await;
    let us_missing = macro_sync(&t, "macro_series", "US", false)
        .await
        .unwrap_err();
    assert_eq!(us_missing.code, "MISSING_CREDENTIAL");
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

// --------------------------------------------------------------------- US FRED/ALFRED

/// Routes FRED/ALFRED requests (`series/vintagedates`, `series/observations`,
/// `release/dates`) to synthetic payloads and records every query (without printing keys).
#[derive(Default)]
struct FredDouble {
    vintages: Mutex<HashMap<String, Vec<String>>>,
    observations: Mutex<HashMap<String, Vec<Value>>>,
    release_dates: Mutex<HashMap<u32, Vec<String>>>,
    fail_status: Mutex<Option<u16>>,
    seen_paths: Mutex<Vec<(String, Option<String>)>>,
    seen_vintage_queries: Mutex<Vec<(String, Option<String>)>>,
    seen_keys: Mutex<Vec<String>>,
}

impl FredDouble {
    fn set_series(&self, fred_id: &str, vds: &[&str], obs: Vec<Value>) {
        self.vintages.lock().unwrap().insert(
            fred_id.to_owned(),
            vds.iter().map(|s| (*s).to_owned()).collect(),
        );
        self.observations
            .lock()
            .unwrap()
            .insert(fred_id.to_owned(), obs);
    }

    fn set_release_dates(&self, release_id: u32, dates: &[&str]) {
        self.release_dates
            .lock()
            .unwrap()
            .insert(release_id, dates.iter().map(|s| (*s).to_owned()).collect());
    }

    fn requests(&self) -> usize {
        self.seen_paths.lock().unwrap().len()
    }
}

impl HttpTransport for FredDouble {
    fn execute<'a>(&'a self, req: &'a GatewayRequest) -> Fut<'a> {
        Box::pin(async move {
            let url = req.resolved_url();
            let query: HashMap<String, String> = url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            if let Some(k) = query.get("api_key") {
                self.seen_keys.lock().unwrap().push(k.clone());
            }
            self.seen_paths
                .lock()
                .unwrap()
                .push((url.path().to_owned(), query.get("realtime_start").cloned()));
            if url.path() == "/fred/series/vintagedates" {
                self.seen_vintage_queries.lock().unwrap().push((
                    query.get("series_id").cloned().unwrap_or_default(),
                    query.get("realtime_start").cloned(),
                ));
            }
            if let Some(status) = *self.fail_status.lock().unwrap() {
                return Ok(RawResponse {
                    status,
                    retry_after: None,
                    body: br#"{"error_code":400,"error_message":"bad request"}"#.to_vec(),
                });
            }
            let body = match url.path() {
                "/fred/series/vintagedates" => {
                    let sid = query.get("series_id").map(String::as_str).unwrap_or("");
                    let rt_start = query
                        .get("realtime_start")
                        .map(String::as_str)
                        .unwrap_or("");
                    let rt_end = query.get("realtime_end").map(String::as_str).unwrap_or("");
                    let list: Vec<String> = self
                        .vintages
                        .lock()
                        .unwrap()
                        .get(sid)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|d| d.as_str() >= rt_start && d.as_str() <= rt_end)
                        .collect();
                    json!({
                        "count": list.len(),
                        "offset": 0,
                        "limit": 10000,
                        "vintage_dates": list,
                    })
                }
                "/fred/series/observations" => {
                    let sid = query.get("series_id").map(String::as_str).unwrap_or("");
                    let rt_start = query
                        .get("realtime_start")
                        .map(String::as_str)
                        .unwrap_or("");
                    let rt_end = query.get("realtime_end").map(String::as_str).unwrap_or("");
                    // Simulate ALFRED clipping each run to [rt_start, rt_end].
                    let obs: Vec<Value> = self
                        .observations
                        .lock()
                        .unwrap()
                        .get(sid)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|mut row| {
                            let s = row["realtime_start"].as_str()?.to_owned();
                            let e = row["realtime_end"].as_str()?.to_owned();
                            if e.as_str() < rt_start || s.as_str() > rt_end {
                                return None;
                            }
                            let clipped_s = if s.as_str() < rt_start { rt_start } else { &s };
                            let clipped_e = if e.as_str() > rt_end { rt_end } else { &e };
                            row["realtime_start"] = json!(clipped_s);
                            row["realtime_end"] = json!(clipped_e);
                            Some(row)
                        })
                        .collect();
                    json!({
                        "count": obs.len(),
                        "offset": 0,
                        "limit": 100000,
                        "observations": obs,
                    })
                }
                "/fred/release/dates" => {
                    let rid: u32 = query
                        .get("release_id")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    let list: Vec<Value> = self
                        .release_dates
                        .lock()
                        .unwrap()
                        .get(&rid)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|d| json!({"release_id": rid, "date": d}))
                        .collect();
                    json!({
                        "count": list.len(),
                        "offset": 0,
                        "limit": 10000,
                        "release_dates": list,
                    })
                }
                _ => json!({}),
            };
            Ok(RawResponse::ok(serde_json::to_vec(&body).unwrap()))
        })
    }
}

fn fred_obs(obs_date: &str, value: &str, rt_start: &str, rt_end: &str) -> Value {
    json!({
        "date": obs_date,
        "value": value,
        "realtime_start": rt_start,
        "realtime_end": rt_end,
    })
}

async fn run_us(t: &TestHost, dataset: &str, force: bool) -> (u64, Vec<String>) {
    let mut events = t.handle.events();
    let resp = macro_sync(t, dataset, "US", force).await.unwrap();
    assert_eq!(state(&resp), "accepted", "{resp}");
    match wait_job(&mut events, &job_id(&resp)).await {
        HostEvent::DataReady {
            row_count,
            partition_paths,
            dataset: ds,
            provider_id,
            ..
        } => {
            assert_eq!(ds, dataset);
            assert_eq!(provider_id, "fred_alfred");
            (row_count, partition_paths)
        }
        other => panic!("US macro job failed: {other:?}"),
    }
}

/// Brief PR4 test: missing key gives `MISSING_CREDENTIAL` and locked vault gives
/// `VAULT_LOCKED`, both with zero transport calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn us_missing_key_and_locked_vault_make_zero_transport_calls() {
    let double = Arc::new(FredDouble::default());
    let t = Setup::new(NOW)
        .transport(Arc::clone(&double) as Arc<dyn HttpTransport>)
        .boot()
        .await;

    for dataset in ["macro_series", "econ_calendar"] {
        let err = macro_sync(&t, dataset, "US", false).await.unwrap_err();
        assert_eq!(err.code, "VAULT_LOCKED");
    }
    assert_eq!(double.requests(), 0);

    t.unlock().await;
    for dataset in ["macro_series", "econ_calendar"] {
        let err = macro_sync(&t, dataset, "US", false).await.unwrap_err();
        assert_eq!(err.code, "MISSING_CREDENTIAL");
    }
    assert_eq!(double.requests(), 0);

    // A whitespace-only key is also refused as MISSING_CREDENTIAL.
    t.put_key("fred_alfred", "   ").await;
    let err = macro_sync(&t, "macro_series", "US", false)
        .await
        .unwrap_err();
    assert_eq!(err.code, "MISSING_CREDENTIAL");
    assert_eq!(double.requests(), 0);
}

/// Brief PR4 tests:
/// - ALFRED vintages persist with Chicago next-day `known_at` and `-off-` basis;
/// - a run stamped with today's Chicago date is dropped (no look-ahead);
/// - an as-of query before a revision returns the first print and never reveals the
///   revision's existence (`realtime_end` is NULL, vintages returns 1 row);
/// - a repeat incremental sync with clipped `realtime_start` and same value writes 0 rows;
/// - a real revision writes exactly 1 row, and earlier as-of still returns the first print.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn us_macro_series_vintages_pit_no_lookahead_and_incremental_fold() {
    let double = Arc::new(FredDouble::default());
    // NOW = 2026-12-11T12:05:00Z (06:05 CST in Chicago on 2026-12-11).
    // 2026-09-01 CPI has first print on 2026-10-15 (320.0) and revision on 2026-11-13 (320.5).
    // 2026-11-01 CPI has a run stamped today (2026-12-11) -> known_at 2026-12-12T06:00Z > NOW -> dropped!
    double.set_series(
        "CPIAUCSL",
        &["2026-10-15", "2026-11-13", "2026-12-11"],
        vec![
            fred_obs("2026-09-01", "320.0", "2026-10-15", "2026-11-12"),
            fred_obs("2026-09-01", "320.5", "2026-11-13", "9999-12-31"),
            fred_obs("2026-11-01", "322.0", "2026-12-11", "9999-12-31"),
        ],
    );
    double.set_series(
        "UNRATE",
        &["2026-11-06"],
        vec![fred_obs("2025-12-01", "4.1", "2026-11-06", "9999-12-31")],
    );

    let t = Setup::new(NOW)
        .transport(Arc::clone(&double) as Arc<dyn HttpTransport>)
        .boot()
        .await;
    t.unlock_with_key("fred_alfred").await;

    // 1. First sync: 2 CPI vintages (2026) + 1 UNRATE (2025) = 3 rows across 2 year files.
    let (rows, paths) = run_us(&t, "macro_series", false).await;
    assert_eq!(rows, 3);
    assert_eq!(paths.len(), 2, "{paths:?}");

    let cpi_all = vintages(&t, "fred.CPIAUCSL").await;
    assert_eq!(cpi_all.len(), 2, "today's run must be dropped: {cpi_all:?}");
    assert_eq!(cpi_all[0].0, "2026-09-01");
    assert_eq!(cpi_all[0].1, 320.0);
    assert_eq!(cpi_all[0].2, ts("2026-10-16T05:00:00Z"));
    assert!(cpi_all[0].3.starts_with("fred-CPIAUCSL-off-"));
    assert_eq!(cpi_all[1].1, 320.5);
    assert_eq!(cpi_all[1].2, ts("2026-11-14T06:00:00Z"));
    assert!(cpi_all[1].3.starts_with("fred-CPIAUCSL-off-"));

    // No look-ahead: as-of before the 2026-11-13 revision (known 2026-11-14T06:00Z)
    // returns ONLY the first print (320.0) with NULL realtime_end and 1 vintage row.
    {
        let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
        let pit_before = store
            .query_macro_pit_arrow(&sentinel_core::PointInTimeQuery {
                series_id: SeriesId::new("fred.CPIAUCSL").unwrap(),
                as_of_date: ts("2026-11-14T05:59:59Z"),
                start_observation: None,
                end_observation: None,
                include_preliminary: true,
            })
            .await
            .unwrap();
        let pb = pit_before.record_batch();
        assert_eq!(pb.num_rows(), 1);
        assert_eq!(
            pb.column_by_name("value")
                .unwrap()
                .as_any()
                .downcast_ref::<Float64Array>()
                .unwrap()
                .value(0),
            320.0
        );
        assert!(
            pb.column_by_name("realtime_end").unwrap().is_null(0),
            "realtime_end must not reveal that a later revision exists"
        );
        let vint_before = store
            .query_macro_vintages_arrow(
                &SeriesId::new("fred.CPIAUCSL").unwrap(),
                None,
                None,
                ts("2026-11-14T05:59:59Z"),
            )
            .await
            .unwrap();
        assert_eq!(vint_before.record_batch().num_rows(), 1);
    }

    // 2. Repeat sync on unchanged data (even with ALFRED clipping realtime_start to the
    //    last stored vintage date): writes 0 rows and 0 new files.
    t.clock.set(ts("2026-12-11T13:00:00Z"));
    let files_before = macro_files(&t);
    let (rows, paths) = run_us(&t, "macro_series", true).await;
    assert_eq!((rows, paths.len()), (0, 0));
    assert_eq!(macro_files(&t), files_before);

    // 3. Next day (2026-12-12T12:00Z): a real revision on 2026-12-11 (320.5 -> 320.8)
    //    becomes knowable (2026-12-12T06:00Z <= 2026-12-12T12:00Z).
    double.set_series(
        "CPIAUCSL",
        &["2026-10-15", "2026-11-13", "2026-12-11"],
        vec![
            fred_obs("2026-09-01", "320.0", "2026-10-15", "2026-11-12"),
            fred_obs("2026-09-01", "320.5", "2026-11-13", "2026-12-10"),
            fred_obs("2026-09-01", "320.8", "2026-12-11", "9999-12-31"),
        ],
    );
    t.clock.set(ts("2026-12-12T12:00:00Z"));
    let (rows, paths) = run_us(&t, "macro_series", true).await;
    assert_eq!((rows, paths.len()), (1, 1));
    let cpi_after = vintages(&t, "fred.CPIAUCSL").await;
    assert_eq!(cpi_after.len(), 3);
    assert_eq!(cpi_after[2].1, 320.8);
    assert_eq!(cpi_after[2].2, ts("2026-12-12T06:00:00Z"));

    // Earlier as-of still returns the first print (320.0) and second print (320.5).
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    for (as_of, want) in [
        ("2026-11-01T00:00:00Z", 320.0),
        ("2026-12-12T05:59:59Z", 320.5),
        ("2026-12-12T06:00:00Z", 320.8),
    ] {
        let batch = store
            .query_macro_pit_arrow(&sentinel_core::PointInTimeQuery {
                series_id: SeriesId::new("fred.CPIAUCSL").unwrap(),
                as_of_date: ts(as_of),
                start_observation: None,
                end_observation: None,
                include_preliminary: true,
            })
            .await
            .unwrap();
        let val = batch
            .record_batch()
            .column_by_name("value")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap()
            .value(0);
        assert_eq!(val, want, "as_of {as_of}");
    }
}

/// Review Finding 2 (Rule D3): a mid-write failure after writing an older year file
/// (carrying a recent comprehensive-revision `known_at`) must NOT advance the incremental
/// `since` watermark. Rerun recovers every vintage of the unwritten year partitions with
/// their true ALFRED `known_at`, both on a first sync and on a later incremental sync.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn us_macro_series_partial_write_failure_recovers_all_vintages() {
    let double = Arc::new(FredDouble::default());
    // Year 2020 has a comprehensive revision on 2026-09-25; year 2025 has four vintages
    // (advance, second, third, and the same 2026-09-25 annual revision).
    double.set_series(
        "GDPC1",
        &[
            "2020-04-29",
            "2025-04-30",
            "2025-05-29",
            "2025-06-26",
            "2026-09-25",
        ],
        vec![
            fred_obs("2020-01-01", "21000.0", "2020-04-29", "2026-09-24"),
            fred_obs("2020-01-01", "21150.0", "2026-09-25", "9999-12-31"),
            fred_obs("2025-01-01", "23500.0", "2025-04-30", "2025-05-28"),
            fred_obs("2025-01-01", "23520.0", "2025-05-29", "2025-06-25"),
            fred_obs("2025-01-01", "23540.0", "2025-06-26", "2026-09-24"),
            fred_obs("2025-01-01", "23600.0", "2026-09-25", "9999-12-31"),
        ],
    );

    let t = Setup::new(NOW)
        .transport(Arc::clone(&double) as Arc<dyn HttpTransport>)
        .boot()
        .await;
    t.unlock_with_key("fred_alfred").await;

    // Block creation of the `year=2025` partition directory with a regular file so year 2020
    // writes cleanly and year 2025 fails mid-way with `STORAGE`.
    let macro_root = t.handle.parquet_root().join("macro_pit_vintages");
    let blocker_2025 = parquet_partition_path(&macro_root, AssetClass::Mac, "UNKNOWN", 2025);
    std::fs::create_dir_all(blocker_2025.parent().unwrap()).unwrap();
    std::fs::write(&blocker_2025, b"block-year-2025").unwrap();

    // 1. First sync writes year 2020 (carrying known_at 2026-09-26T05:00Z), then fails on 2025.
    {
        let mut events = t.handle.events();
        let resp = macro_sync(&t, "macro_series", "US", false).await.unwrap();
        assert_eq!(state(&resp), "accepted", "{resp}");
        match wait_job(&mut events, &job_id(&resp)).await {
            HostEvent::JobFailed { code, .. } => assert_eq!(code, "STORAGE"),
            other => panic!("expected JobFailed(STORAGE), got {other:?}"),
        }
    }
    let partial = vintages(&t, "fred.GDPC1").await;
    assert_eq!(partial.len(), 2, "only year 2020 should exist: {partial:?}");
    assert!(partial.iter().all(|r| r.0 == "2020-01-01"));

    // Remove the blocker and clear recorded queries before rerunning.
    std::fs::remove_file(&blocker_2025).unwrap();
    double.seen_vintage_queries.lock().unwrap().clear();

    // 2. Rerun must NOT jump `since` to 2026-09-25: it refetches full history (1776-07-04),
    //    writes all 4 vintages of 2025-01-01 (0 duplicates for 2020-01-01), and persists
    //    the completed watermark only after all writes finish.
    let (rows, paths) = run_us(&t, "macro_series", false).await;
    assert_eq!((rows, paths.len()), (4, 1));
    let gdpc1_starts: Vec<Option<String>> = double
        .seen_vintage_queries
        .lock()
        .unwrap()
        .iter()
        .filter(|(sid, _)| sid == "GDPC1")
        .map(|(_, s)| s.clone())
        .collect();
    assert_eq!(
        gdpc1_starts,
        vec![Some("1776-07-04".to_owned())],
        "rerun after partial first sync must refetch full history"
    );

    let recovered = vintages(&t, "fred.GDPC1").await;
    let y2020: Vec<_> = recovered.iter().filter(|r| r.0 == "2020-01-01").collect();
    let y2025: Vec<_> = recovered.iter().filter(|r| r.0 == "2025-01-01").collect();
    assert_eq!(y2020.len(), 2, "2020 must not be duplicated: {y2020:?}");
    assert_eq!(
        y2025.len(),
        4,
        "all 4 vintages of 2025 must exist: {y2025:?}"
    );
    assert_eq!(
        y2025
            .iter()
            .map(|r| (r.1, r.2))
            .collect::<Vec<(f64, Timestamp)>>(),
        vec![
            (23500.0, ts("2025-05-01T05:00:00Z")),
            (23520.0, ts("2025-05-30T05:00:00Z")),
            (23540.0, ts("2025-06-27T05:00:00Z")),
            (23600.0, ts("2026-09-26T05:00:00Z")),
        ]
    );

    // PIT as-of queries before each revision return the exact earlier vintage.
    let pit_value = |obs_date: Date, as_of: &'static str| {
        let dir = t.dir.path().to_path_buf();
        async move {
            let store = AnalyticalStore::open(&storage(&dir)).await.unwrap();
            let batch = store
                .query_macro_pit_arrow(&sentinel_core::PointInTimeQuery {
                    series_id: SeriesId::new("fred.GDPC1").unwrap(),
                    as_of_date: ts(as_of),
                    start_observation: Some(obs_date),
                    end_observation: Some(obs_date),
                    include_preliminary: true,
                })
                .await
                .unwrap();
            let pb = batch.record_batch();
            assert_eq!(pb.num_rows(), 1, "expected 1 PIT row at {as_of}");
            pb.column_by_name("value")
                .unwrap()
                .as_any()
                .downcast_ref::<Float64Array>()
                .unwrap()
                .value(0)
        }
    };
    let d2025 = Date::constant(2025, 1, 1);
    assert_eq!(pit_value(d2025, "2025-05-15T00:00:00Z").await, 23500.0);
    assert_eq!(pit_value(d2025, "2025-06-15T00:00:00Z").await, 23520.0);
    assert_eq!(pit_value(d2025, "2026-09-01T00:00:00Z").await, 23540.0);
    assert_eq!(pit_value(d2025, "2026-10-01T00:00:00Z").await, 23600.0);

    // 3. Incremental-sync mid-way failure: now that the completed watermark is 2026-09-25,
    //    add a 2026-10-29 advance print for 2026-07-01 and a 2026-11-25 revision touching
    //    both 2020-01-01 and 2026-07-01. Block year=2026 so year=2020 writes (carrying
    //    known_at 2026-11-26T06:00Z) and year=2026 fails.
    double.set_series(
        "GDPC1",
        &[
            "2020-04-29",
            "2025-04-30",
            "2025-05-29",
            "2025-06-26",
            "2026-09-25",
            "2026-10-29",
            "2026-11-25",
        ],
        vec![
            fred_obs("2020-01-01", "21000.0", "2020-04-29", "2026-09-24"),
            fred_obs("2020-01-01", "21150.0", "2026-09-25", "2026-11-24"),
            fred_obs("2020-01-01", "21160.0", "2026-11-25", "9999-12-31"),
            fred_obs("2025-01-01", "23500.0", "2025-04-30", "2025-05-28"),
            fred_obs("2025-01-01", "23520.0", "2025-05-29", "2025-06-25"),
            fred_obs("2025-01-01", "23540.0", "2025-06-26", "2026-09-24"),
            fred_obs("2025-01-01", "23600.0", "2026-09-25", "9999-12-31"),
            fred_obs("2026-07-01", "24100.0", "2026-10-29", "2026-11-24"),
            fred_obs("2026-07-01", "24150.0", "2026-11-25", "9999-12-31"),
        ],
    );
    let blocker_2026 = parquet_partition_path(&macro_root, AssetClass::Mac, "UNKNOWN", 2026);
    std::fs::write(&blocker_2026, b"block-year-2026").unwrap();
    double.seen_vintage_queries.lock().unwrap().clear();

    {
        let mut events = t.handle.events();
        let resp = macro_sync(&t, "macro_series", "US", true).await.unwrap();
        assert_eq!(state(&resp), "accepted", "{resp}");
        match wait_job(&mut events, &job_id(&resp)).await {
            HostEvent::JobFailed { code, .. } => assert_eq!(code, "STORAGE"),
            other => panic!("expected JobFailed(STORAGE), got {other:?}"),
        }
    }

    // Remove the 2026 blocker and rerun: `since` must still be 2026-09-25 (not 2026-11-25),
    // recovering both 2026-10-29 and 2026-11-25 vintages for 2026-07-01.
    std::fs::remove_file(&blocker_2026).unwrap();
    double.seen_vintage_queries.lock().unwrap().clear();

    let (rows, paths) = run_us(&t, "macro_series", true).await;
    assert_eq!((rows, paths.len()), (2, 1));
    let gdpc1_inc_starts: Vec<Option<String>> = double
        .seen_vintage_queries
        .lock()
        .unwrap()
        .iter()
        .filter(|(sid, _)| sid == "GDPC1")
        .map(|(_, s)| s.clone())
        .collect();
    assert_eq!(
        gdpc1_inc_starts,
        vec![Some("2026-09-25".to_owned())],
        "rerun after partial incremental sync must keep the last completed watermark"
    );

    let d2026 = Date::constant(2026, 7, 1);
    assert_eq!(pit_value(d2026, "2026-11-15T00:00:00Z").await, 24100.0);
    assert_eq!(pit_value(d2026, "2026-12-01T00:00:00Z").await, 24150.0);
}

/// Brief PR4 test: US economic calendar maps FRED `release/dates` to `DateOnly` in
/// `America/New_York` and writes nothing on an unchanged repeat sync.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn us_econ_calendar_maps_new_york_date_only_and_dedups_repeat_sync() {
    let double = Arc::new(FredDouble::default());
    double.set_release_dates(10, &["2027-01-13"]);
    double.set_release_dates(50, &["2027-01-08"]);
    let t = Setup::new(NOW)
        .transport(Arc::clone(&double) as Arc<dyn HttpTransport>)
        .boot()
        .await;
    t.unlock_with_key("fred_alfred").await;

    let (rows, paths) = run_us(&t, "econ_calendar", false).await;
    assert_eq!((rows, paths.len()), (2, 1));
    assert!(paths[0].starts_with("econ_calendar/provider=fred_alfred/"));

    // Repeat sync on unchanged dates writes 0 rows and 0 files.
    let files = t.parquet_files();
    t.clock.set(ts("2026-12-12T12:00:00Z"));
    let (rows, paths) = run_us(&t, "econ_calendar", true).await;
    assert_eq!((rows, paths.len()), (0, 0));
    assert_eq!(t.parquet_files(), files);

    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let batch = store
        .query_econ_calendar_arrow(
            ts("2027-01-01T00:00:00Z"),
            ts("2027-02-01T00:00:00Z"),
            &[CalendarRegion::Us],
            ts("2026-12-12T12:00:00Z"),
        )
        .await
        .unwrap();
    let b = batch.record_batch();
    assert_eq!(b.num_rows(), 2);
    let precision = b
        .column_by_name("precision")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let tz = b
        .column_by_name("tz")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    for i in 0..b.num_rows() {
        assert_eq!(precision.value(i), "day");
        assert_eq!(tz.value(i), "America/New_York");
    }
}

/// Brief PR4 test (Rule S5): the FRED API key from the vault reaches the wire, and never
/// appears in logs, host events, error replies or persisted files on disk.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn us_fred_key_never_leaks_to_logs_events_or_disk() {
    const FRED_CANARY: &str = "FRED-SECRET-CANARY-904218";
    let logs = Arc::new(Mutex::new(Vec::new()));
    let _guard = tracing::subscriber::set_default(sentinel_host::logging::subscriber(
        sentinel_host::logging::LogSink::Buffer(Arc::clone(&logs)),
        sentinel_host::logging::LogLevel::Debug,
    ));

    let double = Arc::new(FredDouble::default());
    double.set_release_dates(10, &["2027-01-13"]);
    let t = Setup::new(NOW)
        .transport(Arc::clone(&double) as Arc<dyn HttpTransport>)
        .boot()
        .await;
    t.unlock().await;
    t.put_key("fred_alfred", FRED_CANARY).await;

    let mut events = t.handle.events();
    let mut frames = Vec::new();

    // 1. Success path.
    let resp = macro_sync(&t, "econ_calendar", "US", false).await.unwrap();
    frames.push(resp.to_string());
    let id = job_id(&resp);
    let ev = wait_job(&mut events, &id).await;
    frames.push(serde_json::to_string(&ev).unwrap());
    assert!(matches!(ev, HostEvent::DataReady { .. }));

    // 2. Upstream error path (HTTP 400).
    *double.fail_status.lock().unwrap() = Some(400);
    let resp = macro_sync(&t, "macro_series", "US", true).await.unwrap();
    frames.push(resp.to_string());
    let id = job_id(&resp);
    let ev = wait_job(&mut events, &id).await;
    frames.push(serde_json::to_string(&ev).unwrap());
    assert!(matches!(ev, HostEvent::JobFailed { .. }));

    // Key reached the transport, never logs or events or disk files.
    assert!(double
        .seen_keys
        .lock()
        .unwrap()
        .iter()
        .any(|k| k == FRED_CANARY));
    for frame in &frames {
        assert!(!frame.contains(FRED_CANARY), "key leaked in frame: {frame}");
    }
    let log_text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
    assert!(
        !log_text.contains(FRED_CANARY),
        "key leaked in logs: {log_text}"
    );
    assert!(
        !log_text.contains("api_key="),
        "query param leaked in logs: {log_text}"
    );
    fn scan(dir: &std::path::Path, needle: &[u8], hits: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let p = entry.path();
            if p.is_dir() {
                scan(&p, needle, hits);
            } else if let Ok(bytes) = std::fs::read(&p) {
                if bytes.windows(needle.len()).any(|w| w == needle) {
                    hits.push(p.display().to_string());
                }
            }
        }
    }
    let mut hits = Vec::new();
    scan(
        &t.dir.path().join("data"),
        FRED_CANARY.as_bytes(),
        &mut hits,
    );
    assert!(hits.is_empty(), "key leaked on disk: {hits:?}");
}

/// Live end-to-end verification against `api.stlouisfed.org` over the real host, real
/// vault and real `ReqwestTransport` inside an ephemeral `TempDir` (deleted on exit).
/// Ignored by default; run only when `SENTINEL_LIVE_FRED_KEY_FILE` points to a local
/// BYOK key file. Never prints or logs the key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "live FRED/ALFRED check; set SENTINEL_LIVE_FRED_KEY_FILE"]
async fn live_us_fred_sync_pit_and_calendar() {
    let key_path = std::env::var("SENTINEL_LIVE_FRED_KEY_FILE")
        .expect("SENTINEL_LIVE_FRED_KEY_FILE must be set");
    let raw_key = std::fs::read_to_string(&key_path).expect("failed to read FRED key file");
    let trimmed = raw_key.trim().to_owned();
    assert!(!trimmed.is_empty(), "FRED key file is empty");

    let dir = tempfile::tempdir().unwrap();
    let host = sentinel_host::HostRuntimeBuilder::new(
        storage(dir.path()),
        sentinel_host::config::HostConfig::default(),
    )
    .build()
    .await
    .unwrap();
    let handle = host.handle();

    // Unlock ephemeral vault and store key (never printed or logged).
    let unlock = secret_payload(&sentinel_core::shp1::BinarySecretReq::UnlockPassphrase {
        passphrase: "ephemeral-live-check-pass",
    });
    handle
        .call_secret(ClientRole::Desktop, &unlock)
        .await
        .unwrap();
    let put = secret_payload(&sentinel_core::shp1::BinarySecretReq::PutSecret {
        provider_id: "fred_alfred",
        key_name: "api_key",
        secret: trimmed.as_bytes(),
    });
    handle.call_secret(ClientRole::Desktop, &put).await.unwrap();
    drop(trimmed);
    drop(raw_key);

    let trigger = |dataset: &'static str, force: bool| {
        let handle = handle.clone();
        async move {
            let mut events = handle.events();
            let resp = handle
                .call(
                    ClientRole::Desktop,
                    "provider.trigger_macro_sync",
                    json!({"dataset": dataset, "region": "US", "force": force}),
                )
                .await
                .unwrap();
            assert_eq!(state(&resp), "accepted", "{resp}");
            let id = job_id(&resp);
            loop {
                match events.recv().await.unwrap() {
                    HostEvent::DataReady {
                        job_id,
                        row_count,
                        partition_paths,
                        ..
                    } if job_id == id => return (row_count, partition_paths),
                    HostEvent::JobFailed { job_id, code, .. } if job_id == id => {
                        panic!("live {dataset} job failed: {code}");
                    }
                    _ => {}
                }
            }
        }
    };

    let t0 = std::time::Instant::now();
    let (series_rows, series_files) = trigger("macro_series", false).await;
    let series_ms = t0.elapsed().as_millis();
    assert!(
        series_rows > 1_000,
        "expected full US history, got {series_rows} rows across {} files in {series_ms}ms",
        series_files.len()
    );
    assert!(!series_files.is_empty());

    // Repeat sync on unchanged data must write 0 rows and 0 files.
    let (repeat_rows, repeat_files) = trigger("macro_series", true).await;
    assert_eq!((repeat_rows, repeat_files.len()), (0, 0));

    let t1 = std::time::Instant::now();
    let (cal_rows, cal_files) = trigger("econ_calendar", false).await;
    let cal_ms = t1.elapsed().as_millis();
    assert!(
        cal_rows > 0 && !cal_files.is_empty(),
        "expected US calendar rows (got {cal_rows} in {cal_ms}ms)"
    );
    let (cal_repeat, _) = trigger("econ_calendar", true).await;
    assert_eq!(cal_repeat, 0);

    let now = Timestamp::now();
    let store = AnalyticalStore::open(&storage(dir.path())).await.unwrap();
    let us_ids: Vec<SeriesId> =
        sentinel_core::macro_catalog::catalog_for(sentinel_core::macro_catalog::MacroRegion::Us)
            .map(|r| r.id().unwrap())
            .collect();
    let mon = store.query_macro_monitor_arrow(&us_ids, now).await.unwrap();
    let mb = mon.record_batch();
    let sids = mb
        .column_by_name("series_id")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let ranks = mb
        .column_by_name("rank")
        .unwrap()
        .as_any()
        .downcast_ref::<arrow_array::Int32Array>()
        .unwrap();
    let dates = mb
        .column_by_name("observation_date")
        .unwrap()
        .as_any()
        .downcast_ref::<Date32Array>()
        .unwrap();
    let vals = mb
        .column_by_name("value")
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap();
    let known = mb
        .column_by_name("known_at")
        .unwrap()
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    let revs = mb
        .column_by_name("revisions")
        .unwrap()
        .as_any()
        .downcast_ref::<arrow_array::Int32Array>()
        .unwrap();
    let vids = mb
        .column_by_name("vintage_id")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let mut monitor_seen = 0usize;
    for i in 0..mb.num_rows() {
        if ranks.value(i) != 1 {
            continue;
        }
        let obs_date = Date::constant(1970, 1, 1)
            .checked_add(i64::from(dates.value(i)).days())
            .unwrap();
        let known_ts = Timestamp::from_nanosecond(i128::from(known.value(i))).unwrap();
        assert!(known_ts <= now, "{} known_at in future", sids.value(i));
        assert!(
            vids.value(i).contains("-off-"),
            "{} missing -off- basis: {}",
            sids.value(i),
            vids.value(i)
        );
        assert!(vals.value(i).is_finite() && obs_date.year() >= 2020 && revs.value(i) >= 0);
        monitor_seen += 1;
    }
    assert_eq!(monitor_seen, 8, "every US catalog series must be present");

    // Prove PIT as-of before a real revision returns the earlier vintage value.
    let mut proved_pit = false;
    for target in ["fred.GDPC1", "fred.CPIAUCSL", "fred.PAYEMS", "fred.UNRATE"] {
        let sid = SeriesId::new(target).unwrap();
        let vb = store
            .query_macro_vintages_arrow(&sid, Some(Date::constant(2024, 1, 1)), None, now)
            .await
            .unwrap();
        let b = vb.record_batch();
        let d_col = b
            .column_by_name("observation_date")
            .unwrap()
            .as_any()
            .downcast_ref::<Date32Array>()
            .unwrap();
        let v_col = b
            .column_by_name("value")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        let k_col = b
            .column_by_name("known_at")
            .unwrap()
            .as_any()
            .downcast_ref::<TimestampNanosecondArray>()
            .unwrap();
        let mut by_obs: std::collections::BTreeMap<Date, Vec<(Timestamp, f64)>> =
            std::collections::BTreeMap::new();
        for i in 0..b.num_rows() {
            let day = Date::constant(1970, 1, 1)
                .checked_add(i64::from(d_col.value(i)).days())
                .unwrap();
            let kt = Timestamp::from_nanosecond(i128::from(k_col.value(i))).unwrap();
            by_obs.entry(day).or_default().push((kt, v_col.value(i)));
        }
        if let Some((&obs_day, list)) = by_obs.iter().rev().find(|(_, l)| l.len() >= 2) {
            let mut list = list.clone();
            list.sort_by_key(|(k, _)| *k);
            let prev = list[list.len() - 2];
            let latest = list[list.len() - 1];
            let before_rev = latest.0.checked_sub(1.second()).unwrap();
            let pit_before = store
                .query_macro_pit_arrow(&sentinel_core::PointInTimeQuery {
                    series_id: sid.clone(),
                    as_of_date: before_rev,
                    start_observation: Some(obs_day),
                    end_observation: Some(obs_day),
                    include_preliminary: true,
                })
                .await
                .unwrap();
            let pb = pit_before.record_batch();
            assert_eq!(pb.num_rows(), 1);
            let got_before = pb
                .column_by_name("value")
                .unwrap()
                .as_any()
                .downcast_ref::<Float64Array>()
                .unwrap()
                .value(0);
            assert_eq!(got_before, prev.1);
            assert!(pb.column_by_name("realtime_end").unwrap().is_null(0));

            let pit_after = store
                .query_macro_pit_arrow(&sentinel_core::PointInTimeQuery {
                    series_id: sid.clone(),
                    as_of_date: latest.0,
                    start_observation: Some(obs_day),
                    end_observation: Some(obs_day),
                    include_preliminary: true,
                })
                .await
                .unwrap();
            let got_after = pit_after
                .record_batch()
                .column_by_name("value")
                .unwrap()
                .as_any()
                .downcast_ref::<Float64Array>()
                .unwrap()
                .value(0);
            assert_eq!(got_after, latest.1);
            assert_ne!(got_before, got_after);
            proved_pit = true;
        }
    }
    assert!(proved_pit, "expected at least one revised US observation");

    // Verify US calendar window has rows.
    let from = now
        .checked_sub(jiff::SignedDuration::from_hours(14 * 24))
        .unwrap();
    let to = now
        .checked_add(jiff::SignedDuration::from_hours(30 * 24))
        .unwrap();
    let cal = store
        .query_econ_calendar_arrow(from, to, &[CalendarRegion::Us], now)
        .await
        .unwrap();
    assert!(cal.record_batch().num_rows() > 0);

    host.teardown().await;
}

/// Integration test for `MECO` (`ECO BR`): host syncs BR series, then monitor, vintages
/// and Focus trajectory reads obey `known_at <= as_of` across revisions with no look-ahead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cmd_meco_br_monitor_as_of_revisions_and_focus_round_trip() {
    let double = Arc::new(BrDouble::default());
    base_payloads(&double);
    let t = boot(NOW, &double).await;
    let (rows, _) = run(&t, "macro_series", false).await;
    assert_eq!(rows, 13);

    // Revise November IGP-M two hours later (0.27 -> 0.28).
    double.set(
        "sgs:189",
        sgs(&[
            ("01/10/2026", "0.20"),
            ("01/11/2026", "0.28"),
            ("01/12/2026", "0.30"),
        ]),
    );
    t.clock.set(ts("2026-12-11T14:00:00Z"));
    let (rev_rows, _) = run(&t, "macro_series", true).await;
    assert_eq!(rev_rows, 1);

    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let series: Vec<SeriesId> = [IPCA_MM, IGPM, SELIC]
        .into_iter()
        .map(|id| SeriesId::new(id).unwrap())
        .collect();
    let find = |b: &RecordBatch, id: &str, rank: i32| -> (f64, i32, Timestamp, Timestamp) {
        let sids = b
            .column_by_name("series_id")
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let ranks = b
            .column_by_name("rank")
            .unwrap()
            .as_any()
            .downcast_ref::<Int32Array>()
            .unwrap();
        let vals = b
            .column_by_name("value")
            .unwrap()
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        let revs = b
            .column_by_name("revisions")
            .unwrap()
            .as_any()
            .downcast_ref::<Int32Array>()
            .unwrap();
        let known = b
            .column_by_name("known_at")
            .unwrap()
            .as_any()
            .downcast_ref::<TimestampNanosecondArray>()
            .unwrap();
        let first_known = b
            .column_by_name("first_known_at")
            .unwrap()
            .as_any()
            .downcast_ref::<TimestampNanosecondArray>()
            .unwrap();
        for i in 0..b.num_rows() {
            if sids.value(i) == id && ranks.value(i) == rank {
                return (
                    vals.value(i),
                    revs.value(i),
                    Timestamp::from_nanosecond(i128::from(known.value(i))).unwrap(),
                    Timestamp::from_nanosecond(i128::from(first_known.value(i))).unwrap(),
                );
            }
        }
        panic!("missing ({id}, rank {rank}) in monitor batch");
    };

    // After the revision (14:05Z): IGP-M Nov (rank 2) shows 0.28, revisions = 1, first_known_at preserved.
    let after = store
        .query_macro_monitor_arrow(&series, ts("2026-12-11T14:05:00Z"))
        .await
        .unwrap();
    let (ipca_val, ipca_rev, _, ipca_first) = find(after.record_batch(), IPCA_MM, 1);
    assert_eq!(ipca_val, 0.18);
    assert_eq!(ipca_rev, 0);
    assert_eq!(ipca_first, ts("2026-12-11T12:00:00Z"));
    let (igpm_nov, igpm_rev, igpm_known, igpm_first) = find(after.record_batch(), IGPM, 2);
    assert_eq!(igpm_nov, 0.28);
    assert_eq!(igpm_rev, 1);
    assert_eq!(igpm_known, ts("2026-12-11T14:00:00Z"));
    assert_eq!(igpm_first, ts(NOW));

    // Before the revision (13:00Z): IGP-M Nov is still 0.27 with 0 revisions (D3 no look-ahead).
    let before_rev = store
        .query_macro_monitor_arrow(&series, ts("2026-12-11T13:00:00Z"))
        .await
        .unwrap();
    let (igpm_old, igpm_old_rev, igpm_old_known, _) = find(before_rev.record_batch(), IGPM, 2);
    assert_eq!(igpm_old, 0.27);
    assert_eq!(igpm_old_rev, 0);
    assert_eq!(igpm_old_known, ts(NOW));

    let igpm_id = SeriesId::new(IGPM).unwrap();
    let nov = Date::constant(2026, 11, 1);
    assert_eq!(
        store
            .query_macro_vintages_arrow(&igpm_id, Some(nov), Some(nov), ts("2026-12-11T13:00:00Z"))
            .await
            .unwrap()
            .record_batch()
            .num_rows(),
        1
    );
    assert_eq!(
        store
            .query_macro_vintages_arrow(&igpm_id, Some(nov), Some(nov), ts("2026-12-11T14:05:00Z"))
            .await
            .unwrap()
            .record_batch()
            .num_rows(),
        2
    );

    // At 12:00Z (official IPCA release, 5 min before capture): only IPCA Nov is known.
    let official_only = store
        .query_macro_monitor_arrow(&series, ts("2026-12-11T12:00:00Z"))
        .await
        .unwrap();
    assert_eq!(official_only.record_batch().num_rows(), 1);
    assert_eq!(find(official_only.record_batch(), IPCA_MM, 1).0, 0.18);

    // Before the earliest known_at: nothing is visible.
    let empty = store
        .query_macro_monitor_arrow(&series, ts("2026-12-11T11:59:59Z"))
        .await
        .unwrap();
    assert_eq!(empty.record_batch().num_rows(), 0);

    // Focus trajectory (Expectations tab): both survey dates visible at 12:05Z, none before capture.
    let focus_id = SeriesId::new(FOCUS_IPCA_2027).unwrap();
    let focus_now = store
        .query_macro_pit_arrow(&PointInTimeQuery {
            series_id: focus_id.clone(),
            as_of_date: ts(NOW),
            start_observation: None,
            end_observation: None,
            include_preliminary: true,
        })
        .await
        .unwrap();
    assert_eq!(focus_now.record_batch().num_rows(), 2);
    let focus_before = store
        .query_macro_pit_arrow(&PointInTimeQuery {
            series_id: focus_id,
            as_of_date: ts("2026-12-11T12:04:59Z"),
            start_observation: None,
            end_observation: None,
            include_preliminary: true,
        })
        .await
        .unwrap();
    assert_eq!(focus_before.record_batch().num_rows(), 0);
}

/// Decodes one stored `econ_calendar` row faithfully from the Arrow batch the host wrote
/// (including `scope`, `key_strength`, `kind`, `status`, `change`, `vintage_id`,
/// `snapshot_id`, and `ScheduledFor::DateOnly` / `ZonedWallTime` / `UtcInstant`).
fn decode_stored_calendar_row(b: &RecordBatch, i: usize) -> ReleaseEventVersion {
    let str_col = |name: &str| {
        b.column_by_name(name)
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
    };
    let ts_col = |name: &str| {
        b.column_by_name(name)
            .unwrap()
            .as_any()
            .downcast_ref::<TimestampNanosecondArray>()
            .unwrap()
    };
    let day_col = |name: &str| {
        b.column_by_name(name)
            .unwrap()
            .as_any()
            .downcast_ref::<Date32Array>()
            .unwrap()
    };
    let opt_str = |name: &str| {
        let c = str_col(name);
        (!c.is_null(i)).then(|| c.value(i))
    };
    let instant = |ns: i64| Timestamp::from_nanosecond(i128::from(ns)).unwrap();
    let civil = |days: i32| {
        Date::constant(1970, 1, 1)
            .checked_add(i64::from(days).days())
            .unwrap()
    };

    let scheduled = instant(ts_col("scheduled_utc").value(i));
    let window_ends = ts_col("window_end_utc");
    let offsets = b
        .column_by_name("utc_offset_seconds")
        .unwrap()
        .as_any()
        .downcast_ref::<Int32Array>()
        .unwrap();
    let previous = ts_col("previous_scheduled_utc");
    let precision = str_col("precision").value(i);
    let scheduled_for = match (
        precision,
        opt_str("local_wall"),
        opt_str("tz"),
        (!window_ends.is_null(i)).then(|| window_ends.value(i)),
        (!offsets.is_null(i)).then(|| offsets.value(i)),
    ) {
        ("day", Some(wall), Some(tz), Some(end_ns), _) => ScheduledFor::DateOnly {
            date: wall.parse::<Date>().unwrap(),
            tz: TzName::new(tz).unwrap(),
            window_start: scheduled,
            window_end: instant(end_ns),
        },
        (p, Some(wall), Some(tz), _, Some(offset)) if p != "day" => ScheduledFor::ZonedWallTime {
            local: wall.parse::<DateTime>().unwrap(),
            tz: TzName::new(tz).unwrap(),
            at: scheduled,
            utc_offset_seconds: offset,
            precision: if p == "minute" {
                SchedulePrecision::Minute
            } else {
                SchedulePrecision::Instant
            },
        },
        _ => ScheduledFor::UtcInstant { at: scheduled },
    };

    let ref_starts = day_col("reference_start");
    let ref_ends = day_col("reference_end");
    let reference_period = if ref_starts.is_null(i) || ref_ends.is_null(i) {
        None
    } else {
        Some(ReferencePeriod::new(civil(ref_starts.value(i)), civil(ref_ends.value(i))).unwrap())
    };
    let links_col = b
        .column_by_name("series_links")
        .unwrap()
        .as_any()
        .downcast_ref::<ListArray>()
        .unwrap();
    let row_links = links_col.value(i);
    let row_links = row_links.as_any().downcast_ref::<StringArray>().unwrap();
    let series_links: Vec<SeriesId> = (0..row_links.len())
        .map(|j| SeriesId::new(row_links.value(j)).unwrap())
        .collect();
    let kind = match str_col("kind").value(i) {
        "indicator_release" => ReleaseKind::IndicatorRelease,
        "policy_decision" => ReleaseKind::PolicyDecision,
        "policy_minutes" => ReleaseKind::PolicyMinutes,
        _ => ReleaseKind::Other,
    };
    let status = match str_col("status").value(i) {
        "tentative" => ReleaseStatus::Tentative,
        "cancelled" => ReleaseStatus::Cancelled {
            evidence: CancellationEvidence::CuratedEntry,
        },
        _ => ReleaseStatus::Scheduled,
    };
    let change = match str_col("change").value(i) {
        "changed" => ChangeKind::Changed,
        "rescheduled" => ChangeKind::Rescheduled {
            previous: ScheduledFor::UtcInstant {
                at: if previous.is_null(i) {
                    scheduled
                } else {
                    instant(previous.value(i))
                },
            },
        },
        "cancelled" => ChangeKind::Cancelled,
        "withdrawn" => ChangeKind::Withdrawn,
        _ => ChangeKind::Added,
    };
    let ev = ReleaseEventVersion {
        key: ReleaseEventKey {
            source_provider: ProviderId::new(str_col("source_provider").value(i)).unwrap(),
            scope: CalendarScope::new(str_col("scope").value(i)).unwrap(),
            source_event_id: str_col("event_id").value(i).to_owned(),
            strength: if str_col("key_strength").value(i) == "source_stable" {
                KeyStrength::SourceStable
            } else {
                KeyStrength::Derived
            },
        },
        content: ReleaseEventContent {
            region: if str_col("region").value(i) == "us" {
                MacroRegion::Us
            } else {
                MacroRegion::Br
            },
            authority: str_col("authority").value(i).to_owned(),
            kind,
            title: str_col("title").value(i).to_owned(),
            reference_period,
            scheduled_for,
            status,
            series_links,
            source_sequence: None,
        },
        known_at: instant(ts_col("known_at").value(i)),
        change,
        known_at_basis: CalendarKnownAtBasis::FirstCapture,
        vintage_id: VintageId::new(str_col("vintage_id").value(i)).unwrap(),
        snapshot_id: VintageId::new(str_col("snapshot_id").value(i)).unwrap(),
    };
    ev.validate().unwrap();
    ev
}

/// Decodes a `query_macro_vintages_arrow` batch into core observations.
fn decode_vintages_batch(vb: &RecordBatch) -> Vec<MacroObservation> {
    let sids = vb
        .column_by_name("series_id")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let v_dates = vb
        .column_by_name("observation_date")
        .unwrap()
        .as_any()
        .downcast_ref::<Date32Array>()
        .unwrap();
    let v_known = vb
        .column_by_name("known_at")
        .unwrap()
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    let v_ids = vb
        .column_by_name("vintage_id")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let v_vals = vb
        .column_by_name("value")
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap();
    let v_prelim = vb
        .column_by_name("is_preliminary")
        .unwrap()
        .as_any()
        .downcast_ref::<BooleanArray>()
        .unwrap();
    let v_providers = vb
        .column_by_name("source_provider")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    (0..vb.num_rows())
        .map(|i| MacroObservation {
            series_id: SeriesId::new(sids.value(i)).unwrap(),
            observation_date: Date::constant(1970, 1, 1)
                .checked_add(i64::from(v_dates.value(i)).days())
                .unwrap(),
            known_at: Timestamp::from_nanosecond(i128::from(v_known.value(i))).unwrap(),
            realtime_end: None,
            vintage_id: VintageId::new(v_ids.value(i)).unwrap(),
            value: v_vals.value(i),
            is_preliminary: v_prelim.value(i),
            source_provider: ProviderId::new(v_providers.value(i)).unwrap(),
            snapshot_sha256: None,
        })
        .collect()
}

/// Integration test for `ECAL` (`ECAL BR`): host syncs the IBGE calendar and BR series
/// (including both IPCA links: m/m `1737.63` and 12m `1737.2265`). Reads back the exact
/// calendar rows the host stored, iterates each row's own linked series, and verifies
/// Brasília instants, date-only (TBA) schedules, and §4.5 release evidence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cmd_ecal_br_calendar_schedule_and_release_evidence_round_trip() {
    let double = Arc::new(BrDouble::default());
    base_payloads(&double);
    let t = boot(NOW, &double).await;
    run(&t, "econ_calendar", false).await;
    run(&t, "macro_series", false).await;

    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let as_of = ts(NOW);
    let cal = store
        .query_econ_calendar_arrow(
            ts("2026-12-01T00:00:00Z"),
            ts("2027-02-01T00:00:00Z"),
            &[CalendarRegion::Br],
            as_of,
        )
        .await
        .unwrap();
    let b = cal.record_batch();
    assert_eq!(b.num_rows(), 3);

    // Both IPCA series must be stored by the host for November 2026.
    let nov = Date::constant(2026, 11, 1);
    let nov_12m_batch = store
        .query_macro_vintages_arrow(
            &SeriesId::new(IPCA_12M).unwrap(),
            Some(nov),
            Some(nov),
            as_of,
        )
        .await
        .unwrap();
    let nov_12m = decode_vintages_batch(nov_12m_batch.record_batch());
    assert_eq!(nov_12m.len(), 1);
    assert_eq!(nov_12m[0].value, 4.46);
    assert_eq!(nov_12m[0].known_at, ts("2026-12-11T12:00:00Z"));

    let mut checked_released = false;
    let mut checked_upcoming = false;
    let mut checked_tba = false;
    for i in 0..b.num_rows() {
        let ev = decode_stored_calendar_row(b, i);
        assert_eq!(ev.key.source_provider.as_str(), "ibge");
        assert_eq!(ev.key.scope.as_str(), IBGE_SCOPE);
        assert_eq!(ev.key.strength, KeyStrength::Derived);
        assert_eq!(ev.content.status, ReleaseStatus::Scheduled);
        assert_eq!(ev.change, ChangeKind::Added);

        // Iterate this row's own stored linked series (in catalog order, mirroring desktop).
        let mut ordered_links = Vec::with_capacity(ev.content.series_links.len());
        for entry in MACRO_CATALOG {
            if let Some(found) = ev
                .content
                .series_links
                .iter()
                .find(|s| s.as_str() == entry.series_id)
            {
                ordered_links.push(found.clone());
            }
        }
        for link in &ev.content.series_links {
            if !ordered_links.contains(link) {
                ordered_links.push(link.clone());
            }
        }

        let mut row_state = display_state(&ev, None, &[], as_of);
        let mut actual_value: Option<f64> = None;
        if let Some(period) = ev.content.reference_period {
            for series in &ordered_links {
                let vin_batch = store
                    .query_macro_vintages_arrow(
                        series,
                        Some(period.start),
                        Some(period.start),
                        as_of,
                    )
                    .await
                    .unwrap();
                let obs = decode_vintages_batch(vin_batch.record_batch());
                let link = ReleaseObservationLink {
                    event: ev.key.clone(),
                    series_id: series.clone(),
                    observation_date: period.start,
                    known_at: ev.known_at,
                };
                let found = display_state(&ev, Some(&link), &obs, as_of);
                if let DisplayState::Released(PublicationEvidence::FirstObservation {
                    series_id,
                    vintage_id,
                    ..
                }) = &found
                {
                    actual_value = obs
                        .iter()
                        .find(|o| &o.series_id == series_id && &o.vintage_id == vintage_id)
                        .map(|o| o.value);
                    row_state = found;
                    break;
                }
            }
        }

        match &ev.content.scheduled_for {
            ScheduledFor::UtcInstant { at } if *at == ts("2026-12-11T12:00:00Z") => {
                assert_eq!(ev.content.kind, ReleaseKind::IndicatorRelease);
                // SPEC-0031 §4.3 stores sorted links: 12m before m/m.
                let link_ids: Vec<&str> = ev
                    .content
                    .series_links
                    .iter()
                    .map(SeriesId::as_str)
                    .collect();
                assert_eq!(link_ids, [IPCA_12M, IPCA_MM]);
                // Without evidence, a past release stays Due.
                assert_eq!(
                    display_state(&ev, None, &[], as_of),
                    DisplayState::DueUnconfirmed
                );
                // With both IPCA links stored, catalog-order iteration picks IPCA m/m (0.18),
                // never mixing IPCA 12m (4.46) with m/m Prior.
                assert!(matches!(
                    &row_state,
                    DisplayState::Released(PublicationEvidence::FirstObservation {
                        series_id,
                        observed_known_at,
                        ..
                    }) if series_id.as_str() == IPCA_MM
                        && *observed_known_at == ts("2026-12-11T12:00:00Z")
                ));
                assert_eq!(actual_value, Some(0.18));
                // Before the scheduled instant, it is Upcoming even with the link.
                let period = ev.content.reference_period.unwrap();
                let before_batch = store
                    .query_macro_vintages_arrow(
                        &SeriesId::new(IPCA_MM).unwrap(),
                        Some(period.start),
                        Some(period.start),
                        ts("2026-12-11T11:59:59Z"),
                    )
                    .await
                    .unwrap();
                let before_obs = decode_vintages_batch(before_batch.record_batch());
                let link = ReleaseObservationLink {
                    event: ev.key.clone(),
                    series_id: SeriesId::new(IPCA_MM).unwrap(),
                    observation_date: period.start,
                    known_at: ev.known_at,
                };
                assert_eq!(
                    display_state(&ev, Some(&link), &before_obs, ts("2026-12-11T11:59:59Z")),
                    DisplayState::Upcoming
                );
                checked_released = true;
            }
            ScheduledFor::UtcInstant { at } if *at == ts("2027-01-12T12:00:00Z") => {
                assert_eq!(ev.content.kind, ReleaseKind::IndicatorRelease);
                assert_eq!(row_state, DisplayState::Upcoming);
                assert_eq!(actual_value, None);
                checked_upcoming = true;
            }
            ScheduledFor::DateOnly {
                date: day,
                tz,
                window_start,
                window_end,
            } => {
                // Untrusted 00:00 time stays date-only (TBA) in São Paulo.
                assert_eq!(*day, Date::constant(2027, 1, 15));
                assert_eq!(tz.as_str(), "America/Sao_Paulo");
                assert_eq!(*window_start, ts("2027-01-15T03:00:00Z"));
                assert_eq!(*window_end, ts("2027-01-16T03:00:00Z"));
                assert!(ev.content.series_links.is_empty());
                assert_eq!(row_state, DisplayState::Upcoming);
                assert_eq!(actual_value, None);
                // After the date-only window starts, without a linked print it stays Due.
                assert_eq!(
                    display_state(&ev, None, &[], ts("2027-01-15T15:00:00Z")),
                    DisplayState::DueUnconfirmed
                );
                checked_tba = true;
            }
            other => panic!("unexpected schedule: {other:?}"),
        }
    }
    assert!(checked_released && checked_upcoming && checked_tba);
}

/// Integration test for `FOCUS` (BCB Focus screen): one BR sync stores the annual medians of
/// IPCA, GDP, Selic and USD/BRL per reference year with one vintage per survey date; the
/// matrix (latest median per year) and the history read obey `known_at <= as_of` (D3).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cmd_focus_annual_medians_by_year_and_history_point_in_time() {
    let double = Arc::new(BrDouble::default());
    base_payloads(&double);
    let screen: [(&str, &str, [f64; 2]); 4] = [
        ("IPCA", "IPCA", [4.1, 4.0]),
        ("PIB_Total", "PIB Total", [1.9, 1.8]),
        ("Selic", "Selic", [12.5, 12.25]),
        ("Cambio", "Câmbio", [5.6, 5.55]),
    ];
    for (_, olinda, [a, b]) in screen {
        for year in ["2026", "2027", "2028"] {
            let shift = f64::from(year.parse::<i32>().unwrap() - 2026) / 10.0;
            double.set(
                &format!("focus:{olinda}:{year}"),
                focus(
                    olinda,
                    year,
                    &[("2026-11-27", a + shift), ("2026-12-04", b + shift)],
                ),
            );
        }
    }
    let t = boot(NOW, &double).await;
    let (rows, _) = run(&t, "macro_series", false).await;
    // 11 monitor rows + 4 indicators x 3 years x 2 surveys (IPCA 2027 is one of them).
    assert_eq!(rows, 11 + 4 * 3 * 2);

    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let pit = |id: String, as_of: &'static str| {
        let store = &store;
        async move {
            let b = store
                .query_macro_pit_arrow(&PointInTimeQuery {
                    series_id: SeriesId::new(id.as_str()).unwrap(),
                    as_of_date: ts(as_of),
                    start_observation: None,
                    end_observation: None,
                    include_preliminary: true,
                })
                .await
                .unwrap();
            let b = b.record_batch();
            let v = b
                .column_by_name("value")
                .unwrap()
                .as_any()
                .downcast_ref::<Float64Array>()
                .unwrap()
                .clone();
            (0..b.num_rows()).map(|i| v.value(i)).collect::<Vec<f64>>()
        }
    };
    for (token, _, [a, b]) in screen {
        for (k, year) in [2026, 2027, 2028].into_iter().enumerate() {
            let shift = f64::from(u8::try_from(k).unwrap()) / 10.0;
            let id = format!("bcb.focus.anuais.{token}.{year}");
            // History: both surveys, oldest first; the matrix cell is the latest median.
            let history = pit(id.clone(), NOW).await;
            assert_eq!(history.len(), 2, "{id}");
            assert!((history[0] - (a + shift)).abs() < 1e-9, "{id}");
            assert!((history[1] - (b + shift)).abs() < 1e-9, "{id}");
            // Nothing before the capture (D3: no look-ahead).
            assert!(pit(id, "2026-12-11T12:04:59Z").await.is_empty());
        }
    }
}
