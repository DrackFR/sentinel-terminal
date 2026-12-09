//! Vertical slice 3, PR1: the macro readers (vintages, monitor), the writer-side heads
//! and the `econ_calendar` dataset, with their D3 guarantees.
#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: test code may construct its own writer.
#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use arrow_array::{
    Array, Date32Array, FixedSizeBinaryArray, Float64Array, Int32Array, RecordBatch, StringArray,
    TimestampNanosecondArray,
};
use jiff::civil::{date, Date};
use jiff::tz::Offset;
use jiff::{SignedDuration, Timestamp};
use sentinel_core::econ_calendar::{
    econ_calendar_stored_schema, ibge_event_id, ibge_key_material, CalendarKnownAtBasis,
    CalendarRegion, CalendarScope, ChangeKind, KeyStrength, ReferencePeriod, ReleaseEventContent,
    ReleaseEventKey, ReleaseEventVersion, ReleaseKind, ReleaseStatus, SchedulePrecision,
    ScheduledFor, TzName,
};
use sentinel_core::macro_catalog::{macro_monitor_arrow_schema, IBGE_PRODUCT_IPCA};
use sentinel_core::{
    macro_pit_arrow_schema, MacroObservation, PointInTimeQuery, ProviderId, SeriesId, VintageId,
};
use sentinel_storage::{
    econ_calendar_content_sha256, AnalyticalStore, ParquetWriter, StorageConfig, StorageError,
};
use sha2::{Digest, Sha256};

const IPCA: &str = "ibge.sidra.1737.63";
const SELIC: &str = "bcb.sgs.432";
const GDP: &str = "ibge.sidra.5932.6564";

fn at(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn ns(t: Timestamp) -> i64 {
    i64::try_from(t.as_nanosecond()).unwrap()
}

fn sid(s: &str) -> SeriesId {
    SeriesId::new(s).unwrap()
}

fn vintage(
    series: &str,
    day: Date,
    known: Timestamp,
    id: &str,
    value: f64,
    preliminary: bool,
) -> MacroObservation {
    MacroObservation {
        series_id: sid(series),
        observation_date: day,
        known_at: known,
        realtime_end: None,
        vintage_id: VintageId::new(id).unwrap(),
        value,
        is_preliminary: preliminary,
        source_provider: ProviderId::new(if series.starts_with("bcb") {
            "bcb"
        } else {
            "ibge"
        })
        .unwrap(),
        snapshot_sha256: None,
    }
}

struct Store {
    _dir: tempfile::TempDir,
    root: PathBuf,
    writer: ParquetWriter,
    store: AnalyticalStore,
}

async fn store() -> Store {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let store = AnalyticalStore::open(&config).await.unwrap();
    Store {
        root: config.parquet_root.clone(),
        writer: ParquetWriter::new(config.parquet_root.clone()),
        store,
        _dir: dir,
    }
}

impl Store {
    /// Writes `rows` as the host does: one file per observation year, across series.
    async fn write_macro(&self, rows: &[MacroObservation]) {
        let mut by_year: BTreeMap<i16, Vec<MacroObservation>> = BTreeMap::new();
        for row in rows {
            by_year
                .entry(row.observation_date.year())
                .or_default()
                .push(row.clone());
        }
        for rows in by_year.values() {
            self.writer.write_macro_vintages(rows).await.unwrap();
        }
    }

    async fn vintages(&self, series: &str, as_of: Timestamp) -> RecordBatch {
        self.store
            .query_macro_vintages_arrow(&sid(series), None, None, as_of)
            .await
            .unwrap()
            .record_batch()
            .clone()
    }

    async fn monitor(&self, series: &[&str], as_of: Timestamp) -> RecordBatch {
        let ids: Vec<SeriesId> = series.iter().map(|s| sid(s)).collect();
        self.store
            .query_macro_monitor_arrow(&ids, as_of)
            .await
            .unwrap()
            .record_batch()
            .clone()
    }

    async fn pit(&self, series: &str, as_of: Timestamp, preliminary: bool) -> RecordBatch {
        let query = PointInTimeQuery {
            series_id: sid(series),
            as_of_date: as_of,
            start_observation: None,
            end_observation: None,
            include_preliminary: preliminary,
        };
        self.store
            .query_macro_pit_arrow(&query)
            .await
            .unwrap()
            .record_batch()
            .clone()
    }

    async fn calendar(&self, regions: &[CalendarRegion], as_of: Timestamp) -> RecordBatch {
        self.store
            .query_econ_calendar_arrow(
                at("2026-01-01T00:00:00Z"),
                at("2029-01-01T00:00:00Z"),
                regions,
                as_of,
            )
            .await
            .unwrap()
            .record_batch()
            .clone()
    }
}

fn text(batch: &RecordBatch, name: &str) -> Vec<String> {
    let column = batch.column_by_name(name).unwrap();
    let column = column.as_any().downcast_ref::<StringArray>().unwrap();
    column.iter().map(|v| v.unwrap_or("").to_owned()).collect()
}

fn floats(batch: &RecordBatch, name: &str) -> Vec<f64> {
    let column = batch.column_by_name(name).unwrap();
    column
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap()
        .values()
        .to_vec()
}

fn ints(batch: &RecordBatch, name: &str) -> Vec<i32> {
    let column = batch.column_by_name(name).unwrap();
    column
        .as_any()
        .downcast_ref::<Int32Array>()
        .unwrap()
        .values()
        .to_vec()
}

fn stamps(batch: &RecordBatch, name: &str) -> Vec<i64> {
    let column = batch.column_by_name(name).unwrap();
    column
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap()
        .values()
        .to_vec()
}

fn days(batch: &RecordBatch, name: &str) -> Vec<i32> {
    let column = batch.column_by_name(name).unwrap();
    column
        .as_any()
        .downcast_ref::<Date32Array>()
        .unwrap()
        .values()
        .to_vec()
}

fn epoch_day(day: Date) -> i32 {
    day.since(date(1970, 1, 1)).unwrap().get_days()
}

fn parquet_files(root: &Path) -> BTreeMap<PathBuf, [u8; 32]> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.insert(
                    path.clone(),
                    Sha256::digest(fs::read(&path).unwrap()).into(),
                );
            }
        }
    }
    out
}

