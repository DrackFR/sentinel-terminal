//! SQuant SQ-2: `squant.query.*` over a temp store. Synthetic fixtures only: bars from a
//! fixed `OhlcvSource` double or written as Parquet by the test, synthetic filer facts and
//! links written through the storage writer (tests are the exempt W1 sites).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_methods)]

mod common;

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use arrow_array::builder::FixedSizeBinaryBuilder;
use arrow_array::{
    Array, ArrayRef, Date32Array, Float64Array, Int32Array, Int64Array, RecordBatch,
    StringArray, TimestampNanosecondArray,
};
use arrow_schema::{DataType, Field, Schema};
use common::*;
use sentinel_core::fundamentals::arrow::{
    epoch_days, fundamental_facts_schema, issuer_links_schema,
};
use sentinel_core::fundamentals::IssuerId;
use sentinel_core::shp1::ClientRole;
use sentinel_core::Figi;
use sentinel_storage::ParquetWriter;
use serde_json::{json, Value};

const NOW: &str = "2026-03-04T12:00:00Z";
const CIK: &str = "0001234567";

fn ns(s: &str) -> i64 {
    i64::try_from(ts(s).as_nanosecond()).unwrap()
}

fn b64_decode(s: &str) -> Vec<u8> {
    let val = |c: u8| -> u32 {
        match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("bad base64"),
        }
    };
    let mut out = Vec::new();
    for chunk in s.as_bytes().chunks(4) {
        let pad = chunk.iter().filter(|&&c| c == b'=').count();
        let mut n = 0u32;
        for &c in chunk {
            n = (n << 6) | if c == b'=' { 0 } else { val(c) };
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    out
}

fn decode(resp: &Value) -> RecordBatch {
    let bytes = b64_decode(resp["arrow_ipc_b64"].as_str().unwrap());
    let reader = arrow_ipc::reader::StreamReader::try_new(std::io::Cursor::new(bytes), None).unwrap();
    let batches: Vec<RecordBatch> = reader.map(Result::unwrap).collect();
    let schema = batches
        .first()
        .map(RecordBatch::schema)
        .unwrap_or_else(|| Arc::new(Schema::empty()));
    arrow_select_concat(&schema, &batches)
}

fn arrow_select_concat(schema: &Arc<Schema>, batches: &[RecordBatch]) -> RecordBatch {
    if batches.len() == 1 {
        return batches[0].clone();
    }
    // The host writes one batch; an empty stream has none.
    assert!(batches.is_empty(), "expected one batch");
    RecordBatch::new_empty(Arc::clone(schema))
}

fn f64_col<'a>(batch: &'a RecordBatch, name: &str) -> &'a Float64Array {
    batch
        .column_by_name(name)
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap()
}

fn str_values(batch: &RecordBatch, idx: usize) -> Vec<String> {
    let col = batch.column(idx);
    let s = arrow_cast_string(col);
    s.into_iter().flatten().collect()
}

fn arrow_cast_string(col: &ArrayRef) -> Vec<Option<String>> {
    if let Some(a) = col.as_any().downcast_ref::<StringArray>() {
        return (0..a.len())
            .map(|i| (!a.is_null(i)).then(|| a.value(i).to_owned()))
            .collect();
    }
    panic!("not a string column: {:?}", col.data_type());
}

async fn run(t: &TestHost, body: Value) -> Value {
    t.handle
        .call(ClientRole::Desktop, "squant.query.run", body)
        .await
        .unwrap()
}

async fn validate(t: &TestHost, text: &str) -> Value {
    t.handle
        .call(
            ClientRole::Desktop,
            "squant.query.validate",
            json!({ "text": text }),
        )
        .await
        .unwrap()
}

