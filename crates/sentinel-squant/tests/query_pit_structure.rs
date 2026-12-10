//! Structural point-in-time checks over the generated SQL (PR #82 review): instead of looking
//! for a predicate anywhere in the text, every SELECT scope is inspected on its own.
//!
//! * every scope that reads `read_parquet(...)` filters `<= $1::BIGINT` (`$1` = `as_of_ns`);
//! * every scope that reads a time-gated dataset CTE filters that dataset's `known_at`
//!   column against a row cut-off (`<= f.cut`, `<= r.cut`, `<= p.cut` or `<= f.tts`);
//! * every scope that reads project portfolios bounds `effective_date` by the date;
//! * every frame derives its cut-off from its parent (never from anything wider), and the
//!   root cut-off is `eval_ts(d)` (`pit rolling`) or `as_of` (`pit fixed`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/sqlscope.rs"]
mod sqlscope;
#[path = "fixtures/query/support.rs"]
mod support;

use sentinel_squant::query::{CompiledQuery, SqlValue};
use sqlscope::{inside_cte, scopes, select_expr};

/// CTEs whose rows are read through a per-row cut-off.
const GATED: &[&str] = &[
    "ds_bars", "ds_ca", "ds_em", "ds_macro", "ds_kpi", "ds_fund", "ds_fact", "ds_est", "ds_hold",
    "ds_peers", "ds_idx", "sq_fx", "sq_caf",
];
/// Scan-level transforms of `as_of`-bounded scans; their consumers apply the cut-off.
const TRANSFORMS: &[&str] = &["sq_caf"];

fn cut_predicate(own: &str) -> bool {
    let mut rest = own;
    while let Some(i) = rest.find(" <= ") {
        let (lhs, rhs) = (&rest[..i], &rest[i + 4..]);
        let lhs_ok = ["known_at", "known_at_ns", "map_ka"]
            .iter()
            .any(|c| lhs.ends_with(c));
        let rhs_ok = ["f.cut", "r.cut", "p.cut", "f.tts"]
            .iter()
            .any(|c| rhs.starts_with(c));
        if lhs_ok && rhs_ok {
            return true;
        }
        rest = rhs;
    }
    false
}

fn reads(own: &str, table: &str) -> bool {
    own.contains(&format!("FROM {table} ")) || own.contains(&format!("JOIN {table} "))
}

fn check_pit_structure(label: &str, c: &CompiledQuery) {
    assert_eq!(c.params[0].role, "as_of_ns", "{label}: $1 is as_of_ns");
    assert!(
        matches!(c.params[0].value, SqlValue::Int64(v) if v != i64::MAX && v != i64::MIN),
        "{label}"
    );
    let sql = &c.sql;
    let all = scopes(sql);
    let mut scans = 0;
    let mut lookups = 0;
    for (id, s) in all.iter().enumerate() {
        if !s.is_select() {
            continue;
        }
        if s.own.contains("read_parquet(") {
            scans += 1;
            assert!(
                s.own.contains("<= $1::BIGINT"),
                "{label}: parquet scan without the as_of predicate:\n{}",
                s.own
            );
        }
        let gated: Vec<&&str> = GATED.iter().filter(|t| reads(&s.own, t)).collect();
        if !gated.is_empty() && !inside_cte(&all, id, TRANSFORMS) {
            lookups += 1;
            assert!(
                cut_predicate(&s.own),
                "{label}: {gated:?} read without a known_at <= cut predicate:\n{}",
                s.own
            );
        }
        if reads(&s.own, "sq_portfolio") {
            assert!(
                s.own.contains("x.effective_date <= "),
                "{label}: portfolio rows without a date bound:\n{}",
                s.own
            );
        }
    }
    if sql.contains("read_parquet(") {
        assert!(
            scans >= 1 && lookups >= 1,
            "{label}: scans={scans} lookups={lookups}"
        );
    }
}

fn check_cut_lineage(label: &str, c: &CompiledQuery, fixed: bool) {
    let all = scopes(&c.sql);
    let rd = all
        .iter()
        .find(|s| s.cte.as_deref() == Some("sq_rd"))
        .unwrap();
    let root_cut = select_expr(&rd.own, "cut").unwrap();
    assert_eq!(
        root_cut,
        if fixed { "$1::BIGINT" } else { "c.eval_ts_ns" },
        "{label}: root cut-off"
    );
    for s in &all {
        let Some(name) = &s.cte else { continue };
        if !(name.starts_with('f') && name[1..].chars().all(|ch| ch.is_ascii_digit())) {
            continue;
        }
        if s.own.trim_start().starts_with("SELECT f.*") {
            continue; // `where`-filtered copy of its parent frame
        }
        let cut = select_expr(&s.own, "cut")
            .or_else(|| {
                ["r.cut", "p.cut"]
                    .iter()
                    .find(|c| s.own.contains(&format!(", {c},")))
                    .map(|c| (*c).to_owned())
            })
            .unwrap_or_else(|| panic!("{label}: frame {name} has no cut column:\n{}", s.own));
        let full = &c.sql[s.start..s.end];
        let ok = match cut.as_str() {
            "r.cut" | "p.cut" => true,
            "least(…)" => !fixed && full.contains("least(s.eval_ts_ns, p.cut) AS cut"),
            _ => false,
        };
        assert!(ok, "{label}: frame {name} derives its cut-off from `{cut}`");
    }
    if fixed {
        assert!(
            !c.sql.contains("least(s.eval_ts_ns"),
            "{label}: pit fixed never narrows to eval_ts"
        );
    }
}