// ------------------------------- calendar fixtures --------------------------------

fn sao_paulo(day: Date, hour: i8) -> ScheduledFor {
    let local = day.at(hour, 0, 0, 0);
    ScheduledFor::ZonedWallTime {
        local,
        tz: TzName::new("America/Sao_Paulo").unwrap(),
        at: Offset::from_seconds(-3 * 3_600)
            .unwrap()
            .to_timestamp(local)
            .unwrap(),
        utc_offset_seconds: -3 * 3_600,
        precision: SchedulePrecision::Minute,
    }
}

fn new_york_day(day: Date) -> ScheduledFor {
    let start = Offset::from_seconds(-5 * 3_600)
        .unwrap()
        .to_timestamp(day.at(0, 0, 0, 0))
        .unwrap();
    ScheduledFor::DateOnly {
        date: day,
        tz: TzName::new("America/New_York").unwrap(),
        window_start: start,
        window_end: start.checked_add(SignedDuration::from_hours(24)).unwrap(),
    }
}

fn event(
    provider: &str,
    event_id: &str,
    title: &str,
    scheduled_for: ScheduledFor,
    known_at: Timestamp,
    vintage: &str,
) -> ReleaseEventVersion {
    let us = provider == "fred_alfred";
    ReleaseEventVersion {
        key: ReleaseEventKey {
            source_provider: ProviderId::new(provider).unwrap(),
            scope: CalendarScope::new(if us { "release:10" } else { "feed" }).unwrap(),
            source_event_id: event_id.to_owned(),
            strength: KeyStrength::Derived,
        },
        content: ReleaseEventContent {
            region: if us {
                CalendarRegion::Us
            } else {
                CalendarRegion::Br
            },
            authority: if us { "BLS" } else { "IBGE" }.to_owned(),
            kind: ReleaseKind::IndicatorRelease,
            title: title.to_owned(),
            reference_period: None,
            scheduled_for,
            status: ReleaseStatus::Scheduled,
            series_links: Vec::new(),
            source_sequence: None,
        },
        known_at,
        change: ChangeKind::Added,
        known_at_basis: CalendarKnownAtBasis::FirstCapture,
        vintage_id: VintageId::new(vintage).unwrap(),
        snapshot_id: VintageId::new(format!("snap-{vintage}")).unwrap(),
    }
}

// ------------------------------------- tests --------------------------------------

