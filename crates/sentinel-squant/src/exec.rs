//! Execution helpers for a host that runs compiled SQQ over its own relations (SQuant
//! batch SQ-2). Pure: no I/O, no clock.
//!
//! The compiler emits `read_parquet('<root>/<dataset>/**/*.parquet', …)` scans (SPEC-0015
//! §4.8). A host whose stored layout differs from the §4.3 contract compiles with
//! [`SOURCE_ROOT`] as the Parquet root and then calls [`named_sources`], which replaces
//! every such scan by the relation `sq_src_<dataset>`. The host defines those relations
//! (views or input tables) with exactly the §4.3 columns, so the compiled cut-off
//! predicates, partition filters and joins run unchanged.

use crate::catalog::DatasetId;
use crate::query::{CompiledQuery, Span};

/// Parquet root to compile with when the host supplies named relations.
pub const SOURCE_ROOT: &str = "/sq_src";

/// Relation name for `d` (`sq_src_raw_ohlcv`, …).
#[must_use]
pub fn source_relation(d: DatasetId) -> String {
    format!("sq_src_{}", d.name())
}

/// The compiled SQL with every dataset scan replaced by its named relation.
///
/// # Errors
/// A scan of an unexpected shape remains (the SQL would read files directly); the text
/// names no user value.
pub fn named_sources(sql: &str) -> Result<String, &'static str> {
    let mut out = sql.to_owned();
    for d in DatasetId::ALL {
        for hive in ["true", "false"] {
            let scan = format!(
                "read_parquet('{SOURCE_ROOT}/{}/**/*.parquet', hive_partitioning = {hive}, union_by_name = true)",
                d.name()
            );
            out = out.replace(&scan, &source_relation(d));
        }
    }
    if out.contains("read_parquet(") {
        return Err("compiled SQL still reads files directly");
    }
    Ok(out)
}

/// FIGIs named literally by the query (`ids(...)`, `of(...)`), for on-demand refresh.
#[must_use]
pub fn literal_figis(q: &CompiledQuery) -> Vec<String> {
    let mut out: Vec<String> = q
        .params
        .iter()
        .filter(|p| p.role == "figi" || p.role == "lookup_figi")
        .filter_map(|p| match &p.value {
            crate::query::SqlValue::Utf8(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Macro series ids named by the query.
#[must_use]
pub fn macro_series(q: &CompiledQuery) -> Vec<String> {
    let mut out: Vec<String> = q
        .params
        .iter()
        .filter(|p| p.role == "series_id")
        .filter_map(|p| match &p.value {
            crate::query::SqlValue::Utf8(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// 1-based `(line, column)` of a span's start in `text` (column counts characters).
#[must_use]
pub fn line_col(text: &str, span: Span) -> (u32, u32) {
    let start = usize::try_from(span.start).unwrap_or(usize::MAX).min(text.len());
    let mut line = 1_u32;
    let mut col = 1_u32;
    for (i, ch) in text.char_indices() {
        if i >= start {
            break;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            col = 1;
        } else {
            col = col.saturating_add(1);
        }
    }
    (line, col)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::catalog::DatasetProbe;
    use crate::query::compile_text;
    use std::path::Path;

    #[test]
    fn every_scan_becomes_a_named_relation() {
        let q = compile_text(
            r#"universe ids("FIGI:BBG000B9XRY4") | select c = px.close, r = px.return | dates 2024-01-01..2024-01-31 | as_of 2024-02-01T00:00:00Z adjust total_return"#,
            &DatasetProbe::production_today(),
            Path::new(SOURCE_ROOT),
        )
        .unwrap();
        assert!(q.sql.contains("read_parquet("));
        let sql = named_sources(&q.sql).unwrap();
        assert!(!sql.contains("read_parquet("));
        assert!(sql.contains("FROM sq_src_raw_ohlcv x"));
        assert!(sql.contains("sq_src_corporate_actions"));
        assert_eq!(literal_figis(&q), ["BBG000B9XRY4"]);
        assert!(named_sources("SELECT * FROM read_parquet('/etc/x.parquet')").is_err());
    }

    #[test]
    fn spans_map_to_line_and_column() {
        let text = "universe ids()\n| select x = nope";
        let span = Span {
            start: 27,
            end: 31,
        };
        assert_eq!(line_col(text, span), (2, 13));
    }
}
