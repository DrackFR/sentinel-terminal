//! Parser and canonical-AST tests (SPEC-0015 §7 [M1]): every grammar production of §4.6.1
//! round-trips text → AST → canonical JSON → AST, and the canonical printer re-parses to the
//! same AST; bare tickers fail `NonCanonicalIdentifier`; errors carry stable codes and spans.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use sentinel_squant::query::ast::{query_to_sqq, QueryAst};
use sentinel_squant::query::parse;

fn canonical(text: &str) -> String {
    parse(text)
        .unwrap_or_else(|e| panic!("parse failed: {e}\n{text}"))
        .to_canonical_json()
        .unwrap()
}

#[test]
fn every_production_round_trips() {
    for raw in support::PRODUCTIONS {
        let text = support::bind(raw);
        let json1 = canonical(&text);
        // JSON -> AST -> JSON
        let ast2 = QueryAst::from_json(&json1).unwrap();
        let json2 = ast2.to_canonical_json().unwrap();
        assert_eq!(json1, json2, "JSON round trip changed the AST for:\n{text}");
        // AST -> canonical SQQ -> AST
        let printed = query_to_sqq(&ast2);
        let json3 = canonical(&printed);
        assert_eq!(
            json1, json3,
            "printer round trip changed the AST:\n{text}\nprinted:\n{printed}"
        );
        // Printing is a fixed point.
        assert_eq!(printed, query_to_sqq(&parse(&printed).unwrap()));
    }
}

#[test]
fn stage_order_is_canonical() {
    let a = canonical(&support::bind(
        "as_of T adjust raw | select c = px.close | universe ids(\"FIGI:<A>\")",
    ));
    let b = canonical(&support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close | as_of T adjust raw",
    ));
    assert_eq!(a, b);
}

#[test]
fn canonicalisation_rules() {
    let eq = |x: &str, y: &str| {
        assert_eq!(
            canonical(&support::bind(x)),
            canonical(&support::bind(y)),
            "{x} vs {y}"
        )
    };
    eq(
        "universe ids(\"FIGI:<A>\") | select x = mkt.market_cap > 1e9 | as_of T",
        "universe ids(\"FIGI:<A>\") | select x = mkt.market_cap > 1bn | as_of T",
    );
    eq(
        "universe portfolio(\"core_br\") | select q = member.quantity | as_of T",
        "universe holdings(\"PORT:core_br\") | select q = member.quantity | as_of T",
    );
    eq(
        "universe ids(\"FIGI:<A>\") | select x = est.eps(period = NTM) | as_of T",
        "universe ids(\"FIGI:<A>\") | select x = est.eps(period = BF1) | as_of T",
    );
    eq(
        "universe ids(\"FIGI:<A>\") | select x = fa.revenue(period = FY, calendarize = true) | as_of T",
        "universe ids(\"FIGI:<A>\") | select x = fa.revenue(period = FY, year_end = \"12-31\") | as_of T",
    );
    eq(
        "universe ids(\"FIGI:<A>\") | select x = px.close | dates -1Y..0D fill prev | as_of T",
        "universe ids(\"FIGI:<A>\") | select x = px.close | dates -1Y..0D freq D fill prev(260) | as_of T pit rolling",
    );
    eq(
        "universe peers(\"FIGI:<A>\") | select c = px.close | as_of T",
        "universe peers(\"FIGI:<A>\", scheme = \"sector\") | select c = px.close | as_of T",
    );
    eq(
        "universe all(country = \"BR\", asset_class = \"equity\") | select c = px.close | as_of T",
        "universe all(asset_class = \"equity\", country = \"BR\") | select c = px.close | as_of T",
    );
    eq(
        "universe ids(\"FIGI:<A>\") | select c = px.close | as_of 2026-12-04T18:00:00-03:00",
        "universe ids(\"FIGI:<A>\") | select c = px.close | as_of 2026-12-04T21:00:00Z",
    );
}

#[test]
fn relative_dates_stay_unresolved_in_the_ast() {
    let json = canonical(&support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close | dates -1M..0D | as_of T",
    ));
    assert!(json.contains("\"rel\":{\"n\":-1,\"unit\":\"M\"}"), "{json}");
    assert!(
        !json.contains("2026-11-04"),
        "resolved dates must not enter the AST: {json}"
    );
}

#[test]
fn spans_are_not_serialised() {
    let json = canonical(&support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close | as_of T",
    ));
    assert!(!json.contains("span"), "{json}");
    assert!(
        json.starts_with("{\"version\":\"squant.query.ast.v1\""),
        "{json}"
    );
}

#[test]
fn bare_tickers_fail_non_canonical_identifier() {
    for q in [
        "universe ids(\"PETR4\") | select c = px.close | as_of T adjust raw",
        "universe members(\"IBOV\") | select c = px.close | as_of T adjust raw",
        "universe peers(\"VALE3\") | select c = px.close | as_of T adjust raw",
        "universe ids(\"TICKER:PETR4\") | select c = px.close | as_of T adjust raw",
    ] {
        let text = support::bind(q);
        let e = support::expect_code(&text, "E201");
        assert!(e.span.end > e.span.start, "{e}");
        assert!(e.hint.unwrap().contains("FIGI:"));
    }
    // A FIGI with a bad check digit is canonical but invalid.
    support::expect_code(
        &support::bind(
            "universe ids(\"FIGI:BBG00SQA0A05\") | select c = px.close | as_of T adjust raw",
        ),
        "E202",
    );
}

#[test]
fn errors_carry_code_span_and_message() {
    let text =
        support::bind("universe ids(\"FIGI:<A>\") | select c = px.clsoe | as_of T adjust raw");
    let e = support::expect_code(&text, "E221");
    assert_eq!(
        &text[e.span.start as usize..e.span.end as usize],
        "px.clsoe"
    );
    assert!(
        e.hint.as_deref().unwrap_or("").contains("px.close"),
        "nearest-name hint: {e}"
    );
    assert!(e.to_string().starts_with("E221 UnknownFunction at "));
}

#[test]
fn hash_depends_on_catalog_and_registry_versions_only_via_ast() {
    let q = support::bind("universe ids(\"FIGI:<A>\") | select c = px.close | as_of T adjust raw");
    let a = parse(&q).unwrap().query_hash().unwrap();
    let b = parse(&q.replace(" | ", "   |\n  "))
        .unwrap()
        .query_hash()
        .unwrap();
    assert_eq!(a, b, "whitespace must not change the hash");
    let c = parse(&q.replace("adjust raw", "adjust split_adjusted"))
        .unwrap()
        .query_hash()
        .unwrap();
    assert_ne!(a, c);
}