/// One stored-layout `raw_ohlcv` file (the columns the storage writer produces).
fn write_bars(root: &Path, figi: &str, rows: &[(i64, f64, i64)]) {
    let dir = root.join("raw_ohlcv/asset_class=EQ/region=BR/year=2026");
    std::fs::create_dir_all(&dir).unwrap();
    let n = rows.len();
    let schema = Schema::new(vec![
        Field::new("timestamp_ns", DataType::Int64, false),
        Field::new("open", DataType::Float64, false),
        Field::new("high", DataType::Float64, false),
        Field::new("low", DataType::Float64, false),
        Field::new("close", DataType::Float64, false),
        Field::new("volume", DataType::Float64, false),
        Field::new("figi", DataType::Utf8, false),
        Field::new("known_at_ns", DataType::Int64, false),
        Field::new("source_provider", DataType::Utf8, false),
        Field::new("captured_at_ns", DataType::Int64, false),
    ]);
    let close: Vec<f64> = rows.iter().map(|r| r.1).collect();
    let cols: Vec<ArrayRef> = vec![
        Arc::new(Int64Array::from(rows.iter().map(|r| r.0).collect::<Vec<_>>())),
        Arc::new(Float64Array::from(close.clone())),
        Arc::new(Float64Array::from(close.clone())),
        Arc::new(Float64Array::from(close.clone())),
        Arc::new(Float64Array::from(close)),
        Arc::new(Float64Array::from(vec![1_000.0; n])),
        Arc::new(StringArray::from(vec![figi; n])),
        Arc::new(Int64Array::from(rows.iter().map(|r| r.2).collect::<Vec<_>>())),
        Arc::new(StringArray::from(vec!["fixture"; n])),
        Arc::new(Int64Array::from(rows.iter().map(|r| r.2).collect::<Vec<_>>())),
    ];
    let batch = RecordBatch::try_new(Arc::new(schema), cols).unwrap();
    write_parquet(&dir.join(format!("{figi}-fixture.parquet")), &batch);
}

fn write_parquet(path: &Path, batch: &RecordBatch) {
    let file = File::create(path).unwrap();
    let mut w = parquet::arrow::ArrowWriter::try_new(file, batch.schema(), None).unwrap();
    w.write(batch).unwrap();
    w.close().unwrap();
}

/// A native §4.3 `index_membership_pit` file (Sentinel has no writer for it).
fn write_index(root: &Path, index: &str, figis: &[&str], known_at: i64) {
    let dir = root.join("index_membership_pit");
    std::fs::create_dir_all(&dir).unwrap();
    let n = figis.len();
    let schema = Schema::new(vec![
        Field::new("index_id", DataType::Utf8, false),
        Field::new("figi", DataType::Utf8, false),
        Field::new("valid_from", DataType::Date32, false),
        Field::new("valid_to", DataType::Date32, true),
        Field::new("known_at", DataType::Int64, false),
    ]);
    let cols: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(vec![index; n])),
        Arc::new(StringArray::from(figis.to_vec())),
        Arc::new(Date32Array::from(vec![epoch_days(d(2020, 1, 1)); n])),
        Arc::new(Date32Array::from(vec![None::<i32>; n])),
        Arc::new(Int64Array::from(vec![known_at; n])),
    ];
    let batch = RecordBatch::try_new(Arc::new(schema), cols).unwrap();
    write_parquet(&dir.join("members.parquet"), &batch);
}

fn sha_col(n: usize, byte: u8) -> ArrayRef {
    let mut b = FixedSizeBinaryBuilder::new(32);
    for _ in 0..n {
        b.append_value([byte; 32]).unwrap();
    }
    Arc::new(b.finish())
}

fn tstamps(v: Vec<i64>) -> ArrayRef {
    Arc::new(TimestampNanosecondArray::from(v).with_timezone("UTC"))
}

/// Synthetic annual revenue facts: `(period_start, period_end, value, vintage, known_at)`.
fn facts_batch(rows: &[(jiff::civil::Date, jiff::civil::Date, f64, &str, &str)]) -> RecordBatch {
    let n = rows.len();
    let s = |v: &str| -> ArrayRef { Arc::new(StringArray::from(vec![v; n])) };
    let known: Vec<i64> = rows.iter().map(|r| ns(r.4)).collect();
    let cols: Vec<ArrayRef> = vec![
        s("sec_cik"),
        s(CIK),
        s("sec_edgar"),
        s("10-K"),
        Arc::new(StringArray::from(rows.iter().map(|r| r.3).collect::<Vec<_>>())),
        s("us-gaap"),
        s("Revenues"),
        Arc::new(StringArray::from(vec![None::<&str>; n])),
        Arc::new(StringArray::from(vec![None::<&str>; n])),
        Arc::new(StringArray::from(vec![None::<&str>; n])),
        Arc::new(StringArray::from(vec![None::<&str>; n])),
        s("USD"),
        Arc::new(Date32Array::from(rows.iter().map(|r| epoch_days(r.0)).collect::<Vec<_>>())),
        Arc::new(Date32Array::from(rows.iter().map(|r| epoch_days(r.1)).collect::<Vec<_>>())),
        Arc::new(Int32Array::from(vec![Some(2024); n])),
        Arc::new(StringArray::from(vec![Some("FY"); n])),
        Arc::new(Float64Array::from(rows.iter().map(|r| r.2).collect::<Vec<_>>())),
        Arc::new(StringArray::from(rows.iter().map(|r| r.3).collect::<Vec<_>>())),
        tstamps(known.clone()),
        tstamps(known.clone()),
        s("official_acceptance"),
        tstamps(known),
        sha_col(n, 1),
        sha_col(n, 2),
    ];
    RecordBatch::try_new(Arc::new(fundamental_facts_schema()), cols).unwrap()
}