fn corpus() -> Vec<(String, String)> {
    let mut v = support::reference_queries();
    for (i, p) in support::PRODUCTIONS.iter().enumerate() {
        v.push((format!("P{i:02}"), support::bind(p)));
    }
    v
}

fn as_fixed(text: &str) -> String {
    if text.contains(" pit fixed") {
        return text.to_owned();
    }
    let text = text.replace(" pit rolling", "");
    let at = text.find("as_of ").unwrap() + 6;
    let end = at + text[at..].find([' ', '|']).unwrap_or(text.len() - at);
    format!("{} pit fixed{}", &text[..end], &text[end..])
}

#[test]
fn every_scan_and_lookup_is_cut_off() {
    for (id, text) in corpus() {
        let c = support::compile(&text).unwrap_or_else(|e| panic!("{id}: {e}"));
        check_pit_structure(&id, &c);
        let f = support::compile(&as_fixed(&text)).unwrap_or_else(|e| panic!("{id} fixed: {e}"));
        check_pit_structure(&format!("{id} (fixed)"), &f);
    }
}

#[test]
fn pit_modes_change_the_cut_off_column() {
    for (id, text) in corpus() {
        let fixed_text = as_fixed(&text);
        let c = support::compile(&text).unwrap();
        check_cut_lineage(&id, &c, text.contains(" pit fixed"));
        let f = support::compile(&fixed_text).unwrap();
        check_cut_lineage(&format!("{id} (fixed)"), &f, true);
        if !text.contains(" pit fixed") {
            assert_ne!(c.sql, f.sql, "{id}: pit mode must change the SQL");
        }
    }
}

#[test]
fn golden_files_pass_the_same_structural_check() {
    // The committed goldens themselves (not only fresh compilations), including the
    // look-ahead goldens (`L_*`, review round 2).
    let mut all_goldens = support::reference_queries();
    all_goldens.push((
        "L_idx_validity".to_owned(),
        "universe members(\"IDX:IBOVX\") | select k = ref.name | dates 2024-01-31..2024-06-28 freq M | as_of 2024-12-31T21:00:00Z".to_owned(),
    ));
    for (id, text) in all_goldens {
        let golden =
            std::fs::read_to_string(support::fixtures().join("golden").join(format!("{id}.sql")))
                .unwrap();
        let mut c = support::compile(&text).unwrap();
        c.sql = golden.replace("\r\n", "\n");
        check_pit_structure(&format!("{id} golden"), &c);
    }
}

/// §7 (A1-r2) structural cut-off per scan: walk the planner's scan and lookup nodes (not the
/// SQL text). Every node that reads a dataset with a knowledge column carries exactly one
/// cut-off predicate, and that predicate is present in the generated SQL.
#[test]
fn planner_nodes_carry_exactly_one_cut_off() {
    for (id, text) in corpus() {
        for t in [text.clone(), as_fixed(&text)] {
            let c = support::compile(&t).unwrap();
            let all = scopes(&c.sql);
            assert_eq!(
                c.reads.is_empty(),
                !c.sql.contains("read_parquet("),
                "{id}: planner reads vs dataset scans"
            );
            for r in &c.reads {
                assert_eq!(
                    r.predicates.len(),
                    1,
                    "{id}: node {} on {} has {} cut-off predicates",
                    r.node,
                    r.dataset,
                    r.predicates.len()
                );
                let p = &r.predicates[0];
                let (lhs, rhs) = p
                    .split_once(" <= ")
                    .unwrap_or_else(|| panic!("{id}: malformed predicate {p}"));
                assert!(
                    ["known_at", "known_at_ns"].iter().any(|k| lhs.ends_with(k)),
                    "{id}: {} on {}: `{p}` is not a knowledge column",
                    r.node,
                    r.dataset
                );
                match r.kind {
                    "scan" => assert_eq!(
                        rhs, "$1::BIGINT",
                        "{id}: scan {} must be bounded by as_of",
                        r.node
                    ),
                    "lookup" => assert!(
                        ["f.cut", "r.cut", "p.cut", "f.tts"].contains(&rhs),
                        "{id}: lookup {} on {} uses `{rhs}`",
                        r.node,
                        r.dataset
                    ),
                    other => panic!("{id}: unknown read kind {other}"),
                }
                // N7: the recorded predicate is the emitted one, inside a SELECT scope that
                // reads the recorded dataset under the predicate's own alias.
                let alias = lhs.split('.').next().unwrap();
                let found = all.iter().any(|s| {
                    s.is_select()
                        && s.own.contains(p.as_str())
                        && if r.kind == "scan" {
                            s.own.contains("read_parquet(") && s.own.contains(&format!(") {alias}"))
                        } else {
                            s.own.contains(&format!("FROM {} {alias} ", r.dataset))
                                || s.own.contains(&format!("JOIN {} {alias} ", r.dataset))
                        }
                });
                assert!(
                    found,
                    "{id}: node {} on {}: `{p}` is not inside a scope reading {} as `{alias}`",
                    r.node, r.dataset, r.dataset
                );
            }
            // Every dataset scan CTE in the SQL has a recorded scan node.
            for name in [
                "ds_bars", "ds_ca", "ds_em", "ds_macro", "ds_kpi", "ds_fund", "ds_fact", "ds_est",
                "ds_hold", "ds_peers", "ds_idx", "sq_fx",
            ] {
                if c.sql.contains(&format!("{name} AS (")) {
                    assert!(
                        c.reads.iter().any(|r| r.node == name && r.kind == "scan"),
                        "{id}: scan {name} has no planner node"
                    );
                }
            }
        }
    }
}