/// Brief PR1 test: write/read round trip of the macro readers and the calendar dataset
/// (nanosecond `known_at`, typed columns, frozen schemas).
#[tokio::test]
async fn write_read_round_trip() {
    let s = store().await;
    let known = at("2027-02-10T12:00:00.123456789Z");
    s.write_macro(&[
        vintage(
            IPCA,
            date(2026, 12, 1),
            at("2027-01-10T12:00:00Z"),
            "ibge-off-a",
            0.52,
            false,
        ),
        vintage(IPCA, date(2027, 1, 1), known, "ibge-off-b", 0.41, false),
    ])
    .await;
    let vintages = s.vintages(IPCA, at("2030-01-01T00:00:00Z")).await;
    assert_eq!(vintages.schema().as_ref(), &macro_pit_arrow_schema());
    assert_eq!(vintages.num_rows(), 2);
    assert_eq!(stamps(&vintages, "known_at")[1], ns(known));
    assert_eq!(floats(&vintages, "value"), [0.52, 0.41]);
    // The observation window prunes and filters.
    let window = s
        .store
        .query_macro_vintages_arrow(
            &sid(IPCA),
            Some(date(2027, 1, 1)),
            None,
            at("2030-01-01T00:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(window.num_rows(), 1);

    let monitor = s.monitor(&[IPCA], at("2030-01-01T00:00:00Z")).await;
    assert_eq!(monitor.schema().as_ref(), &macro_monitor_arrow_schema());
    assert_eq!(ints(&monitor, "rank"), [1, 2]);
    assert_eq!(
        days(&monitor, "observation_date"),
        [epoch_day(date(2027, 1, 1)), epoch_day(date(2026, 12, 1))]
    );
    assert_eq!(stamps(&monitor, "known_at")[0], ns(known));
    assert_eq!(stamps(&monitor, "first_known_at")[0], ns(known));
    assert_eq!(ints(&monitor, "revisions"), [0, 0]);

    let heads = s.writer.macro_heads(&[sid(IPCA)]).await.unwrap();
    assert_eq!(heads.len(), 2);
    assert_eq!(heads[1].observation_date, date(2027, 1, 1));
    assert_eq!(heads[1].known_at, known);
    assert_eq!(heads[1].vintage_id.as_str(), "ibge-off-b");

    // Calendar: one BR zoned row and one US date-only row.
    let br = event(
        "ibge",
        "ibge:806bd68bc10e243fd7902694770c7ae1",
        "IPCA",
        sao_paulo(date(2027, 2, 10), 9),
        at("2027-01-05T10:00:00.000000001Z"),
        "v1",
    );
    let us = event(
        "fred_alfred",
        "fred:10:2027-02-11",
        "Consumer Price Index",
        new_york_day(date(2027, 2, 11)),
        at("2027-01-06T10:00:00Z"),
        "v1",
    );
    let ingested = at("2027-01-07T00:00:00Z");
    s.writer
        .write_econ_calendar(std::slice::from_ref(&br), ingested)
        .await
        .unwrap();
    s.writer
        .write_econ_calendar(std::slice::from_ref(&us), ingested)
        .await
        .unwrap();
    let calendar = s.calendar(&[], at("2027-01-08T00:00:00Z")).await;
    assert_eq!(calendar.schema().as_ref(), &econ_calendar_stored_schema());
    assert_eq!(calendar.num_rows(), 2);
    assert_eq!(text(&calendar, "region"), ["br", "us"]);
    assert_eq!(text(&calendar, "precision"), ["minute", "day"]);
    assert_eq!(
        text(&calendar, "local_wall"),
        ["2027-02-10T09:00:00", "2027-02-11"]
    );
    assert_eq!(
        stamps(&calendar, "known_at")[0],
        ns(at("2027-01-05T10:00:00.000000001Z"))
    );
    let content = calendar.column_by_name("content_sha256").unwrap();
    let content = content
        .as_any()
        .downcast_ref::<FixedSizeBinaryArray>()
        .unwrap();
    assert_eq!(
        content.value(0),
        econ_calendar_content_sha256(&br.content).unwrap()
    );
    let links = calendar.column_by_name("series_links").unwrap();
    assert_eq!(links.null_count(), 0);
    // Region filter.
    let only_us = s
        .calendar(&[CalendarRegion::Us], at("2027-01-08T00:00:00Z"))
        .await;
    assert_eq!(text(&only_us, "event_id"), ["fred:10:2027-02-11"]);
    // The heads drive versioning.
    let heads = s
        .writer
        .econ_calendar_heads(
            &ProviderId::new("ibge").unwrap(),
            &CalendarScope::new("feed").unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0].event_id, br.key.source_event_id);
    assert_eq!(
        heads[0].content_sha256,
        econ_calendar_content_sha256(&br.content).unwrap()
    );
}

/// Brief PR1 test: the §4.7.1 IBGE key derivation is stable (golden id, computed
/// independently).
#[test]
fn ibge_key_derivation_is_stable() {
    let material =
        ibge_key_material(IBGE_PRODUCT_IPCA, 2027, Some(1), at("2027-02-10T12:00:00Z")).unwrap();
    let digest: [u8; 32] = Sha256::digest(&material).into();
    assert_eq!(
        ibge_event_id(&digest),
        "ibge:806bd68bc10e243fd7902694770c7ae1"
    );
}

/// Brief PR1 test: a revision adds rows and the earlier as-of answer is unchanged (all
/// three readers and the existing PIT reader); an identical re-capture is not a revision.
#[tokio::test]
async fn revision_adds_rows_and_keeps_earlier_answers() {
    let s = store().await;
    let jan = date(2027, 1, 1);
    let first = at("2027-02-10T12:00:00Z");
    let before_revision = at("2027-03-01T00:00:00Z");
    s.write_macro(&[
        vintage(
            IPCA,
            date(2026, 12, 1),
            at("2027-01-10T12:00:00Z"),
            "a",
            0.52,
            false,
        ),
        vintage(IPCA, jan, first, "b", 0.41, false),
    ])
    .await;
    let calendar_v1 = event(
        "ibge",
        "ibge:1",
        "IPCA",
        sao_paulo(date(2027, 3, 11), 9),
        at("2027-02-01T00:00:00Z"),
        "v1",
    );
    s.writer
        .write_econ_calendar(
            std::slice::from_ref(&calendar_v1),
            at("2027-02-01T00:00:00Z"),
        )
        .await
        .unwrap();
    let pit = |as_of| PointInTimeQuery {
        series_id: sid(IPCA),
        as_of_date: as_of,
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    let v_before = s.vintages(IPCA, before_revision).await;
    let m_before = s.monitor(&[IPCA], before_revision).await;
    let c_before = s.calendar(&[], before_revision).await;
    let p_before = s
        .store
        .query_macro_pit_arrow(&pit(before_revision))
        .await
        .unwrap()
        .record_batch()
        .clone();

    // A re-capture with identical value bits, then a real revision, then a reschedule.
    s.write_macro(&[
        vintage(IPCA, jan, at("2027-03-05T00:00:00Z"), "c", 0.41, false),
        vintage(IPCA, jan, at("2027-04-10T12:00:00Z"), "d", 0.44, false),
    ])
    .await;
    let mut calendar_v2 = event(
        "ibge",
        "ibge:1",
        "IPCA",
        sao_paulo(date(2027, 3, 12), 9),
        at("2027-03-02T00:00:00Z"),
        "v2",
    );
    calendar_v2.change = ChangeKind::Changed;
    s.writer
        .write_econ_calendar(&[calendar_v2], at("2027-03-02T00:00:00Z"))
        .await
        .unwrap();

    // The earlier as-of answers are unchanged, byte for byte.
    assert_eq!(s.vintages(IPCA, before_revision).await, v_before);
    assert_eq!(s.monitor(&[IPCA], before_revision).await, m_before);
    assert_eq!(s.calendar(&[], before_revision).await, c_before);
    assert_eq!(
        s.store
            .query_macro_pit_arrow(&pit(before_revision))
            .await
            .unwrap()
            .record_batch(),
        &p_before
    );
    assert_eq!(ints(&m_before, "revisions"), [0, 0]);

    // After the re-capture only: still a first print.
    let m_recap = s.monitor(&[IPCA], at("2027-03-06T00:00:00Z")).await;
    assert_eq!(ints(&m_recap, "revisions"), [0, 0]);
    assert_eq!(text(&m_recap, "vintage_id")[0], "c");
    assert_eq!(text(&m_recap, "first_vintage_id")[0], "b");
    // After the revision: rows added, one revision, the first print kept.
    let now = at("2027-05-01T00:00:00Z");
    let v_now = s.vintages(IPCA, now).await;
    assert_eq!(v_now.num_rows(), v_before.num_rows() + 2);
    let m_now = s.monitor(&[IPCA], now).await;
    assert_eq!(floats(&m_now, "value")[0], 0.44);
    assert_eq!(ints(&m_now, "revisions"), [1, 0]);
    assert_eq!(stamps(&m_now, "first_known_at")[0], ns(first));
    let c_now = s.calendar(&[], now).await;
    assert_eq!(text(&c_now, "vintage_id"), ["v2"]);
    assert_eq!(text(&c_before, "vintage_id"), ["v1"]);
}

/// Brief PR1 test: the monitor reader returns two dates per series (or fewer when fewer
/// are knowable), PIT-latest each, ordered by `(series_id, rank)`.
#[tokio::test]
async fn monitor_returns_two_dates_per_series() {
    let s = store().await;
    let mut rows = Vec::new();
    for month in 1..=5_i8 {
        let day = date(2026, month, 1);
        let known = Timestamp::from_second(1_780_000_000 + i64::from(month) * 2_600_000).unwrap();
        rows.push(vintage(
            SELIC,
            day,
            known,
            &format!("s{month}"),
            f64::from(month),
            false,
        ));
        // A later revision of each date: the monitor shows it, not the first print.
        rows.push(vintage(
            SELIC,
            day,
            known.checked_add(SignedDuration::from_hours(1)).unwrap(),
            &format!("t{month}"),
            f64::from(month) + 0.5,
            false,
        ));
    }
    rows.push(vintage(
        GDP,
        date(2026, 1, 1),
        at("2026-06-01T12:00:00Z"),
        "g",
        1.1,
        true,
    ));
    s.write_macro(&rows).await;
    let monitor = s
        .monitor(&[SELIC, GDP, IPCA], at("2030-01-01T00:00:00Z"))
        .await;
    assert_eq!(
        text(&monitor, "series_id"),
        [SELIC, SELIC, GDP].map(String::from)
    );
    assert_eq!(ints(&monitor, "rank"), [1, 2, 1]);
    assert_eq!(floats(&monitor, "value"), [5.5, 4.5, 1.1]);
    assert_eq!(ints(&monitor, "revisions"), [1, 1, 0]);
    assert_eq!(text(&monitor, "first_vintage_id"), ["s5", "s4", "g"]);
    // At an as_of between month 3 and month 4: dates 3 and 2.
    let mid = Timestamp::from_second(1_780_000_000 + 3 * 2_600_000 + 7_200).unwrap();
    let monitor = s.monitor(&[SELIC], mid).await;
    assert_eq!(
        days(&monitor, "observation_date"),
        [epoch_day(date(2026, 3, 1)), epoch_day(date(2026, 2, 1))]
    );
    // Nothing known yet, or no series: empty with the frozen schema.
    let empty = s.monitor(&[SELIC], at("2020-01-01T00:00:00Z")).await;
    assert_eq!(empty.num_rows(), 0);
    assert_eq!(empty.schema().as_ref(), &macro_monitor_arrow_schema());
    assert_eq!(
        s.monitor(&[], at("2030-01-01T00:00:00Z")).await.num_rows(),
        0
    );
}

/// Brief PR1 test: files are never rewritten; an identical write is a no-op.
#[tokio::test]
async fn files_are_never_rewritten() {
    let s = store().await;
    let rows = [vintage(
        IPCA,
        date(2027, 1, 1),
        at("2027-02-10T12:00:00Z"),
        "a",
        0.41,
        false,
    )];
    let first = s.writer.write_macro_vintages(&rows).await.unwrap();
    let ev = event(
        "ibge",
        "ibge:1",
        "IPCA",
        sao_paulo(date(2027, 3, 11), 9),
        at("2027-02-01T00:00:00Z"),
        "v1",
    );
    let ingested = at("2027-02-01T00:00:01Z");
    let calendar = s
        .writer
        .write_econ_calendar(std::slice::from_ref(&ev), ingested)
        .await
        .unwrap();
    let before = parquet_files(&s.root);
    assert_eq!(before.len(), 2);
    // Identical writes land on the same content-addressed files.
    assert_eq!(s.writer.write_macro_vintages(&rows).await.unwrap(), first);
    assert_eq!(
        s.writer
            .write_econ_calendar(std::slice::from_ref(&ev), ingested)
            .await
            .unwrap(),
        calendar
    );
    assert_eq!(parquet_files(&s.root), before);
    // New vintages and versions add files; every earlier file is byte-identical.
    s.write_macro(&[vintage(
        IPCA,
        date(2027, 1, 1),
        at("2027-03-10T12:00:00Z"),
        "b",
        0.44,
        false,
    )])
    .await;
    let mut ev2 = ev.clone();
    ev2.known_at = at("2027-02-02T00:00:00Z");
    ev2.vintage_id = VintageId::new("v2").unwrap();
    ev2.content.status = ReleaseStatus::Tentative;
    s.writer
        .write_econ_calendar(&[ev2], at("2027-02-02T00:00:00Z"))
        .await
        .unwrap();
    let after = parquet_files(&s.root);
    assert_eq!(after.len(), 4);
    for (path, hash) in &before {
        assert_eq!(after.get(path), Some(hash), "{}", path.display());
    }
    // Queries leave the files untouched too.
    let _ = s.vintages(IPCA, at("2030-01-01T00:00:00Z")).await;
    let _ = s.calendar(&[], at("2030-01-01T00:00:00Z")).await;
    let reread = parquet_files(&s.root);
    assert_eq!(reread, after);
}

/// Brief PR1 test: `macro_heads` and `econ_calendar_heads` open no DuckDB (a projection
/// read: no database file appears, and they work where no store exists).
#[tokio::test]
async fn heads_open_no_duckdb() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("parquet");
    let writer = ParquetWriter::new(root.clone());
    // Empty roots: empty heads, no error.
    assert!(writer.macro_heads(&[sid(IPCA)]).await.unwrap().is_empty());
    let ibge = ProviderId::new("ibge").unwrap();
    let feed = CalendarScope::new("feed").unwrap();
    assert!(writer
        .econ_calendar_heads(&ibge, &feed)
        .await
        .unwrap()
        .is_empty());
    writer
        .write_macro_vintages(&[
            vintage(
                IPCA,
                date(2027, 1, 1),
                at("2027-02-10T12:00:00Z"),
                "a",
                0.41,
                false,
            ),
            vintage(
                IPCA,
                date(2027, 1, 1),
                at("2027-03-10T12:00:00Z"),
                "b",
                0.44,
                false,
            ),
            // A tie on known_at: the greater vintage_id is the head (the PIT order).
            vintage(
                IPCA,
                date(2027, 2, 1),
                at("2027-03-10T12:00:00Z"),
                "x",
                0.30,
                true,
            ),
            vintage(
                IPCA,
                date(2027, 2, 1),
                at("2027-03-10T12:00:00Z"),
                "y",
                0.31,
                false,
            ),
            vintage(
                SELIC,
                date(2027, 2, 1),
                at("2027-03-10T12:00:00Z"),
                "z",
                14.25,
                false,
            ),
        ])
        .await
        .unwrap();
    let heads = writer.macro_heads(&[sid(IPCA)]).await.unwrap();
    assert_eq!(heads.len(), 2);
    assert_eq!((heads[0].vintage_id.as_str(), heads[0].value), ("b", 0.44));
    assert_eq!(
        (
            heads[1].vintage_id.as_str(),
            heads[1].value,
            heads[1].is_preliminary
        ),
        ("y", 0.31, false)
    );
    let v1 = event(
        "ibge",
        "ibge:1",
        "IPCA",
        sao_paulo(date(2027, 3, 11), 9),
        at("2027-02-01T00:00:00Z"),
        "v1",
    );
    let mut v2 = v1.clone();
    v2.known_at = at("2027-02-02T00:00:00Z");
    v2.vintage_id = VintageId::new("v2").unwrap();
    v2.content.title = "IPCA (revised title)".to_owned();
    let other = event(
        "ibge",
        "ibge:2",
        "PIB",
        sao_paulo(date(2027, 3, 4), 9),
        at("2027-02-01T00:00:00Z"),
        "v1",
    );
    writer
        .write_econ_calendar(&[v1, other], at("2027-02-01T00:00:00Z"))
        .await
        .unwrap();
    writer
        .write_econ_calendar(&[v2.clone()], at("2027-02-02T00:00:00Z"))
        .await
        .unwrap();
    let heads = writer.econ_calendar_heads(&ibge, &feed).await.unwrap();
    assert_eq!(
        heads
            .iter()
            .map(|h| (h.event_id.as_str(), h.vintage_id.as_str()))
            .collect::<Vec<_>>(),
        [("ibge:1", "v2"), ("ibge:2", "v1")]
    );
    assert_eq!(
        heads[0].content_sha256,
        econ_calendar_content_sha256(&v2.content).unwrap()
    );
    // Another scope of the same provider: none.
    let other_scope = CalendarScope::new("other").unwrap();
    assert!(writer
        .econ_calendar_heads(&ibge, &other_scope)
        .await
        .unwrap()
        .is_empty());
    // Only Parquet files exist anywhere under the temp folder: no database, no WAL.
    let everything = parquet_files(dir.path());
    assert_eq!(everything.len(), 3);
    assert!(everything
        .keys()
        .all(|p| p.extension().is_some_and(|e| e == "parquet")));
}

/// The calendar writer refuses bad batches and writes nothing; the readers refuse an
/// empty window or an inverted range.
#[tokio::test]
async fn calendar_writer_refuses_bad_batches() {
    let s = store().await;
    let ev = event(
        "ibge",
        "ibge:1",
        "IPCA",
        sao_paulo(date(2027, 3, 11), 9),
        at("2027-02-01T00:00:00Z"),
        "v1",
    );
    let us = event(
        "fred_alfred",
        "fred:1",
        "CPI",
        new_york_day(date(2027, 3, 11)),
        at("2027-02-01T00:00:00Z"),
        "v1",
    );
    let mut bad_title = ev.clone();
    bad_title.content.title = " IPCA".to_owned();
    for rows in [vec![], vec![ev.clone(), us], vec![bad_title]] {
        let error = s
            .writer
            .write_econ_calendar(&rows, at("2027-02-02T00:00:00Z"))
            .await
            .unwrap_err();
        assert!(matches!(error, StorageError::InvalidInput(_)), "{error:?}");
    }
    // A row known after its ingestion is refused (no future stamps).
    let error = s
        .writer
        .write_econ_calendar(&[ev], at("2027-01-31T23:59:59Z"))
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::InvalidInput(_)), "{error:?}");
    assert!(parquet_files(&s.root).is_empty());
    let t = at("2027-01-01T00:00:00Z");
    assert!(s
        .store
        .query_econ_calendar_arrow(t, t, &[], t)
        .await
        .is_err());
    assert!(s
        .store
        .query_macro_vintages_arrow(
            &sid(IPCA),
            Some(date(2027, 2, 1)),
            Some(date(2027, 1, 1)),
            t
        )
        .await
        .is_err());
}

