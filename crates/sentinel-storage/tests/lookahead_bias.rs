#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: test code may write through the store's delegates.
#![allow(clippy::disallowed_methods)]

use arrow_array::{Float64Array, StringArray};
use jiff::{civil::date, Timestamp};
use sentinel_core::{MacroObservation, PointInTimeQuery, ProviderId, SeriesId, VintageId};
use sentinel_storage::{AnalyticalStore, StorageConfig};

fn timestamp(value: &str) -> Timestamp {
    value.parse().unwrap()
}

fn vintage(series: &str, id: &str, known_at: &str, value: f64) -> MacroObservation {
    MacroObservation {
        series_id: SeriesId::new(series).unwrap(),
        observation_date: date(2025, 1, 1),
        known_at: timestamp(known_at),
        realtime_end: None,
        vintage_id: VintageId::new(id).unwrap(),
        value,
        is_preliminary: false,
        source_provider: ProviderId::new("alfred").unwrap(),
        snapshot_sha256: None,
    }
}

fn cutoff(series: &str, when: &str) -> PointInTimeQuery {
    PointInTimeQuery {
        series_id: SeriesId::new(series).unwrap(),
        as_of_date: timestamp(when),
        start_observation: Some(date(2025, 1, 1)),
        end_observation: Some(date(2025, 1, 1)),
        include_preliminary: true,
    }
}

#[tokio::test]
async fn january_cpi_is_invisible_before_february_release() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let series = "FRED:CPIAUCSL";
    let january = vintage(series, "initial", "2025-02-12T13:30:00Z", 319.086);
    store
        .write_macro_vintages_parquet(&[january])
        .await
        .unwrap();

    let early = store
        .query_macro_pit_arrow(&cutoff(series, "2025-01-15T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(early.num_rows(), 0);
    let boundary = store
        .query_macro_pit_arrow(&cutoff(series, "2025-02-12T13:30:00Z"))
        .await
        .unwrap();
    assert_eq!(boundary.num_rows(), 1);
}

#[tokio::test]
async fn payems_cutoff_between_releases_returns_only_initial_vintage() {
    let dir = tempfile::tempdir().unwrap();
    let store = AnalyticalStore::open(&StorageConfig::for_test(dir.path()))
        .await
        .unwrap();
    let series = "FRED:PAYEMS";
    let mut initial = vintage(series, "initial", "2025-02-07T13:30:00Z", 159_069.0);
    let benchmark = vintage(series, "benchmark", "2026-02-11T13:30:00Z", 158_900.0);
    initial.realtime_end = Some(benchmark.known_at);
    store
        .write_macro_vintages_parquet(&[initial])
        .await
        .unwrap();
    store
        .write_macro_vintages_parquet(&[benchmark])
        .await
        .unwrap();

    for (as_of, id, value) in [
        ("2025-07-01T00:00:00Z", "initial", 159_069.0),
        ("2026-02-11T13:30:00Z", "benchmark", 158_900.0),
    ] {
        let selected = store
            .query_macro_pit_arrow(&cutoff(series, as_of))
            .await
            .unwrap();
        let batch = selected.record_batch();
        assert_eq!(batch.num_rows(), 1);
        let ids = batch
            .column(4)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let values = batch
            .column(5)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        assert_eq!(ids.value(0), id);
        assert_eq!(values.value(0), value);
    }
}
