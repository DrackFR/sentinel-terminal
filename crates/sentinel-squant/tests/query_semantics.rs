//! Typing, PIT and planning semantics (SPEC-0015 §7 [M1]): literals & relative dates, the
//! no-clock rule, axis aliases, dataset gating, `let` inside `screen`, output schemas and
//! `explain`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::path::Path;

use arrow_schema::DataType;
use sentinel_squant::catalog::{DatasetId, DatasetProbe};
use sentinel_squant::query::ast::{DBound, ExprKind, RBound};
use sentinel_squant::query::dates::{resolve_bound, Anchor};
use sentinel_squant::query::error::{ErrorCode, Span};
use sentinel_squant::query::lexer::DUnit;
use sentinel_squant::query::{compile_text, explain, parse};

fn select_expr(text: &str) -> ExprKind {
    let q = parse(&support::bind(&format!(
        "universe ids(\"FIGI:<A>\") | select x = {text} | as_of T"
    )))
    .unwrap();
    q.select[0].expr.kind.clone()
}

#[test]
fn literal_table() {
    assert_eq!(select_expr("5m"), ExprKind::Num { v: 5e6 });
    assert_eq!(
        select_expr("5M"),
        ExprKind::Dur {
            n: 5,
            unit: DUnit::M
        }
    );
    assert_eq!(select_expr("10bn"), ExprKind::Num { v: 1e10 });
    assert_eq!(select_expr("2k"), ExprKind::Num { v: 2e3 });
    assert_eq!(select_expr("1.5e3k"), ExprKind::Num { v: 1.5e6 });
    assert_eq!(select_expr("3tn"), ExprKind::Num { v: 3e12 });
    assert_eq!(
        select_expr("2023Q3"),
        ExprKind::Fiscal {
            year: 2023,
            quarter: Some(3)
        }
    );
    assert_eq!(
        select_expr("FY2022"),
        ExprKind::Fiscal {
            year: 2022,
            quarter: None
        }
    );
    for (bad, code) in [
        ("2023Q5", "E123"),
        ("nan", "E122"),
        ("today", "E321"),
        ("now", "E321"),
        ("5x", "E122"),
        ("5MB", "E122"),
    ] {
        let t = support::bind(&format!(
            "universe ids(\"FIGI:<A>\") | select x = {bad} | as_of T"
        ));
        assert_eq!(parse(&t).unwrap_err().code.code(), code, "{bad}");
    }
    // 5m is a number, 5M a duration: a duration alone is not a value.
    support::expect_code(
        &support::bind("universe ids(\"FIGI:<A>\") | select x = 5M | as_of T"),
        "E200",
    );
    assert!(support::compile_expr("px.volume > 5m").is_ok());
}

#[test]
fn relative_dates_resolve_against_as_of_not_the_clock() {
    let anchor = Anchor::new("2024-03-31T21:00:00Z".parse().unwrap());
    let r = |n, unit| {
        resolve_bound(&DBound::Rel { n, unit }, &anchor, Span::default()).map(|x| x.0.to_string())
    };
    assert_eq!(r(-1, DUnit::M).unwrap(), "2024-02-29");
    assert_eq!(r(-1, DUnit::Y).unwrap(), "2023-03-31");
    assert_eq!(r(-3, DUnit::B).unwrap(), "2024-03-26");
    assert_eq!(r(0, DUnit::D).unwrap(), "2024-03-31");
    assert_eq!(r(-1, DUnit::Q).unwrap(), "2023-12-31");
    assert_eq!(r(-2, DUnit::W).unwrap(), "2024-03-17");
    assert_eq!(
        r(1, DUnit::D).unwrap_err().code,
        ErrorCode::RelativeDateAfterAsOf
    );
    // Compiled: the resolved bounds are bound parameters, never SQL text; the AST keeps `-1M`.
    let t = "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close(dates = -1M..0D) | as_of 2024-03-31T21:00:00Z adjust raw";
    let c = compile_text(t, &support::probe_all(), support::root()).unwrap();
    assert!(
        c.notes.iter().any(|n| n.contains("2024-02-29..2024-03-31")),
        "{:?}",
        c.notes
    );
    assert!(!c.sql.contains("2024-02-29"));
    let json = parse(t).unwrap().to_canonical_json().unwrap();
    assert!(json.contains("\"n\":-1,\"unit\":\"M\""));
}

#[test]
fn no_clock_in_query_or_catalog_sources() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden = [
        "SystemTime::now",
        "Timestamp::now",
        "Zoned::now",
        "Instant::now",
        "chrono",
    ];
    let mut stack = vec![root.join("query"), root.join("catalog")];
    let mut scanned = 0;
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            scanned += 1;
            for f in forbidden {
                assert!(!text.contains(f), "{} contains `{f}`", p.display());
            }
        }
    }
    assert!(scanned >= 10);
}