/// The calendar picks the latest version first, then filters by window: an event
/// rescheduled out of the window disappears even though its first version was inside;
/// a date-only row overlapping the window edge is kept and leads its day.
#[tokio::test]
async fn calendar_selects_latest_then_filters_window() {
    let s = store().await;
    let v1 = event(
        "ibge",
        "ibge:1",
        "IPCA",
        sao_paulo(date(2027, 3, 11), 9),
        at("2027-02-01T00:00:00Z"),
        "v1",
    );
    let mut v2 = event(
        "ibge",
        "ibge:1",
        "IPCA",
        sao_paulo(date(2027, 5, 11), 9),
        at("2027-02-05T00:00:00Z"),
        "v2",
    );
    v2.change = ChangeKind::Changed;
    let day = event(
        "fred_alfred",
        "fred:1",
        "CPI",
        new_york_day(date(2027, 3, 11)),
        at("2027-02-01T00:00:00Z"),
        "v1",
    );
    s.writer
        .write_econ_calendar(&[v1], at("2027-02-01T00:00:00Z"))
        .await
        .unwrap();
    s.writer
        .write_econ_calendar(&[v2], at("2027-02-05T00:00:00Z"))
        .await
        .unwrap();
    s.writer
        .write_econ_calendar(&[day], at("2027-02-01T00:00:00Z"))
        .await
        .unwrap();
    let march = |as_of| {
        s.store.query_econ_calendar_arrow(
            at("2027-03-11T04:59:59Z"),
            at("2027-04-01T00:00:00Z"),
            &[],
            as_of,
        )
    };
    // Before the reschedule was known: both rows; the date-only row leads.
    let early = march(at("2027-02-02T00:00:00Z")).await.unwrap();
    assert_eq!(text(early.record_batch(), "event_id"), ["fred:1", "ibge:1"]);
    // After: the IBGE event moved to May and leaves the March window.
    let late = march(at("2027-02-06T00:00:00Z")).await.unwrap();
    assert_eq!(text(late.record_batch(), "event_id"), ["fred:1"]);
    // Before any capture: empty.
    let none = march(at("2027-01-01T00:00:00Z")).await.unwrap();
    assert_eq!(none.num_rows(), 0);
}

