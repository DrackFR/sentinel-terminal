//! Rust-side contract tests of read-only storage, scratch isolation and the mandatory
//! `as_of_date` contract, executed inside real sandboxed workers (SPEC-0009 §4.3, §4.10, §7).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::path::Path;
use std::sync::Arc;

use arrow_array::{
    Array, ArrayRef, BooleanArray, Date32Array, FixedSizeBinaryArray, Float64Array, Int64Array,
    RecordBatch, StringArray,
};
use arrow_schema::{DataType, Field, Schema};
use common::{limits, run, Ctx};
use sentinel_squant::{JobExit, SQuantError};

const CPI: &str = "FRED:CPIAUCSL";

fn ns(ts: &str) -> i64 {
    i64::try_from(ts.parse::<jiff::Timestamp>().unwrap().as_nanosecond()).unwrap()
}

/// Writes ALFRED-style CPI vintages exactly as `sentinel-storage` lays them out.
fn write_macro_fixture(parquet_root: &Path) {
    let dir = parquet_root
        .join("macro_pit_vintages")
        .join("asset_class=MAC")
        .join("region=UNKNOWN")
        .join("year=2024");
    std::fs::create_dir_all(&dir).unwrap();
    // 2024-01 CPI: first print 2024-02-13 13:30Z (308.417), revised 2024-03-12 12:30Z (308.900).
    let known = [ns("2024-02-13T13:30:00Z"), ns("2024-03-12T12:30:00Z")];
    let jan = 19_723; // 2024-01-01 as days since epoch
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(vec![CPI, CPI])),
        Arc::new(Date32Array::from(vec![jan, jan])),
        Arc::new(Int64Array::from(known.to_vec())),
        Arc::new(Int64Array::from(vec![None::<i64>, None])),
        Arc::new(StringArray::from(vec!["2024-02-13", "2024-03-12"])),
        Arc::new(Float64Array::from(vec![308.417, 308.900])),
        Arc::new(BooleanArray::from(vec![false, false])),
        Arc::new(StringArray::from(vec!["alfred", "alfred"])),
        Arc::new(
            FixedSizeBinaryArray::try_from_iter(vec![[1u8; 32], [2u8; 32]].into_iter()).unwrap(),
        ),
    ];
    let schema = Schema::new(vec![
        Field::new("series_id", DataType::Utf8, false),
        Field::new("observation_date", DataType::Date32, false),
        Field::new("known_at", DataType::Int64, false),
        Field::new("realtime_end", DataType::Int64, true),
        Field::new("vintage_id", DataType::Utf8, false),
        Field::new("value", DataType::Float64, false),
        Field::new("is_preliminary", DataType::Boolean, false),
        Field::new("source_provider", DataType::Utf8, false),
        Field::new("snapshot_sha256", DataType::FixedSizeBinary(32), true),
    ]);
    let batch = RecordBatch::try_new(Arc::new(schema), columns).unwrap();
    let file = std::fs::File::create(dir.join("cpi.parquet")).unwrap();
    let mut writer = parquet::arrow::ArrowWriter::try_new(file, batch.schema(), None).unwrap();
    writer.write(&batch).unwrap();
    writer.close().unwrap();
}

const STORAGE_JOBS: &str = r#"
from datetime import date, datetime, timezone
import pyarrow as pa
import squant as sq
from squant._runtime import job

def macro_without_as_of():
    sq.macro("FRED:CPIAUCSL")

def prices_without_adjustment():
    sq.prices("BBG000BLNNH6", as_of_date=date(2024, 3, 1))

def cpi(as_of):
    t = sq.macro("FRED:CPIAUCSL", as_of_date=datetime.fromisoformat(as_of))
    job.context().emit("cpi", t)

def write_production():
    sq.readonly_connection().execute("INSERT INTO quotes VALUES (2, 11.0)")

def update_production():
    sq.readonly_connection().execute("UPDATE quotes SET px = 0")

def write_scratch():
    import os
    import duckdb
    con = sq.scratch()
    # §4.10 A2-r4: production is never attached; production data comes only through pit_*.
    databases = {r[0] for r in con.execute("SELECT database_name FROM duckdb_databases()").fetchall()}
    assert "prod" not in databases, databases
    prod = os.environ["SENTINEL_READONLY_DUCKDB"].replace("'", "''")
    for statement in (f"ATTACH '{prod}' AS p", f"ATTACH '{prod}' AS p (READ_ONLY)"):
        try:
            con.execute(statement)
        except duckdb.PermissionException:
            pass
        else:
            raise AssertionError("the production file must not be attachable: " + statement)
    con.execute("CREATE OR REPLACE TABLE feat AS SELECT 1 AS id, 21.0 AS px2")
    rows = con.execute("SELECT px2 FROM feat").fetchall()
    job.context().emit("rows", pa.table({"px2": [r[0] for r in rows]}))