/// The 18 permanent aliases of §4.6.4 and their namespaced targets.
const ALIASES: &[(&str, &str)] = &[
    ("lag(px.close, 1)", "ts.lag(px.close, 1)"),
    ("diff(px.close, 2)", "ts.diff(px.close, 2)"),
    ("pct_change(px.close, 3)", "ts.pct_change(px.close, 3)"),
    ("ret(21)", "ts.ret(21)"),
    ("cumret()", "ts.cumret()"),
    ("ewm(px.return, 10)", "ts.ewm(px.return, 10)"),
    ("rolling_mean(px.close, 20)", "ts.avg(px.close, 20B)"),
    ("rolling_std(px.return, 63)", "ts.std(px.return, 63B)"),
    ("rolling_sum(px.volume, 5)", "ts.sum(px.volume, 5B)"),
    ("rolling_min(px.low, 10)", "ts.min(px.low, 10B)"),
    ("rolling_max(px.high, 10)", "ts.max(px.high, 10B)"),
    ("rank(px.close)", "xs.rank(px.close)"),
    ("pct_rank(px.close)", "xs.pct_rank(px.close)"),
    (
        "zscore(px.close, by = ref.sector)",
        "xs.zscore(px.close, by = ref.sector)",
    ),
    ("demean(px.return)", "xs.demean(px.return)"),
    ("winsorize(px.close, 0.05)", "xs.winsorize(px.close, 0.05)"),
    ("bucket(px.close, 5)", "xs.bucket(px.close, 5)"),
    (
        "neutralize(px.return, by = ref.sector)",
        "xs.neutralize(px.return, by = ref.sector)",
    ),
];

fn query(expr: &str) -> String {
    support::bind(&format!(
        "universe ids(\"FIGI:<A>\") | select x = {expr} | as_of T adjust raw"
    ))
}

#[test]
fn aliases_canonicalise_to_namespaced_targets() {
    assert_eq!(ALIASES.len(), 18);
    for (alias, target) in ALIASES {
        let a = parse(&query(alias)).unwrap();
        let b = parse(&query(target)).unwrap();
        assert_eq!(
            a.to_canonical_json().unwrap(),
            b.to_canonical_json().unwrap(),
            "{alias}"
        );
        assert_eq!(a.query_hash().unwrap(), b.query_hash().unwrap(), "{alias}");
        assert!(support::compile(&query(alias)).is_ok(), "{alias} compiles");
    }
    let a = parse(&query("rolling(px.return, 63B, std)")).unwrap();
    let b = parse(&query("ts.std(px.return, 63B)")).unwrap();
    assert_eq!(a.query_hash().unwrap(), b.query_hash().unwrap());
}

#[test]
fn ambiguous_bare_aggregates_fail_e220_naming_both_axes() {
    for name in ["avg", "sum", "median", "count", "min", "max", "wavg"] {
        let args = if name == "wavg" {
            "px.close, px.volume"
        } else {
            "px.close"
        };
        let e = support::expect_code(&query(&format!("{name}({args})")), "E220");
        let hint = e.hint.unwrap();
        assert!(
            hint.contains("ts.") && hint.contains("xs."),
            "{name}: {hint}"
        );
    }
}