/// Deterministic pseudo-random numbers (no new dependency).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        ((self.next() << 31) | self.next()) % n
    }
}

/// A random macro history over three series and two observation years: re-captures
/// (identical values), revisions, preliminary prints, `realtime_end` closures, a
/// `known_at` tie and a 1-ns-apart pair.
fn random_macro_history(seed: u64) -> Vec<MacroObservation> {
    let mut rng = Lcg(seed);
    let base = ns(at("2026-01-01T00:00:00Z"));
    let span = ns(at("2028-06-01T00:00:00Z")) - base;
    let mut rows = Vec::new();
    for (s, series) in [IPCA, SELIC, GDP].into_iter().enumerate() {
        for month in [11_i8, 12, 1, 2, 3] {
            let year = if month >= 11 { 2026 } else { 2027 };
            let day = date(year, month, 1);
            let mut value = f64::from(u32::try_from(rng.below(100)).unwrap()) / 10.0;
            for v in 0..=rng.below(4) {
                let known = base + i64::try_from(rng.below(u64::try_from(span).unwrap())).unwrap();
                if rng.below(3) == 0 {
                    value += 0.1; // a revision; otherwise an identical re-capture
                }
                let mut row = vintage(
                    series,
                    day,
                    Timestamp::from_nanosecond(i128::from(known)).unwrap(),
                    &format!("{s}-{month}-{v}"),
                    value,
                    rng.below(4) == 0,
                );
                if rng.below(5) == 0 {
                    row.realtime_end = Some(
                        Timestamp::from_nanosecond(i128::from(
                            known + i64::try_from(rng.below(30 * 86_400_000_000_000)).unwrap() + 1,
                        ))
                        .unwrap(),
                    );
                }
                rows.push(row);
            }
        }
    }
    let tie = rows[0].known_at;
    rows[1].known_at = tie; // a tie
    rows[2].known_at = tie.checked_add(SignedDuration::from_nanos(1)).unwrap();
    rows
}

