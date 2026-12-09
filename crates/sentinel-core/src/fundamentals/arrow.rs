//! Arrow schemas of the three stored fundamentals datasets and of the two served
//! datasets (`fa.statements`, `ref.snapshot`), plus the decoder of stored fact rows.
//!
//! Producers build batches with the **input** schemas below. The storage writer appends
//! [`INGESTED_AT`] and [`ROW_SHA256`] ([`stored_schema`]); readers return the stored
//! schema. Timestamps are `Timestamp(Nanosecond, "UTC")`, dates `Date32`. Column names
//! follow SPEC-0029 `fundamentals_accounts_pit` where they overlap.

use std::sync::Arc;

use arrow_array::{
    Array, Date32Array, FixedSizeBinaryArray, Float64Array, RecordBatch, StringArray,
    TimestampNanosecondArray,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use jiff::civil::{date, Date};
use jiff::{Span, Timestamp};

use super::FundamentalsError;

/// Dataset directory of the issuer facts (`<root>/fundamentals_facts/scheme=…/issuer=…`).
pub const FACTS_DATASET: &str = "fundamentals_facts";
/// Dataset directory of the FIGI → issuer links (`<root>/issuer_links/figi=…`).
pub const ISSUER_LINKS_DATASET: &str = "issuer_links";
/// Dataset directory of the issuer profiles (`<root>/company_profiles/scheme=…/issuer=…`).
pub const COMPANY_PROFILES_DATASET: &str = "company_profiles";
/// Writer-appended ingestion instant (system time, never a knowledge time).
pub const INGESTED_AT: &str = "ingested_at";
/// Writer-appended SHA-256 of the frozen row encoding (SPEC-0029 §4.9): a deterministic
/// tie-breaker, not a security boundary.
pub const ROW_SHA256: &str = "row_sha256";

/// `Timestamp(Nanosecond, "UTC")`.
#[must_use]
pub fn timestamp_type() -> DataType {
    DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()))
}

fn utf8(name: &str, nullable: bool) -> Field {
    Field::new(name, DataType::Utf8, nullable)
}

fn ts(name: &str) -> Field {
    Field::new(name, timestamp_type(), false)
}

fn sha(name: &str) -> Field {
    Field::new(name, DataType::FixedSizeBinary(32), false)
}

/// Input schema of `fundamentals_facts`: one reported value of one concept for one
/// period, with the provenance of the publication that reported it.
///
/// - `source`: `sec_edgar` | `cvm_dados_abertos`; `form`: `10-K`, `10-Q`, `10-K/A`, `DFP`, `ITR`…
/// - `filing_key`: [`super::filing_key_edgar`] / [`super::filing_key_cvm`].
/// - `taxonomy`: `us-gaap`, `ifrs-full`, `dei` (EDGAR) or [`super::lines::CVM_TAXONOMY`].
/// - `concept`: the tag (EDGAR) or the account code (CVM); `concept_label` the CVM
///   account description; `statement` (`BPA`, `BPP`, `DRE`, `DFC_MD`, `DFC_MI`),
///   `consolidation` (`con` | `ind`) and `fact_source` (`own_filing` | `comparative`) are
///   CVM-only.
/// - `known_at` / `known_at_basis`: fixed by [`super::classify`]; `source_known_at` is the
///   connector instant (audit only, never a cutoff).
#[must_use]
pub fn fundamental_facts_schema() -> Schema {
    Schema::new(vec![
        utf8("issuer_scheme", false),
        utf8("issuer_id", false),
        utf8("source", false),
        utf8("form", false),
        utf8("filing_key", false),
        utf8("taxonomy", false),
        utf8("concept", false),
        utf8("concept_label", true),
        utf8("statement", true),
        utf8("consolidation", true),
        utf8("fact_source", true),
        utf8("unit", false),
        Field::new("period_start", DataType::Date32, true),
        Field::new("period_end", DataType::Date32, false),
        Field::new("fiscal_year", DataType::Int32, true),
        utf8("fiscal_period", true),
        Field::new("value", DataType::Float64, false),
        utf8("vintage_id", false),
        ts("source_known_at"),
        ts("known_at"),
        utf8("known_at_basis", false),
        ts("captured_at"),
        sha("filing_content_sha256"),
        sha("payload_sha256"),
    ])
}

