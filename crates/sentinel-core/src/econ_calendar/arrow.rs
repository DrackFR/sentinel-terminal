//! SPEC-0031 §4.6.1 Arrow contract of `econ_calendar` rows. The field order is frozen.

use std::sync::Arc;

use arrow_array::builder::{ListBuilder, StringBuilder};
use arrow_array::{
    ArrayRef, Date32Array, Int32Array, RecordBatch, StringArray, TimestampNanosecondArray,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use jiff::civil::{date, Date};
use jiff::Timestamp;

use super::{ChangeKind, ReleaseEventVersion, ScheduledFor};
use crate::error::CoreError;

fn utc_ns() -> DataType {
    DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()))
}

/// The `series_links` type: `list<utf8>` (item field `item`, nullable, as
/// `ListBuilder<StringBuilder>` builds it).
#[must_use]
pub fn series_links_type() -> DataType {
    DataType::List(Arc::new(Field::new("item", DataType::Utf8, true)))
}

/// The frozen §4.6.1 schema (23 fields).
#[must_use]
pub fn econ_calendar_arrow_schema() -> Schema {
    let utf8 = |name: &str, nullable| Field::new(name, DataType::Utf8, nullable);
    let ts = |name: &str, nullable| Field::new(name, utc_ns(), nullable);
    let day = |name: &str| Field::new(name, DataType::Date32, true);
    Schema::new(vec![
        utf8("event_id", false),
        utf8("source_provider", false),
        utf8("scope", false),
        utf8("key_strength", false),
        utf8("region", false),
        utf8("authority", false),
        utf8("kind", false),
        utf8("title", false),
        utf8("precision", false),
        ts("scheduled_utc", false),
        ts("window_end_utc", true),
        utf8("local_wall", true),
        utf8("tz", true),
        Field::new("utc_offset_seconds", DataType::Int32, true),
        utf8("status", false),
        utf8("change", false),
        ts("previous_scheduled_utc", true),
        day("reference_start"),
        day("reference_end"),
        Field::new("series_links", series_links_type(), false),
        ts("known_at", false),
        utf8("vintage_id", false),
        utf8("snapshot_id", false),
    ])
}

/// Writer-appended column: SHA-256 of `ReleaseEventContent::canonical_bytes`, the
/// content identity that decides whether a capture is a new version.
pub const CONTENT_SHA256: &str = "content_sha256";
/// Writer-appended column: the ingestion instant.
pub const INGESTED_AT: &str = "ingested_at";
/// Writer-appended column: SHA-256 of the stored row (a deterministic tie-breaker).
pub const ROW_SHA256: &str = "row_sha256";

/// The stored `econ_calendar` schema: the frozen §4.6.1 fields, then
/// [`CONTENT_SHA256`], [`INGESTED_AT`] and [`ROW_SHA256`] (brief §2 "Storage").
#[must_use]
pub fn econ_calendar_stored_schema() -> Schema {
    let mut fields: Vec<Field> = econ_calendar_arrow_schema()
        .fields()
        .iter()
        .map(|f| f.as_ref().clone())
        .collect();
    fields.push(Field::new(
        CONTENT_SHA256,
        DataType::FixedSizeBinary(32),
        false,
    ));
    fields.push(Field::new(INGESTED_AT, utc_ns(), false));
    fields.push(Field::new(ROW_SHA256, DataType::FixedSizeBinary(32), false));
    Schema::new(fields)
}

fn nanos(at: Timestamp) -> Result<i64, CoreError> {
    i64::try_from(at.as_nanosecond()).map_err(|_| CoreError::Arrow("instant outside i64 ns".into()))
}

fn epoch_day(day: Date) -> Result<i32, CoreError> {
    let days = day
        .since(date(1970, 1, 1))
        .map_err(|e| CoreError::Arrow(e.to_string()))?;
    Ok(days.get_days())
}