/// A random calendar history: eight events over two providers, each with up to four
/// versions (content changes, reschedules, identical content).
fn random_calendar_history(seed: u64) -> Vec<ReleaseEventVersion> {
    let mut rng = Lcg(seed ^ 0x5eed);
    let base = ns(at("2026-06-01T00:00:00Z"));
    let span = ns(at("2028-01-01T00:00:00Z")) - base;
    let mut rows = Vec::new();
    for e in 0..8 {
        let provider = if e % 2 == 0 { "ibge" } else { "fred_alfred" };
        for v in 0..=rng.below(4) {
            let known = base + i64::try_from(rng.below(u64::try_from(span).unwrap())).unwrap();
            let day = date(2027, i8::try_from(1 + rng.below(12)).unwrap(), 10);
            let schedule = if provider == "ibge" {
                sao_paulo(day, 9 + i8::try_from(rng.below(3)).unwrap())
            } else {
                new_york_day(day)
            };
            let mut row = event(
                provider,
                &format!("ev{e}"),
                if rng.below(2) == 0 {
                    "Release"
                } else {
                    "Release (r)"
                },
                schedule,
                Timestamp::from_nanosecond(i128::from(known)).unwrap(),
                &format!("v{v}"),
            );
            if rng.below(4) == 0 {
                row.content.status = ReleaseStatus::Tentative;
            }
            row.content.reference_period = (rng.below(2) == 0)
                .then(|| ReferencePeriod::new(date(2026, 12, 1), date(2026, 12, 31)).unwrap());
            rows.push(row);
        }
    }
    rows
}

