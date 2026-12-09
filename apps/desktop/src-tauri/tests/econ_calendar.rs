//! Integration tests for `econ_calendar_arrow_bytes` (desktop Arrow view of the stored
//! economic calendar, SPEC-0031 §4.5): verifies `calendar_version` decoding, `display_state`
//! (`upcoming` / `due` / `released` only with non-preliminary first-print evidence / `tentative`),
//! `actual` + `actual_series_id` consistency with both IPCA links, and date-only (TBA) rows.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use arrow_array::{Array, Float64Array, RecordBatch, StringArray, TimestampNanosecondArray};
use jiff::civil::date;
use jiff::Timestamp;
use sentinel_core::econ_calendar::{
    CalendarKnownAtBasis, CalendarRegion, CalendarScope, ChangeKind, KeyStrength, ReferencePeriod,
    ReleaseEventContent, ReleaseEventKey, ReleaseEventVersion, ReleaseKind, ReleaseStatus,
    ScheduledFor, TzName, IBGE_SCOPE,
};
use sentinel_core::{MacroObservation, ProviderId, SeriesId, VintageId};
use sentinel_desktop_lib::arrow_ipc::decode_stream;
use sentinel_desktop_lib::commands::storage::{econ_calendar_arrow_bytes, EconCalendarArrowArgs};
use sentinel_desktop_lib::StorageHandles;
use sentinel_storage::StorageConfig;
use tempfile::TempDir;

const IPCA_MM: &str = "ibge.sidra.1737.63";
const IPCA_12M: &str = "ibge.sidra.1737.2265";
const GDP_QQ: &str = "ibge.sidra.5932.6564";

fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn ns(s: &str) -> i64 {
    i64::try_from(ts(s).as_nanosecond()).unwrap()
}

fn cal_event(
    event_id: &str,
    title: &str,
    ref_period: Option<ReferencePeriod>,
    scheduled_for: ScheduledFor,
    status: ReleaseStatus,
    links: &[&str],
    known_at: &str,
) -> ReleaseEventVersion {
    let mut series_links: Vec<SeriesId> =
        links.iter().map(|s| SeriesId::new(*s).unwrap()).collect();
    series_links.sort();
    series_links.dedup();
    ReleaseEventVersion {
        key: ReleaseEventKey {
            source_provider: ProviderId::new("ibge").unwrap(),
            scope: CalendarScope::new(IBGE_SCOPE).unwrap(),
            source_event_id: event_id.to_owned(),
            strength: KeyStrength::Derived,
        },
        content: ReleaseEventContent {
            region: CalendarRegion::Br,
            authority: "IBGE".to_owned(),
            kind: ReleaseKind::IndicatorRelease,
            title: title.to_owned(),
            reference_period: ref_period,
            scheduled_for,
            status,
            series_links,
            source_sequence: None,
        },
        known_at: ts(known_at),
        change: ChangeKind::Added,
        known_at_basis: CalendarKnownAtBasis::FirstCapture,
        vintage_id: VintageId::new(format!("ecal:{event_id}:v1")).unwrap(),
        snapshot_id: VintageId::new("ecal:ibge:snap:20261201T120000Z").unwrap(),
    }
}

fn obs(
    series_id: &str,
    obs_date: jiff::civil::Date,
    known_at: &str,
    vintage_id: &str,
    value: f64,
    is_preliminary: bool,
) -> MacroObservation {
    MacroObservation {
        series_id: SeriesId::new(series_id).unwrap(),
        observation_date: obs_date,
        known_at: ts(known_at),
        realtime_end: None,
        vintage_id: VintageId::new(vintage_id).unwrap(),
        value,
        is_preliminary,
        source_provider: ProviderId::new("ibge").unwrap(),
        snapshot_sha256: None,
    }
}

#[derive(Debug, PartialEq)]
struct RowView {
    display_state: String,
    precision: String,
    local_wall: Option<String>,
    tz: Option<String>,
    actual: Option<f64>,
    actual_known_at: Option<i64>,
    actual_series_id: Option<String>,
}