#[test]
fn every_production_type_checks() {
    for raw in support::PRODUCTIONS {
        let t = support::bind(raw);
        support::compile(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
    }
}

#[test]
fn dataset_gating_names_the_missing_dataset() {
    let optional = [
        DatasetId::EstimatesPit,
        DatasetId::HoldingsPit,
        DatasetId::Peers,
        DatasetId::Portfolios,
        DatasetId::EntityMap,
        DatasetId::FundamentalsPit,
    ];
    let mut checked = 0;
    for (id, text) in support::reference_queries() {
        let full = support::compile(&text).unwrap();
        for d in optional {
            if !full.datasets.contains(&d) {
                continue;
            }
            let probe = support::probe_all().without(d);
            match compile_text(&text, &probe, support::root()) {
                Ok(c) => {
                    // Optional enrichments (e.g. entity_map for estimates) may degrade, never fabricate.
                    assert!(
                        !c.datasets.contains(&d),
                        "{id}: compiled against absent {}",
                        d.name()
                    );
                }
                Err(e) => {
                    assert!(
                        matches!(
                            e.code,
                            ErrorCode::DatasetUnavailable
                                | ErrorCode::CurrencyConversionUnavailable
                        ),
                        "{id} without {}: {e}",
                        d.name()
                    );
                    assert_eq!(
                        e.dataset,
                        Some(d),
                        "{id}: error names the wrong dataset: {e}"
                    );
                    checked += 1;
                }
            }
        }
    }
    assert!(checked >= 15, "only {checked} gating checks ran");
    // Constructs of §4.6.7–§4.6.8 individually.
    let cases: &[(&str, DatasetId)] = &[
        ("universe ids(\"FIGI:<A>\") | select e = est.eps | as_of T", DatasetId::EstimatesPit),
        ("universe ids(\"FIGI:<A>\") | select e = est.target_price | as_of T", DatasetId::EstimatesPit),
        ("universe holdings(\"ODI:<FUND>\") | select w = member.weight | as_of T", DatasetId::HoldingsPit),
        ("universe portfolio(\"p\") | select w = member.weight | as_of T", DatasetId::Portfolios),
        ("universe peers(\"FIGI:<A>\", scheme = \"curated:x\") | select r = member.rank | as_of T", DatasetId::Peers),
        ("universe peers(\"FIGI:<A>\") | select c = px.close | as_of T adjust raw", DatasetId::EntityMap),
        ("universe all(country = \"BR\") | select c = px.close | as_of T adjust raw", DatasetId::EntityMap),
        ("universe listing(ids(\"FIGI:<A>\"), mic = \"BVMF\") | select c = px.close | as_of T adjust raw", DatasetId::EntityMap),
        ("universe primary(ids(\"FIGI:<A>\")) | select c = px.close | as_of T adjust raw", DatasetId::EntityMap),
        ("universe ids(\"FIGI:<A>\") | select r = fa.revenue(period = FY, fiscal = FY2020..FY2022) | as_of T", DatasetId::FundamentalsPit),
        ("universe ids(\"FIGI:<A>\") | select r = fa.revenue(period = FY, year_end = \"12-31\") | as_of T", DatasetId::FundamentalsPit),
        ("universe ids(\"FIGI:<A>\") | select r = fa.revenue | as_of T", DatasetId::EntityMap),
        ("universe ids(\"FIGI:<A>\") | select c = px.close(currency = \"USD\") | as_of T adjust raw", DatasetId::EntityMap),
    ];
    for (q, d) in cases {
        let t = support::bind(q);
        assert!(
            support::compile(&t).is_ok(),
            "{t} compiles with every dataset"
        );
        let e = compile_text(&t, &support::probe_all().without(*d), support::root()).unwrap_err();
        assert_eq!(e.code, ErrorCode::DatasetUnavailable, "{t}: {e}");
        assert_eq!(e.dataset, Some(*d), "{t}");
    }
}

#[test]
fn production_store_today() {
    let p = DatasetProbe::production_today();
    let ok = [
        "universe ids(\"FIGI:<A>\") | select c = px.close, r = px.return | dates -1Y..0D | as_of T adjust total_return",
        "universe ids(\"FIGI:<A>\") | select m = macro(\"BR_IPCA\"), d = ca.dividend_cash | as_of T",
    ];
    for q in ok {
        let t = support::bind(q);
        compile_text(&t, &p, support::root()).unwrap_or_else(|e| panic!("{e}: {t}"));
    }
}

#[test]
fn let_in_screen_ranges_over_the_base_universe() {
    let (_, q13) = support::reference_queries()
        .into_iter()
        .find(|(id, _)| id == "Q13")
        .unwrap();
    let c = support::compile(&q13).unwrap();
    // The z-score is computed twice: once over the screen's base frame (members of IBOV), once
    // over the final (screened) universe for the `select` item.
    let n = c
        .sql
        .matches("stddev_samp(a.x0) OVER (PARTITION BY a.d, a.t, a.ps, a.b0)")
        .count();
    assert_eq!(n, 2, "{}", c.sql);
    assert!(
        c.notes
            .iter()
            .any(|n| n.starts_with("let z = xs.zscore(ts.last(px.close, 5B), by = ref.sector)")),
        "{:?}",
        c.notes
    );
}

#[test]
fn output_schemas() {
    let qs: std::collections::BTreeMap<String, String> =
        support::reference_queries().into_iter().collect();
    let names = |id: &str| -> Vec<String> {
        support::compile(&qs[id])
            .unwrap()
            .output_schema
            .fields()
            .iter()
            .map(|f| f.name().clone())
            .collect()
    };
    assert_eq!(
        names("Q14"),
        [
            "date",
            "figi",
            "fiscal_year",
            "fiscal_period",
            "period_end",
            "eps",
            "_quality"
        ]
    );
    assert_eq!(names("Q17"), ["date", "ref.sector", "w", "n", "_quality"]);
    assert_eq!(
        names("Q18"),
        ["date", "figi", "weight", "q", "close_usd", "_quality"]
    );
    assert_eq!(
        names("Q23"),
        ["date", "s", "b", "pe_med", "pe_q90", "n", "_quality"]
    );
    assert_eq!(
        names("Q24"),
        [
            "date",
            "figi",
            "c",
            "c__date",
            "c__known_at",
            "c__currency",
            "c_known",
            "eps_v",
            "y",
            "up",
            "_quality"
        ]
    );
    let q24 = support::compile(&qs["Q24"]).unwrap();
    assert!(
        matches!(q24.output_schema.field(0).data_type(), DataType::Timestamp(_, Some(tz)) if tz.as_ref() == "UTC")
    );
    let q19 = support::compile(&qs["Q19"]).unwrap();
    assert_eq!(
        q19.output_schema
            .field(2)
            .metadata()
            .get("squant.scale")
            .map(String::as_str),
        Some("bn")
    );
    let q22 = support::compile(&qs["Q22"]).unwrap();
    assert_eq!(
        q22.output_schema
            .field(3)
            .metadata()
            .get("squant.scale")
            .map(String::as_str),
        Some("m")
    );
    for key in [
        "squant.as_of",
        "squant.pit",
        "squant.adjustment",
        "squant.catalog_version",
    ] {
        assert!(q24.output_schema.metadata().contains_key(key), "{key}");
    }
}

#[test]
fn pit_modes_change_the_cut_off_column() {
    let rolling = support::compile(&support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close | dates -1M..0D | as_of T adjust raw",
    ))
    .unwrap();
    let fixed = support::compile(&support::bind("universe ids(\"FIGI:<A>\") | select c = px.close | dates -1M..0D | as_of T pit fixed adjust raw")).unwrap();
    assert!(rolling
        .sql
        .contains("SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut"));
    assert!(fixed
        .sql
        .contains("SELECT c.date AS d, c.eval_ts_ns AS tts, $1::BIGINT AS cut"));
    assert!(rolling.sql.contains("b.known_at_ns <= f.cut"));
}

