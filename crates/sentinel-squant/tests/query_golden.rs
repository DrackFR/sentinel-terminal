//! Golden SQL for the 24 reference queries (SPEC-0015 §7 [M1]).
//!
//! `SQQ_BLESS=1 cargo test -p sentinel-squant --test query_golden` rewrites the goldens;
//! `SQQ_DUMP_DIR=<dir>` additionally writes SQL + parameters + input tables as JSON so the
//! goldens can be validated out-of-band against DuckDB (not committed; M2 owns execution).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use sentinel_squant::query::{InputColumn, InputSource, SqlValue};

fn golden_dir() -> std::path::PathBuf {
    support::fixtures().join("golden")
}

fn params_json(c: &sentinel_squant::query::CompiledQuery) -> String {
    let params: Vec<serde_json::Value> = c
        .params
        .iter()
        .map(|p| {
            let (ty, v) = match &p.value {
                SqlValue::Int64(v) => ("BIGINT", serde_json::json!(v)),
                SqlValue::Float64(v) => ("DOUBLE", serde_json::json!(v)),
                SqlValue::Utf8(v) => ("VARCHAR", serde_json::json!(v)),
                SqlValue::Bool(v) => ("BOOLEAN", serde_json::json!(v)),
                SqlValue::Date(v) => ("DATE", serde_json::json!(v)),
            };
            serde_json::json!({ "index": p.index, "role": p.role, "type": ty, "value": v })
        })
        .collect();
    let inputs: Vec<serde_json::Value> = c
        .inputs
        .iter()
        .map(|t| {
            let source = match &t.source {
                InputSource::Inline(cols) => {
                    let n = cols.first().map_or(0, |c| match c {
                        InputColumn::Int32(v) | InputColumn::Date32(v) => v.len(),
                        InputColumn::Int64(v) => v.len(),
                        InputColumn::Bool(v) => v.len(),
                    });
                    serde_json::json!({ "inline_rows": n })
                }
                InputSource::Portfolios(n) => serde_json::json!({ "portfolios": n }),
                InputSource::Watchlists(n) => serde_json::json!({ "watchlists": n }),
            };
            let cols: Vec<String> = t
                .schema
                .fields()
                .iter()
                .map(|f| format!("{}:{}", f.name(), f.data_type()))
                .collect();
            serde_json::json!({ "name": t.name, "columns": cols, "source": source })
        })
        .collect();
    let out: Vec<String> = c
        .output_schema
        .fields()
        .iter()
        .map(|f| format!("{}:{}", f.name(), f.data_type()))
        .collect();
    let doc = serde_json::json!({
        "query_hash": c.query_hash_hex(),
        "params": params,
        "inputs": inputs,
        "output": out,
        "datasets": c.datasets.iter().map(|d| d.name()).collect::<Vec<_>>(),
    });
    let mut s = serde_json::to_string_pretty(&doc).unwrap();
    s.push('\n');
    s
}

fn dump(dir: &std::path::Path, id: &str, c: &sentinel_squant::query::CompiledQuery) {
    let mut inputs = serde_json::Map::new();
    for t in &c.inputs {
        if let InputSource::Inline(cols) = &t.source {
            let mut m = serde_json::Map::new();
            for (f, col) in t.schema.fields().iter().zip(cols) {
                let v = match col {
                    InputColumn::Int32(v) | InputColumn::Date32(v) => serde_json::json!(v),
                    InputColumn::Int64(v) => serde_json::json!(v),
                    InputColumn::Bool(v) => serde_json::json!(v),
                };
                m.insert(f.name().clone(), v);
            }
            inputs.insert(t.name.to_owned(), serde_json::Value::Object(m));
        }
    }
    let doc = serde_json::json!({
        "id": id,
        "sql": c.sql,
        "params": serde_json::from_str::<serde_json::Value>(&params_json(c)).unwrap()["params"],
        "inputs": inputs,
        "ncols": c.output_schema.fields().len(),
    });
    std::fs::write(
        dir.join(format!("{id}.json")),
        serde_json::to_string(&doc).unwrap(),
    )
    .unwrap();
}

