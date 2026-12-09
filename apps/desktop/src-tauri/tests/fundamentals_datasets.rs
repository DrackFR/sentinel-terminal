//! Vertical slice 2, PR2: `fetch_dataset_arrow` serves `ref.profile`, `ref.snapshot` and
//! `fa.statements` from host-written fundamentals datasets (written here by test code
//! standing in for the host's single writer), point in time at `asOfUtc` (Rule D3).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use arrow_array::builder::{
    Date32Builder, FixedSizeBinaryBuilder, Float64Builder, Int32Builder, StringBuilder,
    TimestampNanosecondBuilder,
};
use arrow_array::{Array, ArrayRef, Float64Array, RecordBatch, StringArray, UInt8Array};
use common::app::{state_with_storage, Harness};
use common::figi;
use jiff::civil::date;
use jiff::Timestamp;
use sentinel_core::fundamentals::arrow::epoch_days;
use sentinel_core::fundamentals::{
    company_profiles_schema, fundamental_facts_schema, issuer_links_schema, IssuerId,
};
use sentinel_core::{Figi, SecCik};
use sentinel_desktop_lib::arrow_ipc::decode_stream;
use serde_json::json;

const CIK: &str = "0001234567";
const REVENUE: &str = "RevenueFromContractWithCustomerExcludingAssessedTax";

fn ns(s: &str) -> i64 {
    i64::try_from(s.parse::<Timestamp>().unwrap().as_nanosecond()).unwrap()
}

fn issuer() -> IssuerId {
    IssuerId::SecCik(SecCik::parse(CIK).unwrap())
}

fn texts(values: &[Option<&str>]) -> ArrayRef {
    Arc::new(StringArray::from(values.to_vec()))
}

fn stamps(values: &[i64]) -> ArrayRef {
    let mut b = TimestampNanosecondBuilder::new().with_timezone("UTC");
    for v in values {
        b.append_value(*v);
    }
    Arc::new(b.finish())
}

fn shas(n: usize) -> ArrayRef {
    let mut b = FixedSizeBinaryBuilder::new(32);
    for i in 0..n {
        b.append_value([u8::try_from(i % 256).unwrap(); 32])
            .unwrap();
    }
    Arc::new(b.finish())
}

/// One fiscal-year revenue fact per year `FY2019..=FY2025` (calendar fiscal years), each
/// from its own 10-K known on March 1 of the next year.
fn facts_batch() -> RecordBatch {
    let years: Vec<i16> = (2019..=2025).collect();
    let n = years.len();
    let mut start = Date32Builder::new();
    let mut end = Date32Builder::new();
    let mut fy = Int32Builder::new();
    let mut value = Float64Builder::new();
    let (mut accn, mut known) = (Vec::new(), Vec::new());
    for (i, y) in years.iter().enumerate() {
        start.append_value(epoch_days(date(*y, 1, 1)));
        end.append_value(epoch_days(date(*y, 12, 31)));
        fy.append_value(i32::from(*y));
        value.append_value(100.0e9 + 10.0e9 * f64::from(u32::try_from(i).unwrap()));
        accn.push(format!("0001234567-{:02}-000001", (y + 1) % 100));
        known.push(ns(&format!("{}-03-01T21:00:00Z", y + 1)));
    }
    let accn_ref: Vec<Option<&str>> = accn.iter().map(|a| Some(a.as_str())).collect();
    let all = |v: &str| texts(&vec![Some(v); n]);
    let none = || texts(&vec![None; n]);
    let mut fp = StringBuilder::new();
    for _ in 0..n {
        fp.append_value("FY");
    }
    let columns: Vec<ArrayRef> = vec![
        all("sec_cik"),
        all(CIK),
        all("sec_edgar"),
        all("10-K"),
        texts(&accn_ref),
        all("us-gaap"),
        all(REVENUE),
        none(),
        none(),
        none(),
        none(),
        all("USD"),
        Arc::new(start.finish()),
        Arc::new(end.finish()),
        Arc::new(fy.finish()),
        Arc::new(fp.finish()),
        Arc::new(value.finish()),
        texts(&accn_ref),
        stamps(&known),
        stamps(&known),
        all("source_instant"),
        stamps(&vec![ns("2026-03-04T12:00:00Z"); n]),
        shas(n),
        shas(n),
    ];
    RecordBatch::try_new(Arc::new(fundamental_facts_schema()), columns).unwrap()
}