fn link_batch(figi: &str, known_at: &str) -> RecordBatch {
    let s = |v: &str| -> ArrayRef { Arc::new(StringArray::from(vec![v])) };
    let cols: Vec<ArrayRef> = vec![
        s(figi),
        s("SYNF"),
        s("US"),
        Arc::new(StringArray::from(vec![None::<&str>])),
        Arc::new(StringArray::from(vec![None::<&str>])),
        s("sec_cik"),
        s(CIK),
        Arc::new(StringArray::from(vec![None::<&str>])),
        s("sec_edgar"),
        tstamps(vec![ns(known_at)]),
        s("capture_time"),
    ];
    RecordBatch::try_new(Arc::new(issuer_links_schema()), cols).unwrap()
}

#[tokio::test]
async fn sqq_unknown_field_fails_validation_with_a_span_and_unsourced_fields_say_so() {
    let t = Setup::new(NOW).boot().await;
    let text = "universe ids(\"FIGI:BBG000B9XRY4\") | select x = px.nope | as_of 2026-03-02T21:00:00Z adjust raw";
    let resp = validate(&t, text).await;
    assert_eq!(resp["ok"], false);
    let e = &resp["errors"][0];
    assert!(e["code"].as_str().unwrap().starts_with('E'), "{e}");
    let (start, end) = (e["start"].as_u64().unwrap() as usize, e["end"].as_u64().unwrap() as usize);
    assert!(text[start..end].contains("px.nope"), "span {start}..{end}: {e}");
    assert_eq!(e["line"], 1);

    // A catalog field Sentinel has no source for.
    let resp = validate(&t, "universe ids(\"FIGI:BBG000B9XRY4\") | select e = fa.ebitda | as_of 2026-03-02T21:00:00Z").await;
    assert_eq!(resp["errors"][0]["code"], "NO_DATA_SOURCE", "{resp}");
    // An optional dataset with no files (estimates).
    let resp = run(&t, json!({"text": "universe ids(\"FIGI:BBG000B9XRY4\") | select e = est.eps | as_of 2026-03-02T21:00:00Z", "ingest": false})).await;
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["errors"][0]["code"], "NO_DATA_SOURCE", "{resp}");

    // The catalogs are served with dataset availability.
    let fields = t
        .handle
        .call(ClientRole::Desktop, "squant.catalog.fields", json!({}))
        .await
        .unwrap();
    assert!(fields["catalog_json"].as_str().unwrap().contains("px.close"));
    let est = fields["datasets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "estimates_pit")
        .unwrap();
    assert_eq!(est["state"], "no_source");
    let funcs = t
        .handle
        .call(ClientRole::Desktop, "squant.catalog.functions", json!({}))
        .await
        .unwrap();
    assert!(funcs["catalog_json"].as_str().unwrap().contains("zscore"));
    // Desktop only.
    assert!(t
        .handle
        .call(ClientRole::Admin, "squant.catalog.fields", json!({}))
        .await
        .is_err());
}

#[tokio::test]
async fn sqq_time_series_over_a_date_range_ingests_missing_bars_on_demand() {
    let mut bars = Vec::new();
    let mut day = d(2026, 2, 2);
    while day <= d(2026, 3, 2) {
        if !matches!(
            day.weekday(),
            jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday
        ) {
            bars.push(bar(day));
        }
        day = day.tomorrow().unwrap();
    }
    let source = FixedSource::new(FIGI_PETR4, bars);
    let t = Setup::new(NOW).source("brapi", source.clone()).boot().await;
    t.unlock_with_key("brapi").await;
    let text = "universe ids(\"FIGI:BBG000B9XRY4\") | select c = px.close | dates 2026-02-02..2026-02-27 | as_of 2026-03-02T21:00:00Z adjust raw";
    let resp = run(
        &t,
        json!({"text": text, "listings": [{"figi": FIGI_PETR4, "ticker": "PETR4", "exchange": "B3"}]}),
    )
    .await;
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(source.calls(), 1, "one on-demand fetch");
    assert_eq!(resp["ingest"][0]["state"], "ready", "{resp}");
    let batch = decode(&resp);
    let closes: Vec<f64> = f64_col(&batch, "c").iter().flatten().collect();
    assert!(closes.len() >= 15, "{} closes", closes.len());
    assert!(closes.iter().all(|&c| (c - 10.5).abs() < 1e-9));
    assert!(batch.num_rows() >= closes.len());

    // Already stored: the second run fetches nothing.
    let again = run(&t, json!({"text": text, "listings": [{"figi": FIGI_PETR4, "ticker": "PETR4", "exchange": "B3"}]})).await;
    assert_eq!(again["ok"], true);
    assert_eq!(again["ingest"][0]["state"], "fresh", "{again}");
    assert_eq!(source.calls(), 1);
}

