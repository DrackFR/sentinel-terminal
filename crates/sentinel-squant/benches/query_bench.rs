//! SQQ compile benchmark (SPEC-0015 §5): text → `CompiledQuery` for a 20-stage query with
//! `group by`, two `ts.*` reducers, a pair statistic, `of(...)`, per-field parameters and an
//! `options` stage. Budget: p95 < 2 ms. Also measures the cached registry export.
//!
//! Criterion reports mean/median; the p95 over 2,000 timed compilations is printed as
//! `query_compile_20_stage_p95_ms` for the handoff, with the compiler-worker round trip
//! measured separately (an empty text fails at once on the worker) and, for comparison,
//! the per-compile 16 MiB thread spawn of the previous design.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use criterion::{criterion_group, Criterion};
use sentinel_squant::catalog::{functions_registry_json, DatasetProbe};
use sentinel_squant::query::{compile_text, COMPILER_STACK_BYTES};

const QUERY: &str = "universe screen(members(\"IDX:IBOV\"), mkt.market_cap(currency = \"USD\") > 1bn) \
| let r = px.return \
| let b = ts.beta(r, of(\"FIGI:BBG00SQBNCH5\", px.return), 252B) \
| let vol = ts.std(r, 63B) \
| let mom = ts.avg(r, 1Y) \
| let size = log(mkt.market_cap) \
| let val = xs.zscore(val.pe) \
| where vol > 0 \
| where b between -3 and 3 \
| where ref.currency in (\"BRL\", \"USD\") \
| group by s = ref.sector \
| select beta = xs.avg(b), vol_med = xs.median(vol) \
| select mom_avg = xs.wavg(mom, mkt.market_cap(currency = \"USD\")), n = xs.count(px.volume(scale = k)) \
| select size_q = xs.quantile(size, 0.5), val_avg = xs.avg(val) \
| dates -2Y..0D freq M \
| as_of 2026-12-04T21:00:00Z adjust total_return \
| order beta desc \
| limit 20 \
| shape long \
| options nulls = drop_empty_rows, date_format = timestamp";

fn probe() -> DatasetProbe {
    DatasetProbe::all_present()
}

/// p50 / p95 / mean (ms) of `n` timed runs of `f` after 200 warm-up runs.
fn timed(n: usize, f: &dyn Fn()) -> (f64, f64, f64) {
    for _ in 0..200 {
        f();
    }
    let mut samples: Vec<f64> = (0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    (samples[n / 2], samples[(n * 95) / 100], mean)
}

fn report() {
    let probe = probe();
    let root = Path::new("/sentinel/data/parquet");
    // Whole compile: hop to the long-lived compiler worker + parse + validate + type check +
    // plan + SQL text.
    let (p50, p95, mean) = timed(2_000, &|| {
        black_box(compile_text(black_box(QUERY), &probe, root).unwrap());
    });
    // The hop alone: the same call on an empty text, which fails in the lexer/parser in
    // about a microsecond on the worker, so its time is the round trip to the worker.
    let (h50, h95, hmean) = timed(2_000, &|| {
        black_box(compile_text(black_box(""), &probe, root).unwrap_err());
    });
    // For comparison, the previous design: a fresh 16 MiB thread per compile (spawn + join).
    let (s50, s95, smean) = timed(2_000, &|| {
        std::thread::scope(|sc| {
            std::thread::Builder::new()
                .stack_size(COMPILER_STACK_BYTES)
                .spawn_scoped(sc, || black_box(1u8))
                .unwrap()
                .join()
                .unwrap();
        });
    });
    println!("query_compile_20_stage_p95_ms = {p95:.4} (budget < 2.0 ms)");
    println!("query_compile_20_stage_ms p50 {p50:.4} p95 {p95:.4} mean {mean:.4}");
    println!("compiler_worker_hop_ms p50 {h50:.4} p95 {h95:.4} mean {hmean:.4}");
    println!(
        "inner_compile_ms (whole - hop) p50 {:.4} p95 {:.4} mean {:.4}",
        p50 - h50,
        p95 - h95,
        mean - hmean
    );
    println!("old_per_compile_16mib_spawn_join_ms p50 {s50:.4} p95 {s95:.4} mean {smean:.4}");
}

fn bench(c: &mut Criterion) {
    let probe = probe();
    let root = Path::new("/sentinel/data/parquet");
    assert_eq!(
        QUERY.matches(" | ").count() + 1,
        20,
        "the bench query has 20 stages"
    );
    c.bench_function("query_compile_20_stage", |b| {
        b.iter(|| compile_text(black_box(QUERY), &probe, root).unwrap())
    });
    c.bench_function("catalog_functions_registry_json_cached", |b| {
        b.iter(|| black_box(functions_registry_json()).len())
    });
}

criterion_group!(benches, bench);

fn main() {
    benches();
    Criterion::default().configure_from_args().final_summary();
    report();
}