#[test]
fn explicit_ids_push_down_figi_and_year_filters() {
    let c = support::compile(&support::bind("universe ids(\"FIGI:<A>\") | select c = ts.avg(px.close, 1Y) | dates 2024-01-01..2024-12-31 | as_of T adjust split_adjusted")).unwrap();
    assert!(c.sql.contains("x.year BETWEEN $"), "{}", c.sql);
    assert!(c.sql.contains("x.figi IN ($"), "{}", c.sql);
    assert!(
        c.sql.contains("e.figi IN ($"),
        "corporate actions pushdown: {}",
        c.sql
    );
    // The window extends the scanned years backwards (2024 data needs 2023 for a 1Y window).
    let years: Vec<i64> = c
        .params
        .iter()
        .filter(|p| p.role.starts_with("year_"))
        .filter_map(|p| match p.value {
            sentinel_squant::query::SqlValue::Int64(v) => Some(v),
            _ => None,
        })
        .collect();
    assert!(years.contains(&2022) || years.contains(&2023), "{years:?}");
}

#[test]
fn explain_lists_sql_cutoffs_datasets_and_resolution() {
    let (_, q16) = support::reference_queries()
        .into_iter()
        .find(|(id, _)| id == "Q16")
        .unwrap();
    let c = support::compile(&q16).unwrap();
    let e = explain(&c);
    for needle in [
        "query_hash",
        "pit rolling",
        "known_at <= as_of",
        "estimates_pit",
        "dates -12M..0D resolved to",
        "-- SQL",
        "sq_calendar(",
    ] {
        assert!(e.contains(needle), "explain lacks `{needle}`:\n{e}");
    }
    assert!(
        e.contains("est.eps(period = BF1"),
        "canonical SQQ shows NTM as BF1"
    );
}

#[test]
fn fiscal_range_kinds_and_offset_ranges() {
    let ok = [
        "fa.revenue(period = FQ, offset = -8..0)",
        "fa.revenue(period = FY, fiscal = FY2019..FY2023)",
        "fa.revenue(period = FQ, fiscal = 2022Q3..2023Q2)",
        "est.eps(period = FY, offset = 1..3)",
        "est.eps(period = FQ, fiscal = 2027Q1..2027Q4)",
        "est.eps(period = BF2, stat = median)",
    ];
    for x in ok {
        let t = support::bind(&format!(
            "universe ids(\"FIGI:<A>\") | select v = {x} | as_of T"
        ));
        support::compile(&t).unwrap_or_else(|e| panic!("{e}: {t}"));
    }
    // Ranges are rejected by the stage-level `dates`.
    assert!(matches!(
        parse(&support::bind(
            "universe ids(\"FIGI:<A>\") | select c = px.close | dates 1..2 | as_of T"
        ))
        .unwrap_err()
        .code,
        ErrorCode::InvalidRange
    ));
    let _ = RBound::Int(0);
}