fn find_row(batch: &RecordBatch, event_id: &str) -> RowView {
    let str_col = |name: &str| {
        batch
            .column_by_name(name)
            .unwrap()
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
    };
    let ids = str_col("event_id");
    let states = str_col("display_state");
    let precisions = str_col("precision");
    let walls = str_col("local_wall");
    let tzs = str_col("tz");
    let actual_series = str_col("actual_series_id");
    let actuals = batch
        .column_by_name("actual")
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap();
    let actual_at = batch
        .column_by_name("actual_known_at")
        .unwrap()
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    for i in 0..batch.num_rows() {
        if ids.value(i) == event_id {
            return RowView {
                display_state: states.value(i).to_owned(),
                precision: precisions.value(i).to_owned(),
                local_wall: (!walls.is_null(i)).then(|| walls.value(i).to_owned()),
                tz: (!tzs.is_null(i)).then(|| tzs.value(i).to_owned()),
                actual: (!actuals.is_null(i)).then(|| actuals.value(i)),
                actual_known_at: (!actual_at.is_null(i)).then(|| actual_at.value(i)),
                actual_series_id: (!actual_series.is_null(i))
                    .then(|| actual_series.value(i).to_owned()),
            };
        }
    }
    panic!("missing event_id={event_id} in decoded batch");
}

