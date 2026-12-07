use duckdb::types::Value;
use jiff::civil::{date, Date};
use sentinel_core::PointInTimeQuery;

/// Shared by standalone PIT reads and joins. Filter the eligible vintages
/// before ranking them, including release type and the observation window.
pub(crate) const SELECTION: &str = "
    SELECT series_id, observation_date, known_at, realtime_end, vintage_id,
           value, is_preliminary, source_provider, snapshot_sha256
    FROM read_parquet(?, hive_partitioning = false) AS macro_pit_vintages
    WHERE series_id = ?
      AND known_at <= ?
      AND (realtime_end IS NULL OR realtime_end > ?)
      AND (? OR NOT is_preliminary)
      AND observation_date BETWEEN (DATE '1970-01-01' + ?::INTEGER)
                               AND (DATE '1970-01-01' + ?::INTEGER)
    QUALIFY ROW_NUMBER() OVER (
        PARTITION BY observation_date ORDER BY known_at DESC, vintage_id DESC
    ) = 1";

pub(crate) fn parameters(files: Value, query: &PointInTimeQuery) -> [Value; 7] {
    let as_of = query.as_of_date.as_nanosecond();
    [
        files,
        Value::Text(query.series_id.as_str().to_owned()),
        Value::HugeInt(as_of),
        Value::HugeInt(as_of),
        Value::Boolean(query.include_preliminary),
        Value::Int(epoch_day(query.start_observation.unwrap_or(Date::MIN))),
        Value::Int(epoch_day(query.end_observation.unwrap_or(Date::MAX))),
    ]
}

pub(crate) fn epoch_day(day: Date) -> i32 {
    // The entire civil date domain is fewer than 7.4 million days wide.
    (day.duration_since(date(1970, 1, 1)).as_secs() / 86_400) as i32
}