/// Builds one batch of [`econ_calendar_arrow_schema`] (§4.6.1). `local_wall` is the
/// zoned civil time (`2027-02-10T09:00:00`) or, for a date-only row, the civil date
/// (`2027-02-10`); `scheduled_utc` is the instant or `window_start`. Only reschedules
/// fill `previous_scheduled_utc`.
///
/// # Errors
/// [`CoreError::Arrow`] when an instant is outside the Arrow nanosecond range or the
/// batch cannot be assembled.
pub fn to_record_batch(rows: &[&ReleaseEventVersion]) -> Result<RecordBatch, CoreError> {
    let n = rows.len();
    let mut text: Vec<Vec<Option<String>>> = (0..23).map(|_| Vec::with_capacity(n)).collect();
    let mut scheduled = Vec::with_capacity(n);
    let mut window_end = Vec::with_capacity(n);
    let mut offsets = Vec::with_capacity(n);
    let mut previous = Vec::with_capacity(n);
    let mut ref_start = Vec::with_capacity(n);
    let mut ref_end = Vec::with_capacity(n);
    let mut known = Vec::with_capacity(n);
    let mut links = ListBuilder::new(StringBuilder::new());
    for row in rows {
        let content = &row.content;
        let some = |s: &str| Some(s.to_owned());
        text[0].push(some(&row.key.source_event_id));
        text[1].push(some(row.key.source_provider.as_str()));
        text[2].push(some(row.key.scope.as_str()));
        text[3].push(some(row.key.strength.as_str()));
        text[4].push(some(content.region.arrow_literal()));
        text[5].push(some(&content.authority));
        text[6].push(some(content.kind.as_str()));
        text[7].push(some(&content.title));
        text[8].push(some(content.scheduled_for.precision().as_str()));
        scheduled.push(nanos(content.scheduled_for.sort_instant())?);
        let (end, wall, tz, offset) = match &content.scheduled_for {
            ScheduledFor::UtcInstant { .. } => (None, None, None, None),
            ScheduledFor::ZonedWallTime {
                local,
                tz,
                utc_offset_seconds,
                ..
            } => (
                None,
                Some(local.to_string()),
                Some(tz.as_str().to_owned()),
                Some(*utc_offset_seconds),
            ),
            ScheduledFor::DateOnly {
                date,
                tz,
                window_end,
                ..
            } => (
                Some(nanos(*window_end)?),
                Some(date.to_string()),
                Some(tz.as_str().to_owned()),
                None,
            ),
        };
        window_end.push(end);
        text[11].push(wall);
        text[12].push(tz);
        offsets.push(offset);
        text[14].push(some(content.status.as_str()));
        text[15].push(some(row.change.as_str()));
        previous.push(match &row.change {
            ChangeKind::Rescheduled { previous } => Some(nanos(previous.sort_instant())?),
            _ => None,
        });
        ref_start.push(
            content
                .reference_period
                .map(|p| epoch_day(p.start))
                .transpose()?,
        );
        ref_end.push(
            content
                .reference_period
                .map(|p| epoch_day(p.end))
                .transpose()?,
        );
        for link in &content.series_links {
            links.values().append_value(link.as_str());
        }
        links.append(true);
        known.push(nanos(row.known_at)?);
        text[21].push(some(row.vintage_id.as_str()));
        text[22].push(some(row.snapshot_id.as_str()));
    }
    let strings = |column: &mut Vec<Option<String>>| -> ArrayRef {
        Arc::new(StringArray::from(std::mem::take(column)))
    };
    let stamps = |values: Vec<Option<i64>>| -> ArrayRef {
        Arc::new(TimestampNanosecondArray::from(values).with_timezone("UTC"))
    };
    let columns: Vec<ArrayRef> = vec![
        strings(&mut text[0]),
        strings(&mut text[1]),
        strings(&mut text[2]),
        strings(&mut text[3]),
        strings(&mut text[4]),
        strings(&mut text[5]),
        strings(&mut text[6]),
        strings(&mut text[7]),
        strings(&mut text[8]),
        stamps(scheduled.into_iter().map(Some).collect()),
        stamps(window_end),
        strings(&mut text[11]),
        strings(&mut text[12]),
        Arc::new(Int32Array::from(offsets)),
        strings(&mut text[14]),
        strings(&mut text[15]),
        stamps(previous),
        Arc::new(Date32Array::from(ref_start)),
        Arc::new(Date32Array::from(ref_end)),
        Arc::new(links.finish()),
        stamps(known.into_iter().map(Some).collect()),
        strings(&mut text[21]),
        strings(&mut text[22]),
    ];
    RecordBatch::try_new(Arc::new(econ_calendar_arrow_schema()), columns)
        .map_err(|e| CoreError::Arrow(e.to_string()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use arrow_array::Array;

    use super::super::tests::ipca_event;
    use super::*;

    #[test]
    fn schema_order_is_frozen() {
        let names: Vec<String> = econ_calendar_arrow_schema()
            .fields()
            .iter()
            .map(|f| f.name().clone())
            .collect();
        assert_eq!(
            names,
            [
                "event_id",
                "source_provider",
                "scope",
                "key_strength",
                "region",
                "authority",
                "kind",
                "title",
                "precision",
                "scheduled_utc",
                "window_end_utc",
                "local_wall",
                "tz",
                "utc_offset_seconds",
                "status",
                "change",
                "previous_scheduled_utc",
                "reference_start",
                "reference_end",
                "series_links",
                "known_at",
                "vintage_id",
                "snapshot_id"
            ]
        );
    }

    #[test]
    fn rows_map_to_the_frozen_literals() {
        let ev = ipca_event("2027-01-05T10:00:00Z", Some("ibge.sidra.1737.63"));
        let batch = to_record_batch(&[&ev]).unwrap();
        assert_eq!(batch.num_rows(), 1);
        let text = |name: &str| {
            batch
                .column_by_name(name)
                .unwrap()
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
                .value(0)
                .to_owned()
        };
        assert_eq!(text("region"), "br");
        assert_eq!(text("key_strength"), "derived");
        assert_eq!(text("kind"), "indicator_release");
        assert_eq!(text("precision"), "minute");
        assert_eq!(text("local_wall"), "2027-02-10T09:00:00");
        assert_eq!(text("tz"), "America/Sao_Paulo");
        assert_eq!(text("status"), "scheduled");
        assert_eq!(text("change"), "added");
        let scheduled = batch
            .column_by_name("scheduled_utc")
            .unwrap()
            .as_any()
            .downcast_ref::<TimestampNanosecondArray>()
            .unwrap()
            .value(0);
        assert_eq!(
            i128::from(scheduled),
            "2027-02-10T12:00:00Z"
                .parse::<Timestamp>()
                .unwrap()
                .as_nanosecond()
        );
        assert!(batch.column_by_name("window_end_utc").unwrap().is_null(0));
        assert!(batch
            .column_by_name("previous_scheduled_utc")
            .unwrap()
            .is_null(0));
        assert_eq!(
            to_record_batch(&[]).unwrap().schema().as_ref(),
            &econ_calendar_arrow_schema()
        );
    }
}