fn link_batch(f: &Figi) -> RecordBatch {
    let columns: Vec<ArrayRef> = vec![
        texts(&[Some(f.as_str())]),
        texts(&[Some("SYNF")]),
        texts(&[Some("US")]),
        texts(&[Some("XNAS")]),
        texts(&[None]),
        texts(&[Some("sec_cik")]),
        texts(&[Some(CIK)]),
        texts(&[None]),
        texts(&[Some("sec_edgar")]),
        stamps(&[ns("2026-02-01T00:00:00Z")]),
        texts(&[Some("capture_time")]),
    ];
    RecordBatch::try_new(Arc::new(issuer_links_schema()), columns).unwrap()
}

fn profile_batch() -> RecordBatch {
    let mut month = Int32Builder::new();
    month.append_value(12);
    let columns: Vec<ArrayRef> = vec![
        texts(&[Some("sec_cik")]),
        texts(&[Some(CIK)]),
        texts(&[Some("Synthetic Filer Corp")]),
        texts(&[Some("1 SYNTHETIC WAY, TESTVILLE, CA 90000")]),
        texts(&[None]),
        texts(&[Some("Electronic Computers")]),
        texts(&[Some("3571")]),
        Arc::new(month.finish()),
        texts(&[Some("sec_edgar")]),
        stamps(&[ns("2026-03-04T12:00:00Z")]),
        texts(&[Some("capture_time")]),
        stamps(&[ns("2026-03-04T12:00:00Z")]),
        shas(1),
    ];
    RecordBatch::try_new(Arc::new(company_profiles_schema()), columns).unwrap()
}

fn seed(root: &std::path::Path, f: &Figi) {
    // SPEC-0003 A3 W1: test code may stand in for the host's single writer.
    #[allow(clippy::disallowed_methods)]
    let writer = sentinel_storage::ParquetWriter::new(
        sentinel_storage::StorageConfig::new(root).parquet_root,
    );
    let at = "2026-03-04T12:00:01Z".parse().unwrap();
    tauri::async_runtime::block_on(async {
        writer
            .write_issuer_links(f, link_batch(f), at)
            .await
            .unwrap();
        writer
            .write_company_profiles(&issuer(), profile_batch(), at)
            .await
            .unwrap();
        writer
            .write_fundamental_facts(&issuer(), facts_batch(), at)
            .await
            .unwrap();
    });
}

fn fetch(
    h: &Harness,
    dataset: &str,
    key: &Figi,
    params: serde_json::Value,
    as_of: Option<&str>,
) -> Result<RecordBatch, serde_json::Value> {
    let bytes = h.invoke_raw(
        "fetch_dataset_arrow",
        json!({ "args": { "dataset": dataset, "key": key.as_str(), "params": params,
            "asOfUtc": as_of } }),
    )?;
    let batches = decode_stream(&bytes).unwrap();
    assert_eq!(batches.len(), 1);
    Ok(batches.into_iter().next().unwrap())
}

