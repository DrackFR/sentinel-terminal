//! Regression tests for PR #82 review findings 4–6 and the investigated suspicions.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/sqlscope.rs"]
mod sqlscope;
#[path = "fixtures/query/support.rs"]
mod support;

use sqlscope::{cte_body, scopes};

// ---- finding 4: holdings("PORT:…", at = …) under pit rolling --------------------------

/// Reviewer's fixture shape: a portfolio trade dated 2024-06-12, `at = 2024-06-30`,
/// evaluated monthly from April: the position must not exist at 2024-04-30.
const PORT_AT: &str = "universe holdings(\"PORT:core_br\", at = 2024-06-30) | select q = member.quantity | dates 2024-04-01..2024-06-28 freq M | as_of 2024-12-31T21:00:00Z";

fn portfolio_scope(sql: &str) -> String {
    let all = scopes(sql);
    all.iter()
        .filter(|s| s.own.contains("JOIN sq_portfolio x"))
        .map(|s| s.own.clone())
        .collect::<Vec<_>>()
        .join("\n---\n")
}

#[test]
fn portfolio_at_is_bounded_by_the_evaluation_date_under_rolling() {
    let c = support::compile(PORT_AT).unwrap();
    let own = portfolio_scope(&c.sql);
    // Both the snapshot and the ledger branch use least(at, d).
    assert_eq!(
        own.matches("x.effective_date <= least(").count(),
        2,
        "{own}"
    );
    assert!(c.sql.contains("least($"), "{}", c.sql);
    assert!(c.sql.contains("::DATE, r.d)"), "{}", c.sql);
}

#[test]
fn portfolio_at_under_fixed_is_bounded_by_at_and_as_of() {
    let c = support::compile(&PORT_AT.replace(
        "as_of 2024-12-31T21:00:00Z",
        "as_of 2024-12-31T21:00:00Z pit fixed",
    ))
    .unwrap();
    let own = portfolio_scope(&c.sql);
    assert_eq!(own.matches("x.effective_date <= ").count(), 4, "{own}");
    let without_at = support::compile(&PORT_AT.replace(", at = 2024-06-30", "")).unwrap();
    assert_eq!(
        portfolio_scope(&without_at.sql)
            .matches("x.effective_date <= r.d")
            .count(),
        2
    );
}

// ---- finding 5: FY1 selection invariant to query composition -------------------------

fn fy1_source(sql: &str) -> (String, String) {
    let all = scopes(sql);
    let s = all
        .iter()
        .find(|s| s.own.trim_start().starts_with("SELECT 1 FROM"))
        .unwrap_or_else(|| panic!("no FY1 existence test in:\n{sql}"));
    let table = s.own.trim_start()["SELECT 1 FROM ".len()..]
        .split(' ')
        .next()
        .unwrap()
        .to_owned();
    let body = cte_body(sql, &all, &table).unwrap().to_owned();
    (table, body)
}

#[test]
fn fy1_actuals_test_is_independent_of_other_items() {
    // §7 (A1-r2): three queries that differ only in their other items.
    let texts = [
        "universe ids(\"FIGI:<A>\") | select e = est.eps(offset = 1) | as_of T",
        "universe ids(\"FIGI:<A>\") | select e = est.eps(offset = 1), r = fa.revenue | as_of T",
        "universe ids(\"FIGI:<A>\") | select e = est.eps(offset = 1), q = fa.eps_diluted(period = FQ), c = px.close | as_of T adjust raw",
    ];
    let mut bodies = Vec::new();
    for t in texts {
        let c = support::compile(&support::bind(t)).unwrap();
        assert_eq!(
            c.sql.matches(sentinel_squant::query::FY1_RULE).count(),
            1,
            "the FY1 fragment appears verbatim:
{}",
            c.sql
        );
        let (table, body) = fy1_source(&c.sql);
        assert_eq!(table, "ds_fact");
        assert!(
            !body.contains("metric"),
            "the existence scan references no metric:
{body}"
        );
        bodies.push(body);
    }
    assert!(
        bodies.windows(2).all(|w| w[0] == w[1]),
        "the FY1 scan must not depend on the other items"
    );
}