/// Input schema of `issuer_links`: a FIGI linked to exactly one issuer (D1), known from
/// the capture of the registry table (`known_at_basis = capture_time`).
#[must_use]
pub fn issuer_links_schema() -> Schema {
    Schema::new(vec![
        utf8("figi", false),
        utf8("ticker", false),
        utf8("exchange_token", false),
        utf8("mic", true),
        utf8("share_class", true),
        utf8("issuer_scheme", false),
        utf8("issuer_id", false),
        utf8("cvm_code", true),
        utf8("source", false),
        ts("known_at"),
        utf8("known_at_basis", false),
    ])
}

/// Input schema of `company_profiles`, written only when `content_sha256` changes.
#[must_use]
pub fn company_profiles_schema() -> Schema {
    Schema::new(vec![
        utf8("issuer_scheme", false),
        utf8("issuer_id", false),
        utf8("name", false),
        utf8("address", true),
        utf8("website", true),
        utf8("sector", true),
        utf8("sic", true),
        Field::new("fiscal_year_end_month", DataType::Int32, true),
        utf8("source", false),
        ts("known_at"),
        utf8("known_at_basis", false),
        ts("captured_at"),
        sha("content_sha256"),
    ])
}

/// The stored schema: `input` plus [`INGESTED_AT`] and [`ROW_SHA256`].
#[must_use]
pub fn stored_schema(input: &Schema) -> Schema {
    let mut fields: Vec<Field> = input.fields().iter().map(|f| f.as_ref().clone()).collect();
    fields.push(ts(INGESTED_AT));
    fields.push(sha(ROW_SHA256));
    Schema::new(fields)
}

/// The served `fa.statements` dataset: one row per (line, period) cell, oldest period
/// first (`period_order` 0). Dates and instants are strings (`YYYY-MM-DD`, RFC 3339 UTC)
/// so the desktop decoder needs no new column type.
#[must_use]
pub fn fa_statement_schema() -> Schema {
    Schema::new(vec![
        utf8("line_id", false),
        utf8("line_label", false),
        Field::new("line_order", DataType::UInt32, false),
        utf8("period_label", false),
        Field::new("period_order", DataType::UInt32, false),
        Field::new("fiscal_year", DataType::UInt16, false),
        utf8("fiscal_period", false),
        utf8("period_end", false),
        Field::new("value", DataType::Float64, true),
        utf8("unit", true),
        utf8("form", true),
        utf8("vintage_id", true),
        utf8("known_at_utc", true),
        utf8("known_at_basis", true),
        utf8("formula", true),
        Field::new("derived", DataType::Boolean, false),
        // Appended last: the connector's publication instant (audit value; never a cutoff).
        utf8("source_known_at_utc", true),
    ])
}

/// The served `ref.snapshot` dataset (`apps/desktop/src/widgets/core/data/datasets.ts`).
#[must_use]
pub fn ref_snapshot_schema() -> Schema {
    Schema::new(vec![
        utf8("figi", false),
        utf8("field", false),
        Field::new("value", DataType::Float64, true),
        utf8("text", true),
        utf8("unit", true),
        utf8("source", false),
        utf8("known_at_utc", true),
        utf8("formula", true),
    ])
}

/// One decoded `fundamentals_facts` row (the columns the domain rules read).
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    pub issuer_scheme: String,
    pub issuer_id: String,
    pub source: String,
    pub form: String,
    pub filing_key: String,
    pub taxonomy: String,
    pub concept: String,
    pub concept_label: Option<String>,
    pub consolidation: Option<String>,
    pub unit: String,
    pub period_start: Option<Date>,
    pub period_end: Date,
    pub value: f64,
    pub vintage_id: String,
    pub known_at: Timestamp,
    pub known_at_basis: String,
    /// The connector's publication instant (audit value), when stored.
    pub source_known_at: Option<Timestamp>,
}

fn column<'a, T: 'static>(
    batch: &'a RecordBatch,
    name: &'static str,
) -> Result<&'a T, FundamentalsError> {
    batch
        .column_by_name(name)
        .and_then(|column| column.as_any().downcast_ref::<T>())
        .ok_or(FundamentalsError::InvalidInput(
            "fact batch is missing a column or has a wrong column type",
        ))
}

fn required(array: &StringArray, row: usize) -> Result<String, FundamentalsError> {
    if array.is_null(row) {
        return Err(FundamentalsError::InvalidInput("null in a required column"));
    }
    Ok(array.value(row).to_owned())
}

fn optional(array: &StringArray, row: usize) -> Option<String> {
    (!array.is_null(row)).then(|| array.value(row).to_owned())
}