def fill_scratch():
    con = sq.scratch()
    con.execute("CREATE TABLE IF NOT EXISTS big (s VARCHAR)")
    for _ in range(200):
        con.execute("INSERT INTO big SELECT repeat('x', 1000) || i FROM range(2000) t(i)")
"#;

fn error_kind(exit: &JobExit) -> &str {
    match exit {
        JobExit::Error { kind, .. } => kind,
        other => panic!("expected an error exit, got {other:?}"),
    }
}

fn values(batch: &RecordBatch) -> Vec<f64> {
    batch
        .column_by_name("value")
        .unwrap()
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap()
        .values()
        .to_vec()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn as_of_contract_and_no_future_vintage_leak() {
    let shared = require_env!();
    let tmp_parquet = tempfile::tempdir().unwrap();
    write_macro_fixture(tmp_parquet.path());
    let parquet_root = tmp_parquet.path().to_path_buf();
    let ctx = Ctx::new(shared, |c| c.parquet_root = Some(parquet_root));
    let project = ctx.project("pit", &[("storagejobs.py", STORAGE_JOBS)]);
    let pool = ctx.pool("interactive", limits(512, 30_000, 1));

    let out = run(
        &pool,
        ctx.call(&project, "storagejobs", "macro_without_as_of"),
    )
    .await;
    assert_eq!(error_kind(&out.exit), "TypeError");
    let out = run(
        &pool,
        ctx.call(&project, "storagejobs", "prices_without_adjustment"),
    )
    .await;
    assert_eq!(error_kind(&out.exit), "TypeError");

    let cpi = |as_of: &str| {
        let mut spec = ctx.call(&project, "storagejobs", "cpi");
        spec.args_json = format!("{{\"as_of\": \"{as_of}\"}}").into_bytes();
        spec
    };
    let before = run(&pool, cpi("2024-02-13T13:29:59+00:00")).await;
    before.assert_ok();
    assert_eq!(before.output("cpi").num_rows(), 0);
    let first = run(&pool, cpi("2024-03-01T00:00:00+00:00")).await;
    first.assert_ok();
    assert_eq!(
        values(&first.output("cpi")),
        [308.417],
        "future vintage leaked"
    );
    let revised = run(&pool, cpi("2024-03-12T12:30:00+00:00")).await;
    revised.assert_ok();
    let batch = revised.output("cpi");
    assert_eq!(values(&batch), [308.900]);
    assert_eq!(
        batch.schema(),
        Arc::new(sentinel_core::macro_pit_arrow_schema())
    );
}

fn create_production_db(ctx: &Ctx, path: &Path) {
    let out = common::host_python(
        &ctx.shared.env,
        &format!(
            "import duckdb; c = duckdb.connect(r'{}'); c.execute('CREATE TABLE quotes AS SELECT 1 AS id, 10.5 AS px'); c.close()",
            path.display()
        ),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn production_is_read_only_scratch_is_writable_and_quota_enforced() {
    let shared = require_env!();
    let tmp_db = tempfile::tempdir().unwrap();
    let prod = tmp_db.path().join("production.duckdb");
    let prod_for_config = prod.clone();
    let ctx = Ctx::new(shared, |c| {
        c.readonly_duckdb = Some(prod_for_config);
        c.scratch_quota_mb = 1;
    });
    create_production_db(&ctx, &prod);
    let project = ctx.project("lab", &[("storagejobs.py", STORAGE_JOBS)]);
    let pool = ctx.pool("interactive", limits(512, 60_000, 1));

    for function in ["write_production", "update_production"] {
        let out = run(&pool, ctx.call(&project, "storagejobs", function)).await;
        match &out.exit {
            JobExit::Error { kind, message } => {
                assert_eq!(kind, "InvalidInputException", "{message}");
                assert!(message.contains("read-only"), "{message}");
            }
            other => panic!("production write must fail, got {other:?}"),
        }
    }

    let out = run(&pool, ctx.call(&project, "storagejobs", "write_scratch")).await;
    out.assert_ok();
    assert_eq!(out.output("rows").num_rows(), 1);

    let out = run(&pool, ctx.call(&project, "storagejobs", "fill_scratch")).await;
    assert_eq!(error_kind(&out.exit), "ScratchQuotaExceeded");
    // Once over quota, the host refuses to dispatch further jobs of that project.
    assert!(matches!(
        pool.submit(ctx.call(&project, "storagejobs", "write_scratch"))
            .await,
        Err(SQuantError::ScratchQuotaExceeded {
            quota_bytes: 1_048_576,
            ..
        })
    ));
}