#[test]
fn reference_queries_match_golden_sql() {
    let bless = std::env::var("SQQ_BLESS").is_ok_and(|v| v == "1");
    let dump_dir = std::env::var("SQQ_DUMP_DIR").ok();
    let queries = support::reference_queries();
    assert_eq!(
        queries.len(),
        24,
        "SPEC-0015 §4.6.11 lists 24 reference queries"
    );
    let mut failures = Vec::new();
    for (id, text) in &queries {
        let c = support::compile(text)
            .unwrap_or_else(|e| panic!("{id} failed to compile: {e}\n{text}"));
        let mut sql = c.sql.clone();
        sql.push('\n');
        let params = params_json(&c);
        let sql_path = golden_dir().join(format!("{id}.sql"));
        let par_path = golden_dir().join(format!("{id}.params.json"));
        if bless {
            std::fs::create_dir_all(golden_dir()).unwrap();
            std::fs::write(&sql_path, &sql).unwrap();
            std::fs::write(&par_path, &params).unwrap();
        }
        if let Some(d) = &dump_dir {
            std::fs::create_dir_all(d).unwrap();
            dump(std::path::Path::new(d), id, &c);
        }
        let want_sql = std::fs::read_to_string(&sql_path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        let want_par = std::fs::read_to_string(&par_path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        if want_sql != sql {
            failures.push(format!("{id}: SQL differs from {}", sql_path.display()));
        }
        if want_par != params {
            failures.push(format!("{id}: params differ from {}", par_path.display()));
        }
        // Determinism: a second compilation is byte-identical.
        let again = support::compile(text).unwrap();
        assert_eq!(again.sql, c.sql, "{id}: SQL is not deterministic");
        assert_eq!(again.params, c.params, "{id}: params are not deterministic");
    }
    assert!(
        failures.is_empty(),
        "golden mismatches (run with SQQ_BLESS=1 after review):\n{}",
        failures.join("\n")
    );
    // Out-of-band adjustment parity probes (`pit fixed` = back-adjusted relative to `as_of`),
    // dumped only on request; they run over `adjustment_reference.json`.
    if let Some(d) = &dump_dir {
        let cuts = [
            ("2024-06-28T23:59:59.999999999Z", "2024-06-28"),
            ("2024-09-30T23:59:59.999999999Z", "2024-09-30"),
            ("2024-12-31T21:00:00Z", "2024-12-31"),
        ];
        // Look-ahead probes: the reviewer's portfolio `at=` fixture and FY1 under three
        // query compositions (values compared out-of-band).
        let probes = [
            ("L_port_at", "universe holdings(\"PORT:core_br\", at = 2024-06-30) | select q = member.quantity | dates 2024-04-01..2024-06-28 freq M | as_of 2024-12-31T21:00:00Z"),
            ("L_bar_version", "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close, m = ts.max(px.close, 5B) | dates 2026-11-30..2026-12-04 | as_of 2026-12-04T21:00:00Z adjust raw"),
            ("L_fy1_a", "universe ids(\"FIGI:BBG00SQA0A04\") | select e = est.eps(offset = 1) | as_of 2026-12-04T21:00:00Z"),
            ("L_fy1_b", "universe ids(\"FIGI:BBG00SQA0A04\") | select e = est.eps(offset = 1), r = fa.revenue | as_of 2026-12-04T21:00:00Z"),
            ("L_fy1_c", "universe ids(\"FIGI:BBG00SQA0A04\") | select e = est.eps(offset = 1), q = fa.eps_diluted(period = FQ), c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
        ];
        for (name, t) in probes {
            let c = support::compile(t).unwrap();
            dump(std::path::Path::new(d), name, &c);
        }
        for (cut, date) in cuts {
            for mode in ["split_adjusted", "total_return"] {
                let t = format!(
                    "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close, v = px.volume | dates 2024-01-02..{date} | as_of {cut} pit fixed adjust {mode}"
                );
                let c = support::compile(&t).unwrap();
                dump(std::path::Path::new(d), &format!("P_{mode}_{date}"), &c);
            }
        }
    }
}

#[test]
fn every_golden_shows_pit_predicates() {
    for (id, text) in support::reference_queries() {
        let c = support::compile(&text).unwrap();
        assert!(
            c.sql.contains("<= $1::BIGINT"),
            "{id}: scans must filter known_at <= as_of"
        );
        assert!(
            c.sql.contains("<= f.cut") || c.sql.contains("<= r.cut"),
            "{id}: lookups must filter known_at <= cut-off"
        );
        assert!(
            !c.sql.contains("now()") && !c.sql.contains("current_"),
            "{id}: no clock in SQL"
        );
    }
}

/// Look-ahead / survivorship goldens beyond the 24 reference queries (PR #82 review round 2,
/// N6): committed SQL that the structural PIT check also walks, executed out-of-band.
pub const LOOKAHEAD_GOLDENS: &[(&str, &str)] = &[(
    "L_idx_validity",
    "universe members(\"IDX:IBOVX\") | select k = ref.name | dates 2024-01-31..2024-06-28 freq M | as_of 2024-12-31T21:00:00Z",
)];

#[test]
fn lookahead_goldens_match() {
    let bless = std::env::var("SQQ_BLESS").is_ok_and(|v| v == "1");
    let dump_dir = std::env::var("SQQ_DUMP_DIR").ok();
    for (id, text) in LOOKAHEAD_GOLDENS {
        let c = support::compile(text).unwrap_or_else(|e| panic!("{id}: {e}"));
        let mut sql = c.sql.clone();
        sql.push('\n');
        let params = params_json(&c);
        let sql_path = golden_dir().join(format!("{id}.sql"));
        let par_path = golden_dir().join(format!("{id}.params.json"));
        if bless {
            std::fs::write(&sql_path, &sql).unwrap();
            std::fs::write(&par_path, &params).unwrap();
        }
        if let Some(d) = &dump_dir {
            std::fs::create_dir_all(d).unwrap();
            dump(std::path::Path::new(d), id, &c);
        }
        let want = std::fs::read_to_string(&sql_path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert_eq!(want, sql, "{id}: SQL differs (SQQ_BLESS=1 after review)");
        let want = std::fs::read_to_string(&par_path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert_eq!(want, params, "{id}: params differ");
    }
}