/// Decodes stored fact rows (the stored or the input schema; extra columns are ignored).
pub fn facts_from_batch(batch: &RecordBatch) -> Result<Vec<Fact>, FundamentalsError> {
    let text = |name| column::<StringArray>(batch, name);
    let (scheme, id, source, form, filing_key) = (
        text("issuer_scheme")?,
        text("issuer_id")?,
        text("source")?,
        text("form")?,
        text("filing_key")?,
    );
    let (taxonomy, concept, label, consolidation, unit) = (
        text("taxonomy")?,
        text("concept")?,
        text("concept_label")?,
        text("consolidation")?,
        text("unit")?,
    );
    let (vintage, basis) = (text("vintage_id")?, text("known_at_basis")?);
    let start = column::<Date32Array>(batch, "period_start")?;
    let end = column::<Date32Array>(batch, "period_end")?;
    let value = column::<Float64Array>(batch, "value")?;
    let known_at = column::<TimestampNanosecondArray>(batch, "known_at")?;
    let source_known_at = column::<TimestampNanosecondArray>(batch, "source_known_at").ok();
    let mut facts = Vec::with_capacity(batch.num_rows());
    for row in 0..batch.num_rows() {
        if end.is_null(row) || value.is_null(row) || known_at.is_null(row) {
            return Err(FundamentalsError::InvalidInput("null in a required column"));
        }
        facts.push(Fact {
            issuer_scheme: required(scheme, row)?,
            issuer_id: required(id, row)?,
            source: required(source, row)?,
            form: required(form, row)?,
            filing_key: required(filing_key, row)?,
            taxonomy: required(taxonomy, row)?,
            concept: required(concept, row)?,
            concept_label: optional(label, row),
            consolidation: optional(consolidation, row),
            unit: required(unit, row)?,
            period_start: if start.is_null(row) {
                None
            } else {
                Some(date_from_epoch_days(start.value(row))?)
            },
            period_end: date_from_epoch_days(end.value(row))?,
            value: value.value(row),
            vintage_id: required(vintage, row)?,
            known_at: Timestamp::from_nanosecond(i128::from(known_at.value(row)))
                .map_err(|_| FundamentalsError::InvalidInput("known_at out of range"))?,
            known_at_basis: required(basis, row)?,
            source_known_at: source_known_at
                .filter(|a| !a.is_null(row))
                .and_then(|a| Timestamp::from_nanosecond(i128::from(a.value(row))).ok()),
        });
    }
    Ok(facts)
}

/// Content hashes of stored rows, for callers that need them (`filing_content_sha256`).
pub fn sha_column<'a>(
    batch: &'a RecordBatch,
    name: &'static str,
) -> Result<&'a FixedSizeBinaryArray, FundamentalsError> {
    column::<FixedSizeBinaryArray>(batch, name)
}

/// `Date32` epoch days to a civil date.
pub fn date_from_epoch_days(days: i32) -> Result<Date, FundamentalsError> {
    let span = Span::new()
        .try_days(i64::from(days))
        .map_err(|_| FundamentalsError::InvalidInput("Date32 out of range"))?;
    date(1970, 1, 1)
        .checked_add(span)
        .map_err(|_| FundamentalsError::InvalidInput("Date32 out of range"))
}

/// A civil date to `Date32` epoch days.
#[must_use]
pub fn epoch_days(day: Date) -> i32 {
    // The civil date domain is fewer than 7.4 million days wide.
    #[allow(clippy::cast_possible_truncation)]
    let days = day
        .duration_since(date(1970, 1, 1))
        .as_secs()
        .div_euclid(86_400) as i32;
    days
}

/// A schema-checked batch builder shared by the served datasets.
pub(crate) fn batch(
    schema: Schema,
    columns: Vec<arrow_array::ArrayRef>,
) -> Result<RecordBatch, FundamentalsError> {
    Ok(RecordBatch::try_new(Arc::new(schema), columns)?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn epoch_days_round_trip() {
        for day in [date(1970, 1, 1), date(1969, 12, 31), date(2024, 9, 28)] {
            assert_eq!(date_from_epoch_days(epoch_days(day)).unwrap(), day);
        }
        assert_eq!(epoch_days(date(1969, 12, 31)), -1);
    }

    #[test]
    fn stored_schema_appends_the_writer_columns() {
        let stored = stored_schema(&fundamental_facts_schema());
        let names: Vec<_> = stored.fields().iter().map(|f| f.name().clone()).collect();
        assert_eq!(names[names.len() - 2..], [INGESTED_AT, ROW_SHA256]);
        assert_eq!(ref_snapshot_schema().fields().len(), 8);
    }
}
