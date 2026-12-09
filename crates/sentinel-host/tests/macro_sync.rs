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
use jiff::civil::Date;
use jiff::Timestamp;
use jiff::ToSpan;
use sentinel_core::econ_calendar::{
    display_state, CalendarKnownAtBasis, CalendarRegion, CalendarScope, ChangeKind, DisplayState,
    KeyStrength, PublicationEvidence, ReferencePeriod, ReleaseEventContent, ReleaseEventKey,
    ReleaseEventVersion, ReleaseKind, ReleaseObservationLink, ReleaseStatus, ScheduledFor,
};
use sentinel_core::macro_catalog::MacroRegion;
use sentinel_core::shp1::{ClientRole, HostEvent};
use sentinel_core::{MacroObservation, PointInTimeQuery, ProviderId, SeriesId, VintageId};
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

/// Integration test for `MECO` (`ECO BR`): host syncs BR series, then monitor, vintages
/// and Focus trajectory reads obey `known_at <= as_of` across revisions with no look-ahead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cmd_meco_br_monitor_as_of_revisions_and_focus_round_trip() {
    let double = Arc::new(BrDouble::default());
    base_payloads(&double);
    let t = boot(NOW, &double).await;
    let (rows, _) = run(&t, "macro_series", false).await;
    assert_eq!(rows, 10);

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

/// Integration test for `ECAL` (`ECAL BR`): host syncs the IBGE calendar and BR series;
/// upcoming releases preserve Brasília times, untrusted times stay date-only, and `Released`
/// requires a linked first print visible at `as_of` (a past date alone stays `Due`).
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

    let event_ids = b
        .column_by_name("event_id")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let titles = b
        .column_by_name("title")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let precisions = b
        .column_by_name("precision")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let scheduled = b
        .column_by_name("scheduled_utc")
        .unwrap()
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    let known = b
        .column_by_name("known_at")
        .unwrap()
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    let ref_starts = b
        .column_by_name("reference_start")
        .unwrap()
        .as_any()
        .downcast_ref::<Date32Array>()
        .unwrap();
    let ref_ends = b
        .column_by_name("reference_end")
        .unwrap()
        .as_any()
        .downcast_ref::<Date32Array>()
        .unwrap();
    let links_col = b
        .column_by_name("series_links")
        .unwrap()
        .as_any()
        .downcast_ref::<ListArray>()
        .unwrap();

    // Load stored November IPCA observations to evaluate §4.5 display_state.
    let ipca_id = SeriesId::new(IPCA_MM).unwrap();
    let nov = Date::constant(2026, 11, 1);
    let vin_batch = store
        .query_macro_vintages_arrow(&ipca_id, Some(nov), Some(nov), as_of)
        .await
        .unwrap();
    let vb = vin_batch.record_batch();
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
    let obs: Vec<MacroObservation> = (0..vb.num_rows())
        .map(|i| MacroObservation {
            series_id: ipca_id.clone(),
            observation_date: Date::constant(1970, 1, 1)
                .checked_add(i64::from(v_dates.value(i)).days())
                .unwrap(),
            known_at: Timestamp::from_nanosecond(i128::from(v_known.value(i))).unwrap(),
            realtime_end: None,
            vintage_id: VintageId::new(v_ids.value(i)).unwrap(),
            value: v_vals.value(i),
            is_preliminary: v_prelim.value(i),
            source_provider: ProviderId::new("ibge").unwrap(),
            snapshot_sha256: None,
        })
        .collect();
    assert_eq!(obs.len(), 1);

    let mut checked_released = false;
    let mut checked_upcoming = false;
    let mut checked_tba = false;
    for i in 0..b.num_rows() {
        let sched_ts = Timestamp::from_nanosecond(i128::from(scheduled.value(i))).unwrap();
        let known_ts = Timestamp::from_nanosecond(i128::from(known.value(i))).unwrap();
        let ref_period = if ref_starts.is_null(i) || ref_ends.is_null(i) {
            None
        } else {
            Some(
                ReferencePeriod::new(
                    Date::constant(1970, 1, 1)
                        .checked_add(i64::from(ref_starts.value(i)).days())
                        .unwrap(),
                    Date::constant(1970, 1, 1)
                        .checked_add(i64::from(ref_ends.value(i)).days())
                        .unwrap(),
                )
                .unwrap(),
            )
        };
        let row_links = links_col.value(i);
        let row_links = row_links.as_any().downcast_ref::<StringArray>().unwrap();
        let series_links: Vec<SeriesId> = (0..row_links.len())
            .map(|j| SeriesId::new(row_links.value(j)).unwrap())
            .collect();
        let ev = ReleaseEventVersion {
            key: ReleaseEventKey {
                source_provider: ProviderId::new("ibge").unwrap(),
                scope: CalendarScope::new("br").unwrap(),
                source_event_id: event_ids.value(i).to_owned(),
                strength: KeyStrength::Derived,
            },
            content: ReleaseEventContent {
                region: MacroRegion::Br,
                authority: "IBGE".to_owned(),
                kind: ReleaseKind::Other,
                title: titles.value(i).to_owned(),
                reference_period: ref_period,
                scheduled_for: ScheduledFor::UtcInstant { at: sched_ts },
                status: ReleaseStatus::Scheduled,
                series_links,
                source_sequence: None,
            },
            known_at: known_ts,
            change: ChangeKind::Added,
            known_at_basis: CalendarKnownAtBasis::FirstCapture,
            vintage_id: VintageId::new("ibge-cal-test").unwrap(),
            snapshot_id: VintageId::new("ibge-cal-snap").unwrap(),
        };

        if sched_ts == ts("2026-12-11T12:00:00Z") {
            // Past release: without evidence it stays Due; with the linked first print it is Released.
            assert_eq!(precisions.value(i), "instant");
            assert_eq!(
                display_state(&ev, None, &obs, as_of),
                DisplayState::DueUnconfirmed
            );
            let link = ReleaseObservationLink {
                event: ev.key.clone(),
                series_id: ipca_id.clone(),
                observation_date: nov,
                known_at: known_ts,
            };
            assert!(matches!(
                display_state(&ev, Some(&link), &obs, as_of),
                DisplayState::Released(PublicationEvidence::FirstObservation {
                    observed_known_at,
                    ..
                }) if observed_known_at == ts("2026-12-11T12:00:00Z")
            ));
            // Before the scheduled instant, it is Upcoming even with the link.
            assert_eq!(
                display_state(&ev, Some(&link), &obs, ts("2026-12-11T11:59:59Z")),
                DisplayState::Upcoming
            );
            checked_released = true;
        } else if sched_ts == ts("2027-01-12T12:00:00Z") {
            assert_eq!(precisions.value(i), "instant");
            assert_eq!(
                display_state(&ev, None, &obs, as_of),
                DisplayState::Upcoming
            );
            checked_upcoming = true;
        } else {
            // Untrusted 00:00 time stays date-only (TBA).
            assert_eq!(precisions.value(i), "day");
            checked_tba = true;
        }
    }
    assert!(checked_released && checked_upcoming && checked_tba);
}