// ---- finding 6: portfolio weights over priced positions --------------------------------

#[test]
fn unpriced_portfolio_positions_are_flagged() {
    let c = support::compile(
        "universe portfolio(\"core_br\") | select w = member.weight | as_of 2024-12-31T21:00:00Z",
    )
    .unwrap();
    let all = scopes(&c.sql);
    let body = all
        .iter()
        .find(|s| s.own.contains("unversioned_user_data"))
        .map(|s| &c.sql[s.start..s.end])
        .unwrap();
    assert!(body.contains("'weight_unavailable'"), "{body}");
}

// ---- suspicion: bar versions -----------------------------------------------------------

#[test]
fn bar_lookups_use_the_latest_version_known_by_the_cut_off() {
    let c = support::compile(&support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close, r = px.return | dates -1M..0D | as_of T adjust raw",
    ))
    .unwrap();
    let all = scopes(&c.sql);
    let bars = cte_body(&c.sql, &all, "ds_bars").unwrap();
    assert!(
        !bars.contains("QUALIFY"),
        "the scan must keep every version:\n{bars}"
    );
    assert!(
        c.sql
            .contains("ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1"),
        "{}",
        c.sql
    );
}

// ---- suspicion: holdings vintage selection ---------------------------------------------

#[test]
fn holdings_pick_one_vintage_per_report_date() {
    let c = support::compile(&support::bind(
        "universe holdings(\"ODI:<FUND>\") | select w = member.weight | as_of T",
    ))
    .unwrap();
    assert!(
        c.sql.contains(
            "max(x.known_at) OVER (PARTITION BY r.d, r.cut, x.report_date, x.vintage_id)"
        ),
        "{}",
        c.sql
    );
    assert!(
        !c.sql
            .contains("ORDER BY x.report_date DESC, x.known_at DESC, x.vintage_id DESC"),
        "{}",
        c.sql
    );
}

// ---- suspicion: FX mapping versions and pruning ----------------------------------------

#[test]
fn fx_mapping_uses_the_latest_known_version_and_year_pruning() {
    let c = support::compile(&support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close(currency = \"USD\") | as_of T adjust raw",
    ))
    .unwrap();
    let all = scopes(&c.sql);
    let fx = cte_body(&c.sql, &all, "sq_fx").unwrap();
    assert!(fx.contains("x.year <= $"), "{fx}");
    assert!(
        c.sql.contains(
            "row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC)"
        ),
        "{}",
        c.sql
    );
}

// ---- suspicion: xs.* inside ts.* windows ----------------------------------------------

#[test]
fn cross_sections_inside_windows_are_documented() {
    let c = support::compile(&support::bind(
        "universe members(\"IDX:IBOV\") | select m = ts.avg(xs.zscore(px.return), 20B) | as_of T adjust raw",
    ))
    .unwrap();
    assert!(
        c.notes
            .iter()
            .any(|n| n.contains("xs.* inside a ts.* window")
                && n.contains("membership valid at each observation date t")),
        "{:?}",
        c.notes
    );
    let reg = sentinel_squant::catalog::function("xs.zscore").unwrap();
    assert!(reg.pit.contains("inside ts.* windows"), "{}", reg.pit);
    // The window's cross-section is re-evaluated over the universe at its (t, cut) anchors.
    assert!(
        c.sql
            .contains("SELECT DISTINCT f.t AS d, f.tts, f.cut FROM f"),
        "{}",
        c.sql
    );
    assert!(
        c.sql
            .contains("x ON x.t = f.t AND x.cut = f.cut AND x.figi = f.figi"),
        "{}",
        c.sql
    );
}