async fn write_calendar(s: &Store, rows: &[ReleaseEventVersion]) {
    let mut by_provider: BTreeMap<String, Vec<ReleaseEventVersion>> = BTreeMap::new();
    for row in rows {
        by_provider
            .entry(row.key.source_provider.as_str().to_owned())
            .or_default()
            .push(row.clone());
    }
    for rows in by_provider.values() {
        // Several versions per file, so a file mixes visible and future rows.
        for chunk in rows.chunks(5) {
            s.writer
                .write_econ_calendar(chunk, at("2030-01-01T00:00:00Z"))
                .await
                .unwrap();
        }
    }
}

/// Brief PR1 property test (Rule D3): for every `as_of`, deleting every row with
/// `known_at > as_of` gives an identical answer, for all three new readers and (PR2,
/// brief §9) for `query_macro_pit_arrow`. The pruned history is the world as known at
/// `as_of`, so a kept row's `realtime_end` later than `as_of` (a closure nobody knew yet)
/// is dropped from it too: the readers must not reveal it.
#[tokio::test]
async fn deleting_rows_known_after_as_of_changes_nothing() {
    for seed in [1_u64, 7, 42] {
        let macro_rows = random_macro_history(seed);
        let calendar_rows = random_calendar_history(seed);
        let full = store().await;
        full.write_macro(&macro_rows).await;
        write_calendar(&full, &calendar_rows).await;
        let mut as_ofs: BTreeSet<i64> = BTreeSet::new();
        for known in macro_rows
            .iter()
            .map(|r| ns(r.known_at))
            .chain(calendar_rows.iter().map(|r| ns(r.known_at)))
        {
            as_ofs.extend([known - 1, known, known + 1]);
        }
        as_ofs.extend([
            ns(at("2025-01-01T00:00:00Z")),
            ns(at("2031-01-01T00:00:00Z")),
        ]);
        // Every third instant keeps the run time reasonable while covering ties.
        for (index, &as_of_ns) in as_ofs.iter().enumerate() {
            if index % 3 != 0 && index + 1 != as_ofs.len() {
                continue;
            }
            let as_of = Timestamp::from_nanosecond(i128::from(as_of_ns)).unwrap();
            let pruned = store().await;
            let kept: Vec<MacroObservation> = macro_rows
                .iter()
                .filter(|r| ns(r.known_at) <= as_of_ns)
                .map(|r| {
                    let mut r = r.clone();
                    r.realtime_end = r.realtime_end.filter(|end| ns(*end) <= as_of_ns);
                    r
                })
                .collect();
            if !kept.is_empty() {
                pruned.write_macro(&kept).await;
            }
            let kept: Vec<ReleaseEventVersion> = calendar_rows
                .iter()
                .filter(|r| ns(r.known_at) <= as_of_ns)
                .cloned()
                .collect();
            write_calendar(&pruned, &kept).await;
            for series in [IPCA, SELIC, GDP] {
                let a = full.vintages(series, as_of).await;
                let b = pruned.vintages(series, as_of).await;
                assert_eq!(a, b, "vintages, seed {seed}, as_of {as_of}, {series}");
                assert!(stamps(&a, "known_at").iter().all(|&k| k <= as_of_ns));
                for preliminary in [true, false] {
                    let a = full.pit(series, as_of, preliminary).await;
                    let b = pruned.pit(series, as_of, preliminary).await;
                    assert_eq!(a, b, "pit, seed {seed}, as_of {as_of}, {series}");
                    assert!(stamps(&a, "known_at").iter().all(|&k| k <= as_of_ns));
                    let ends = a.column_by_name("realtime_end").unwrap();
                    let ends = ends
                        .as_any()
                        .downcast_ref::<TimestampNanosecondArray>()
                        .unwrap();
                    assert!(ends.iter().flatten().all(|e| e <= as_of_ns));
                }
            }
            let a = full.monitor(&[IPCA, SELIC, GDP], as_of).await;
            let b = pruned.monitor(&[IPCA, SELIC, GDP], as_of).await;
            assert_eq!(a, b, "monitor, seed {seed}, as_of {as_of}");
            assert!(stamps(&a, "known_at").iter().all(|&k| k <= as_of_ns));
            for regions in [vec![], vec![CalendarRegion::Br]] {
                let a = full.calendar(&regions, as_of).await;
                let b = pruned.calendar(&regions, as_of).await;
                assert_eq!(a, b, "calendar, seed {seed}, as_of {as_of}");
                assert!(stamps(&a, "known_at").iter().all(|&k| k <= as_of_ns));
            }
        }
    }
}
