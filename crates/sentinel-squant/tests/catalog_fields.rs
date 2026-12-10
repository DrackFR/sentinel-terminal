//! Field catalog `squant.fields.v1` invariants (SPEC-0015 §4.5.1).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::collections::BTreeSet;

use sentinel_squant::catalog::{
    self, FieldKind, PeriodModel, CATALOG_VERSION, RESERVED_NAMESPACES,
};
use sentinel_squant::query::ast::MetaKind;

#[test]
fn catalog_loads_with_the_initial_field_set() {
    assert!(
        catalog::catalog_error().is_none(),
        "{:?}",
        catalog::catalog_error()
    );
    assert_eq!(CATALOG_VERSION, "squant.fields.v1");
    let ids: BTreeSet<&str> = catalog::fields().iter().map(|f| f.id.as_str()).collect();
    for id in [
        "px.open",
        "px.high",
        "px.low",
        "px.close",
        "px.volume",
        "px.turnover",
        "px.return",
        "ca.dividend_cash",
        "ca.split_ratio",
        "macro",
        "fa.revenue",
        "fa.ebit",
        "fa.ebitda",
        "fa.net_income",
        "fa.eps_diluted",
        "fa.total_assets",
        "fa.total_equity",
        "fa.total_debt",
        "fa.operating_cash_flow",
        "fa.capex",
        "fa.shares_outstanding",
        "mkt.market_cap",
        "val.pe",
        "val.pb",
        "val.ev_ebitda",
        "qual.roe",
        "qual.net_debt_ebitda",
        "ref.name",
        "ref.asset_class",
        "ref.country",
        "ref.mic",
        "ref.sector",
        "ref.currency",
        "ref.lei",
        "ref.open_data_id",
        "fx.close",
        "kpi",
        "est.eps",
        "est.revenue",
        "est.ebitda",
        "est.ebit",
        "est.net_income",
        "est.dps",
        "est.target_price",
        "member.weight",
        "member.quantity",
        "member.market_value",
        "member.rank",
    ] {
        assert!(ids.contains(id), "missing field {id}");
    }
}

fn valid_id(id: &str) -> bool {
    let mut segs = id.split('.');
    let Some(ns) = segs.next() else { return false };
    if ns.is_empty() || !ns.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let rest: Vec<&str> = segs.collect();
    !rest.is_empty()
        && rest.iter().all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

#[test]
fn ids_docs_and_kinds_are_consistent() {
    for f in catalog::fields() {
        // `macro(...)` and `kpi(...)` are call-style fields named by a single segment (§4.5.1 surface).
        assert!(
            valid_id(&f.id) || (f.is_call_style() && f.id.bytes().all(|b| b.is_ascii_lowercase())),
            "bad id {}",
            f.id
        );
        assert!(!f.doc.is_empty(), "{} has no doc", f.id);
        assert_eq!(
            f.kind == FieldKind::Derived,
            f.derivation.is_some(),
            "{}",
            f.id
        );
        assert_eq!(
            f.dataset.is_none(),
            matches!(f.kind, FieldKind::Derived | FieldKind::Member),
            "{}",
            f.id
        );
        if f.id.starts_with("est.") {
            assert_eq!(f.period_model, PeriodModel::Estimate, "{}", f.id);
        }
        if f.id.starts_with("fa.") {
            assert_eq!(f.period_model, PeriodModel::Actual, "{}", f.id);
            assert!(f.meta.contains(&MetaKind::PeriodEnd));
        }
    }
}

#[test]
fn meta_suffix_and_namespace_invariants() {
    let metas: Vec<&str> = MetaKind::ALL.iter().map(|m| m.as_str()).collect();
    for f in catalog::fields() {
        let last = f.id.rsplit('.').next().unwrap();
        if metas.contains(&last) {
            assert_eq!(
                f.id, "ref.currency",
                "only complete ids may end in a META name: {}",
                f.id
            );
        }
    }
    let field_ns: BTreeSet<&str> = catalog::fields()
        .iter()
        .map(|f| f.id.split('.').next().unwrap())
        .collect();
    for ns in ["ts", "xs"] {
        assert!(
            !field_ns.contains(ns),
            "field namespace collides with function namespace {ns}"
        );
    }
    for ns in RESERVED_NAMESPACES {
        assert!(
            !field_ns.contains(ns),
            "reserved namespace {ns} has entries"
        );
        assert!(
            !catalog::functions()
                .iter()
                .any(|f| f.name.starts_with(&format!("{ns}."))),
            "reserved namespace {ns}"
        );
    }
}

/// Every field compiles in a fixture query against the all-datasets probe.
#[test]
fn every_field_compiles_in_a_fixture_query() {
    for f in catalog::fields() {
        let expr = match f.id.as_str() {
            "macro" => "macro(\"BR_IPCA\")".to_owned(),
            "kpi" => "kpi(\"net_debt\")".to_owned(),
            "fx.close" => "fx.close(\"USDBRL\")".to_owned(),
            id => id.to_owned(),
        };
        let universe = if f.id == "member.rank" {
            "peers(\"FIGI:<A>\", scheme = \"curated:big5\")"
        } else if f.kind == FieldKind::Member {
            "holdings(\"ODI:<FUND>\")"
        } else {
            "ids(\"FIGI:<A>\")"
        };
        let t = support::bind(&format!(
            "universe {universe} | select x = {expr} | as_of T adjust raw"
        ));
        let c = support::compile(&t).unwrap_or_else(|e| panic!("{}: {e}", f.id));
        assert!(
            c.sql.contains("<= f.cut") || f.kind == FieldKind::Member,
            "{} lookup without cut-off",
            f.id
        );
        for m in &f.meta {
            let t = support::bind(&format!(
                "universe {universe} | select x = {expr}.{} | as_of T adjust raw",
                m.as_str()
            ));
            support::compile(&t).unwrap_or_else(|e| panic!("{}.{}: {e}", f.id, m.as_str()));
        }
    }
}

#[test]
fn catalog_json_is_deterministic_and_searchable() {
    let a = catalog::fields_catalog_json();
    let b = catalog::fields_catalog_json();
    assert_eq!(a, b);
    let v: serde_json::Value = serde_json::from_str(a).unwrap();
    assert_eq!(v["version"], "squant.fields.v1");
    assert_eq!(
        v["fields"].as_array().unwrap().len(),
        catalog::fields().len()
    );
    assert!(catalog::search("dividend")
        .iter()
        .any(|f| f.id == "ca.dividend_cash"));
}