#[tokio::test]
async fn sqq_cross_sectional_screen_over_index_members() {
    let t = Setup::new(NOW).boot().await;
    let root = t.handle.parquet_root();
    let day = label_ns(d(2026, 3, 2));
    let known = ns("2026-03-02T21:00:00Z");
    write_bars(&root, FIGI_PETR4, &[(day, 10.5, known)]);
    write_bars(&root, FIGI_OTHER, &[(day, 20.0, known)]);
    write_index(&root, "SYNIDX", &[FIGI_PETR4, FIGI_OTHER], ns("2020-01-01T00:00:00Z"));
    let text = "universe screen(members(\"IDX:SYNIDX\"), px.close > 15) | select c = px.close | as_of 2026-03-02T21:00:00Z adjust raw";
    let resp = run(&t, json!({"text": text, "ingest": false})).await;
    assert_eq!(resp["ok"], true, "{resp}");
    let batch = decode(&resp);
    assert_eq!(batch.num_rows(), 1, "{resp}");
    let ids = str_values(&batch, 1);
    assert_eq!(ids, [FIGI_OTHER.to_owned()]);
    assert_eq!(f64_col(&batch, "c").value(0), 20.0);

    // A bar known only after `as_of` is invisible (Rule D3).
    let early = run(&t, json!({"text": text.replace("2026-03-02T21:00:00Z", "2026-03-02T20:00:00Z"), "ingest": false})).await;
    assert_eq!(early["ok"], true, "{early}");
    let batch = decode(&early);
    assert_eq!(batch.num_rows(), 0, "{early}");
}

#[tokio::test]
async fn sqq_point_in_time_fundamentals_never_look_ahead() {
    let t = Setup::new(NOW).boot().await;
    let root = t.handle.parquet_root();
    let writer = ParquetWriter::new(&root);
    let figi = Figi::parse(FIGI_OTHER).unwrap();
    let issuer = IssuerId::parse("sec_cik", CIK).unwrap();
    writer
        .write_issuer_links(&figi, link_batch(FIGI_OTHER, "2024-01-01T00:00:00Z"), ts(NOW))
        .await
        .unwrap();
    let facts = facts_batch(&[
        (d(2023, 10, 1), d(2024, 9, 28), 100.0, "0001234567-24-000120", "2024-11-01T21:00:00Z"),
        (d(2023, 10, 1), d(2024, 9, 28), 101.0, "0001234567-25-000020", "2025-11-01T21:00:00Z"),
    ]);
    writer
        .write_fundamental_facts(&issuer, facts, ts(NOW))
        .await
        .unwrap();
    let at = |as_of: &str| {
        json!({"text": format!("universe ids(\"FIGI:{FIGI_OTHER}\") | select r = fa.revenue(period = FY) | as_of {as_of}"), "ingest": false})
    };
    let value = |resp: &Value| -> Option<f64> {
        assert_eq!(resp["ok"], true, "{resp}");
        let batch = decode(resp);
        assert_eq!(batch.num_rows(), 1, "{resp}");
        let c = f64_col(&batch, "r");
        (!c.is_null(0)).then(|| c.value(0))
    };
    // Before the 10-K was accepted: nothing, even though the value is stored.
    assert_eq!(value(&run(&t, at("2024-10-15T00:00:00Z")).await), None);
    // After the 10-K: the original figure; after the amendment: the restated one.
    assert_eq!(value(&run(&t, at("2024-12-01T00:00:00Z")).await), Some(100.0));
    assert_eq!(value(&run(&t, at("2025-12-01T00:00:00Z")).await), Some(101.0));
    // `as_of` after the host clock is refused (E305 ceiling).
    let future = run(&t, at("2027-01-01T00:00:00Z")).await;
    assert_eq!(future["ok"], false);
    assert_eq!(future["errors"][0]["code"], "E305", "{future}");
}
