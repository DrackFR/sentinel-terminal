//! `explain`: SQL + PIT predicates + datasets + cut-offs + resolved dates + `let` expansion
//! (Rule D5 provenance, SPEC-0015 §4.8).

use std::fmt::Write as _;

use super::sqlgen::SqlValue;
use super::CompiledQuery;

/// Human/AI readable explanation of a compiled query.
#[must_use]
pub fn explain(c: &CompiledQuery) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "SQQ explain — query_hash {}",
        hex::encode(c.query_hash)
    );
    let _ = writeln!(
        out,
        "catalog {} · registry {}",
        crate::catalog::CATALOG_VERSION,
        crate::catalog::FUNCTIONS_VERSION
    );
    let _ = writeln!(out, "\n-- canonical SQQ\n{}", c.canonical_sqq);
    let _ = writeln!(out, "\n-- point-in-time");
    let _ = writeln!(out, "{}", c.anchor_summary);
    for n in &c.pit_notes {
        let _ = writeln!(out, "* {n}");
    }
    let _ = writeln!(
        out,
        "\n-- resolution (relative dates, let expansion, aliases)"
    );
    for n in &c.notes {
        let _ = writeln!(out, "* {n}");
    }
    let _ = writeln!(out, "\n-- datasets");
    for d in &c.datasets {
        let _ = writeln!(out, "* {}", d.name());
    }
    let _ = writeln!(out, "\n-- input tables");
    for t in &c.inputs {
        let cols: Vec<String> = t.schema.fields().iter().map(|f| f.name().clone()).collect();
        let _ = writeln!(out, "* {}({})", t.name, cols.join(", "));
    }
    let _ = writeln!(out, "\n-- parameters");
    for p in &c.params {
        let v = match &p.value {
            SqlValue::Int64(v) => v.to_string(),
            SqlValue::Float64(v) => v.to_string(),
            SqlValue::Utf8(_) => "<text>".to_owned(),
            SqlValue::Bool(v) => v.to_string(),
            SqlValue::Date(d) => d.clone(),
        };
        let _ = writeln!(out, "${} {} = {v}", p.index, p.role);
    }
    let _ = writeln!(out, "\n-- output columns (positional)");
    for (i, f) in c.output_schema.fields().iter().enumerate() {
        let _ = writeln!(out, "c{i} -> {} : {}", f.name(), f.data_type());
    }
    let _ = writeln!(out, "\n-- SQL\n{}", c.sql);
    out
}