async fn query_view(handles: &StorageHandles, as_of_utc: &str) -> RecordBatch {
    let bytes = econ_calendar_arrow_bytes(
        Ok(handles),
        &EconCalendarArrowArgs {
            from_utc: "2026-11-01T00:00:00Z".to_owned(),
            to_utc: "2027-02-01T00:00:00Z".to_owned(),
            regions: vec!["BR".to_owned()],
            as_of_utc: Some(as_of_utc.to_owned()),
        },
    )
    .await
    .unwrap();
    let batches = decode_stream(&bytes).unwrap();
    assert_eq!(batches.len(), 1);
    batches.into_iter().next().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn econ_calendar_arrow_bytes_enforces_release_evidence_series_alignment_and_tba() {
    let dir = TempDir::new().unwrap();
    let config = StorageConfig::new(dir.path());
    // SPEC-0003 A3 W1: test code may stand in for the host's single writer.
    #[allow(clippy::disallowed_methods)]
    let writer = sentinel_storage::ParquetWriter::new(config.parquet_root.clone());

    let nov = ReferencePeriod::new(date(2026, 11, 1), date(2026, 11, 30)).unwrap();
    let oct = ReferencePeriod::new(date(2026, 10, 1), date(2026, 10, 31)).unwrap();
    let sep = ReferencePeriod::new(date(2026, 9, 1), date(2026, 9, 30)).unwrap();
    let dec = ReferencePeriod::new(date(2026, 12, 1), date(2026, 12, 31)).unwrap();
    let q3 = ReferencePeriod::new(date(2026, 7, 1), date(2026, 9, 30)).unwrap();

    let events = vec![
        // 1. Nov IPCA: both IPCA links (12m + m/m sorted by id) and both non-preliminary prints
        //    stored -> must select catalog-first IPCA m/m (0.18), never 12m (4.46).
        cal_event(
            "ibge:ipca-202611",
            "Índice Nacional de Preços ao Consumidor Amplo",
            Some(nov),
            ScheduledFor::UtcInstant {
                at: ts("2026-12-11T12:00:00Z"),
            },
            ReleaseStatus::Scheduled,
            &[IPCA_12M, IPCA_MM],
            "2026-11-01T12:00:00Z",
        ),
        // 2. Oct IPCA: both IPCA links, but m/m has only a preliminary print while 12m has a
        //    non-preliminary first print -> falls through to 12m (4.63) and sets
        //    actual_series_id = ibge.sidra.1737.2265 so ECAL aligns Prior & unit to 12m.
        cal_event(
            "ibge:ipca-202610-fallback",
            "Índice Nacional de Preços ao Consumidor Amplo",
            Some(oct),
            ScheduledFor::UtcInstant {
                at: ts("2026-11-12T12:00:00Z"),
            },
            ReleaseStatus::Scheduled,
            &[IPCA_12M, IPCA_MM],
            "2026-11-01T12:00:00Z",
        ),
        // 3. Sep IPCA: past schedule where the only print was known BEFORE the schedule (cannot
        //    evidence the release) -> must stay Due, never Released.
        cal_event(
            "ibge:ipca-202609-due",
            "Índice Nacional de Preços ao Consumidor Amplo",
            Some(sep),
            ScheduledFor::UtcInstant {
                at: ts("2026-11-15T12:00:00Z"),
            },
            ReleaseStatus::Scheduled,
            &[IPCA_MM],
            "2026-11-01T12:00:00Z",
        ),
        // 4. Dec IPCA: future release -> Upcoming at 2026-12-11.
        cal_event(
            "ibge:ipca-202612-upcoming",
            "Índice Nacional de Preços ao Consumidor Amplo",
            Some(dec),
            ScheduledFor::UtcInstant {
                at: ts("2027-01-12T12:00:00Z"),
            },
            ReleaseStatus::Scheduled,
            &[IPCA_12M, IPCA_MM],
            "2026-11-01T12:00:00Z",
        ),
        // 5. Date-only (TBA) unlinked row: Upcoming before window_start, Due after window_start.
        cal_event(
            "ibge:pms-tba",
            "Pesquisa Mensal de Serviços",
            Some(nov),
            ScheduledFor::DateOnly {
                date: date(2027, 1, 15),
                tz: TzName::new("America/Sao_Paulo").unwrap(),
                window_start: ts("2027-01-15T03:00:00Z"),
                window_end: ts("2027-01-16T03:00:00Z"),
            },
            ReleaseStatus::Scheduled,
            &[],
            "2026-11-01T12:00:00Z",
        ),
        // 6. Date-only (TBA) linked row: transitions Upcoming -> Due -> Released only once a
        //    non-preliminary first print is visible at/after window_start.
        cal_event(
            "ibge:gdp-tba-linked",
            "Sistema de Contas Nacionais Trimestrais",
            Some(q3),
            ScheduledFor::DateOnly {
                date: date(2026, 12, 4),
                tz: TzName::new("America/Sao_Paulo").unwrap(),
                window_start: ts("2026-12-04T03:00:00Z"),
                window_end: ts("2026-12-05T03:00:00Z"),
            },
            ReleaseStatus::Scheduled,
            &[GDP_QQ],
            "2026-11-01T12:00:00Z",
        ),
        // 7. Tentative row past its schedule without evidence -> Tentative (status decoded).
        cal_event(
            "ibge:tentative",
            "Pesquisa Industrial Mensal",
            None,
            ScheduledFor::UtcInstant {
                at: ts("2026-12-02T12:00:00Z"),
            },
            ReleaseStatus::Tentative,
            &[],
            "2026-11-01T12:00:00Z",
        ),
    ];

    writer
        .write_econ_calendar(&events, ts("2026-12-01T12:00:00Z"))
        .await
        .unwrap();

    let observations = vec![
        // Nov IPCA: BOTH m/m (0.18) and 12m (4.46) released at 12:00Z, plus a later revision
        // of m/m to 0.19 (Actual must remain the first print 0.18!).
        obs(
            IPCA_MM,
            date(2026, 11, 1),
            "2026-12-11T12:00:00Z",
            "ibge-1737-63-off-20261211T120000Z-1",
            0.18,
            false,
        ),
        obs(
            IPCA_MM,
            date(2026, 11, 1),
            "2026-12-11T14:00:00Z",
            "ibge-1737-63-cap-20261211T140000Z-2",
            0.19,
            false,
        ),
        obs(
            IPCA_12M,
            date(2026, 11, 1),
            "2026-12-11T12:00:00Z",
            "ibge-1737-2265-off-20261211T120000Z-1",
            4.46,
            false,
        ),
        // Oct IPCA: m/m is preliminary only (cannot evidence Released); 12m is final (4.63).
        obs(
            IPCA_MM,
            date(2026, 10, 1),
            "2026-11-12T12:00:00Z",
            "ibge-1737-63-pre-20261112T120000Z",
            0.14,
            true,
        ),
        obs(
            IPCA_12M,
            date(2026, 10, 1),
            "2026-11-12T12:00:00Z",
            "ibge-1737-2265-off-20261112T120000Z",
            4.63,
            false,
        ),
        // Sep IPCA: known_at precedes the scheduled instant (cannot evidence the event).
        obs(
            IPCA_MM,
            date(2026, 9, 1),
            "2026-11-15T11:59:59Z",
            "ibge-1737-63-early-20261115",
            0.48,
            false,
        ),
        // Q3 GDP: first print arrives at 12:00Z on the date-only window day (after 03:00Z start).
        obs(
            GDP_QQ,
            date(2026, 7, 1),
            "2026-12-04T12:00:00Z",
            "ibge-5932-6564-off-20261204T120000Z",
            0.90,
            false,
        ),
    ];
    writer.write_macro_vintages(&observations).await.unwrap();

    let handles = StorageHandles::open(&config).await.unwrap();

    // 1. At 2026-12-11T15:00:00Z (after Nov IPCA release and its 14:00Z revision):
    let batch = query_view(&handles, "2026-12-11T15:00:00Z").await;

    // Two-IPCA-links case: chooses catalog-first m/m first print (0.18), NOT 12m (4.46) and NOT revision (0.19).
    let ipca_nov = find_row(&batch, "ibge:ipca-202611");
    assert_eq!(ipca_nov.display_state, "released");
    assert_eq!(ipca_nov.actual, Some(0.18));
    assert_eq!(ipca_nov.actual_known_at, Some(ns("2026-12-11T12:00:00Z")));
    assert_eq!(ipca_nov.actual_series_id.as_deref(), Some(IPCA_MM));

    // Fallback when m/m is only preliminary: chooses 12m (4.63) and reports actual_series_id = IPCA_12M.
    let ipca_oct = find_row(&batch, "ibge:ipca-202610-fallback");
    assert_eq!(ipca_oct.display_state, "released");
    assert_eq!(ipca_oct.actual, Some(4.63));
    assert_eq!(ipca_oct.actual_known_at, Some(ns("2026-11-12T12:00:00Z")));
    assert_eq!(ipca_oct.actual_series_id.as_deref(), Some(IPCA_12M));

    // Past schedule whose only print preceded the schedule stays Due.
    let ipca_sep = find_row(&batch, "ibge:ipca-202609-due");
    assert_eq!(ipca_sep.display_state, "due");
    assert_eq!(ipca_sep.actual, None);
    assert_eq!(ipca_sep.actual_known_at, None);
    assert_eq!(ipca_sep.actual_series_id, None);

    // Future release is Upcoming.
    let ipca_dec = find_row(&batch, "ibge:ipca-202612-upcoming");
    assert_eq!(ipca_dec.display_state, "upcoming");
    assert_eq!(ipca_dec.actual, None);
    assert_eq!(ipca_dec.actual_series_id, None);

    // Date-only (TBA) unlinked row before its day is Upcoming with precision=day.
    let pms = find_row(&batch, "ibge:pms-tba");
    assert_eq!(pms.display_state, "upcoming");
    assert_eq!(pms.precision, "day");
    assert_eq!(pms.local_wall.as_deref(), Some("2027-01-15"));
    assert_eq!(pms.tz.as_deref(), Some("America/Sao_Paulo"));
    assert_eq!(pms.actual, None);
    assert_eq!(pms.actual_series_id, None);

    // Date-only (TBA) linked row with a first print after window_start is Released.
    let gdp = find_row(&batch, "ibge:gdp-tba-linked");
    assert_eq!(gdp.display_state, "released");
    assert_eq!(gdp.precision, "day");
    assert_eq!(gdp.actual, Some(0.90));
    assert_eq!(gdp.actual_known_at, Some(ns("2026-12-04T12:00:00Z")));
    assert_eq!(gdp.actual_series_id.as_deref(), Some(GDP_QQ));

    // Tentative status decoded faithfully.
    let tentative = find_row(&batch, "ibge:tentative");
    assert_eq!(tentative.display_state, "tentative");
    assert_eq!(tentative.actual, None);

    // 2. Point-in-time before Nov IPCA release (11:59:59Z): Nov IPCA is Upcoming with no actual.
    let before_ipca = query_view(&handles, "2026-12-11T11:59:59Z").await;
    let ipca_nov_before = find_row(&before_ipca, "ibge:ipca-202611");
    assert_eq!(ipca_nov_before.display_state, "upcoming");
    assert_eq!(ipca_nov_before.actual, None);
    assert_eq!(ipca_nov_before.actual_series_id, None);

    // 3. Date-only (TBA) linked row AFTER window_start (03:00Z) but BEFORE its first print (12:00Z)
    //    must stay Due, and BEFORE window_start (02:59:59Z) must be Upcoming.
    let gdp_before_day = query_view(&handles, "2026-12-04T02:59:59Z").await;
    assert_eq!(
        find_row(&gdp_before_day, "ibge:gdp-tba-linked").display_state,
        "upcoming"
    );
    let gdp_mid_day = query_view(&handles, "2026-12-04T10:00:00Z").await;
    let gdp_due = find_row(&gdp_mid_day, "ibge:gdp-tba-linked");
    assert_eq!(gdp_due.display_state, "due");
    assert_eq!(gdp_due.actual, None);
    assert_eq!(gdp_due.actual_series_id, None);

    // 4. Date-only (TBA) unlinked PMS row after its window_start stays Due, never Released.
    let after_pms = query_view(&handles, "2027-01-15T15:00:00Z").await;
    let pms_due = find_row(&after_pms, "ibge:pms-tba");
    assert_eq!(pms_due.display_state, "due");
    assert_eq!(pms_due.precision, "day");
    assert_eq!(pms_due.actual, None);
    assert_eq!(pms_due.actual_series_id, None);
}
