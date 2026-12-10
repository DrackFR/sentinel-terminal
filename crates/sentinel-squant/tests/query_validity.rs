//! §4.7 validity intervals (PR #82 review round 2, N6; Rule D3): for each (key,
//! `valid_from`) the latest version known by the cut-off, then the row with the greatest
//! `valid_from <= d` WINS, and only then is ITS `valid_to` applied. A member removed by a
//! later interval is therefore absent after the removal even when an older open-ended row
//! exists, and present before it.
//!
//! The values are executed out-of-band on DuckDB (`L_idx_validity`: a member with rows
//! (2024-01-01, open) and (2024-03-01, valid_to 2024-04-01) is present at the January,
//! February and March month-ends and absent from April on). Here every site that applies a
//! validity interval is checked structurally: the `valid_to` test sits in the scope that
//! CONSUMES the governing-row selection, never next to it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/sqlscope.rs"]
mod sqlscope;
#[path = "fixtures/query/support.rs"]
mod support;

use sqlscope::{scopes, Scope};

/// Every scope that tests `valid_to` must not also pick the governing row (`QUALIFY … ORDER
/// BY … valid_from DESC` or `ORDER BY y.valid_from DESC LIMIT 1`); and the selection it
/// consumes must be one of its own children.
fn check_validity(label: &str, sql: &str) -> usize {
    let all = scopes(sql);
    // A scope picks the governing row when its OWN text qualifies on a window ordered by
    // `valid_from DESC` (the window spec is a nested group) or orders by it with `LIMIT 1`.
    let picks = |s: &Scope| {
        let full = &sql[s.start..s.end];
        (s.own.contains("QUALIFY row_number") && full.contains("valid_from DESC) = 1"))
            || s.own.contains("ORDER BY y.valid_from DESC LIMIT 1")
            || s.own.contains("ORDER BY m.valid_from DESC) = 1")
    };
    let mut sites = 0;
    for (i, s) in all.iter().enumerate() {
        if !s.is_select() {
            continue;
        }
        // The test may sit in the scope's own text or in a parenthesised (non-SELECT) group
        // of it, e.g. `AND (g.vt IS NULL OR g.vt > g.dt)`.
        let is_test = |t: &str| t.contains("valid_to IS NULL OR") || t.contains("vt IS NULL OR");
        let tests_validity = is_test(&s.own)
            || all
                .iter()
                .any(|c| c.parent == Some(i) && !c.is_select() && is_test(&c.own));
        if !tests_validity {
            continue;
        }
        sites += 1;
        assert!(
            !picks(s),
            "{label}: `valid_to` is tested in the same scope that picks the governing row:\n{}",
            s.own
        );
        let child_picks = all.iter().any(|c| c.parent == Some(i) && picks(c));
        assert!(
            child_picks,
            "{label}: `valid_to` is not applied to a governing-row selection:\n{}",
            s.own
        );
    }
    sites
}

const T: &str = " | as_of 2024-12-31T21:00:00Z";

#[test]
fn index_membership_removal_is_absent_after_and_present_before() {
    // The D3 fixture query (executed out-of-band as `L_idx_validity`).
    let c = support::compile(&format!(
        "universe members(\"IDX:IBOVX\") | select k = ref.name | dates 2024-01-31..2024-06-28 freq M{T}"
    ))
    .unwrap();
    assert!(
        check_validity("members", &c.sql) >= 2,
        "index + reference sites"
    );
    // A `pit fixed` query after the removal applies the same rule.
    let f = support::compile(&format!(
        "universe members(\"IDX:IBOVX\") | select c = px.close | dates 2024-06-03..2024-06-05{T} pit fixed adjust raw"
    ))
    .unwrap();
    assert!(check_validity("members fixed", &f.sql) >= 1);
}

#[test]
fn every_validity_site_applies_the_governing_rows_valid_to() {
    for (label, text) in [
        ("entity map per date", format!("universe all(sector = \"energy\") | select c = px.close{T} adjust raw")),
        ("curated peers", format!("universe peers(\"FIGI:BBG00SQA0A04\", scheme = \"curated:x\") | select r = member.rank{T}")),
        ("reference leaf", format!("universe ids(\"FIGI:BBG00SQA0A04\") | select s = ref.sector{T}")),
        ("instrument currency", format!("universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close.currency{T} adjust raw")),
        ("fx mapping", format!("universe ids(\"FIGI:BBG00SQA0A04\") | select f = fx.close(\"USDBRL\"){T}")),
    ] {
        let c = support::compile(&text).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(check_validity(label, &c.sql) >= 1, "{label}: no validity site found");
    }
}