fn col<'a, T: 'static>(b: &'a RecordBatch, name: &str) -> &'a T {
    b.column_by_name(name)
        .unwrap()
        .as_any()
        .downcast_ref::<T>()
        .unwrap()
}

#[test]
fn served_datasets_read_the_host_written_fundamentals_point_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let f = figi(21);
    let income = json!({"statement": "income", "freq": "annual"});
    // Before a sync: NotReady, so the widgets keep their demo fallback.
    let err = fetch(
        &h,
        "fa.statements",
        &f,
        income.clone(),
        Some("2026-06-01T00:00:00Z"),
    )
    .unwrap_err();
    assert_eq!(err["kind"], "not_ready", "{err}");
    seed(dir.path(), &f);

    // fa.statements: the 5 newest fiscal years, oldest first, revenue as stored.
    let b = fetch(
        &h,
        "fa.statements",
        &f,
        income.clone(),
        Some("2026-06-01T00:00:00Z"),
    )
    .unwrap();
    let (lines, labels, values) = (
        col::<StringArray>(&b, "line_id"),
        col::<StringArray>(&b, "period_label"),
        col::<Float64Array>(&b, "value"),
    );
    let revenue: Vec<(String, f64)> = (0..b.num_rows())
        .filter(|&i| lines.value(i) == "revenue")
        .map(|i| (labels.value(i).to_owned(), values.value(i)))
        .collect();
    assert_eq!(
        revenue.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
        ["FY2021", "FY2022", "FY2023", "FY2024", "FY2025"]
    );
    assert_eq!(revenue[4].1, 160.0e9);

    // D3: one second before FY2025's 10-K, that column does not exist yet.
    let b = fetch(
        &h,
        "fa.statements",
        &f,
        income,
        Some("2026-03-01T20:59:59Z"),
    )
    .unwrap();
    let labels = col::<StringArray>(&b, "period_label");
    assert!((0..b.num_rows()).all(|i| labels.value(i) != "FY2025"));

    // ref.profile: identity from the link and the profile.
    let p = fetch(
        &h,
        "ref.profile",
        &f,
        json!({}),
        Some("2026-06-01T00:00:00Z"),
    )
    .unwrap();
    assert_eq!(p.num_rows(), 1);
    assert_eq!(
        col::<StringArray>(&p, "name").value(0),
        "Synthetic Filer Corp"
    );
    assert_eq!(col::<StringArray>(&p, "cik").value(0), CIK);
    assert_eq!(col::<StringArray>(&p, "currency").value(0), "USD");
    assert_eq!(col::<StringArray>(&p, "exchange_mic").value(0), "XNAS");
    assert_eq!(
        col::<StringArray>(&p, "sector").value(0),
        "Electronic Computers"
    );
    assert_eq!(col::<UInt8Array>(&p, "fiscal_year_end_month").value(0), 12);
    assert!(col::<StringArray>(&p, "ceo").is_null(0));
    // The profile is unknown before its capture (the link is known since February).
    let err = fetch(
        &h,
        "ref.profile",
        &f,
        json!({}),
        Some("2026-03-04T11:59:59Z"),
    )
    .unwrap_err();
    assert_eq!(err["kind"], "not_ready");

    // ref.snapshot: one row per field, in the ref.snapshot schema.
    let s = fetch(
        &h,
        "ref.snapshot",
        &f,
        json!({}),
        Some("2026-06-01T00:00:00Z"),
    )
    .unwrap();
    let fields = col::<StringArray>(&s, "field");
    assert_eq!(
        (0..s.num_rows())
            .map(|i| fields.value(i))
            .collect::<Vec<_>>(),
        [
            "shares_out",
            "revenue_ttm",
            "book_value",
            "net_debt",
            "eps_ttm"
        ]
    );

    // Brief PR2 test: a missing asOfUtc is refused (Rule D3).
    let err = fetch(&h, "ref.snapshot", &f, json!({}), None).unwrap_err();
    assert_eq!(err["kind"], "invalid_argument");
    assert_eq!(err["detail"]["field"], "asOfUtc");
    // Unserved datasets keep the demo fallback.
    let err = fetch(&h, "est.eps", &f, json!({}), Some("2026-06-01T00:00:00Z")).unwrap_err();
    assert_eq!(err["kind"], "not_ready");
}
