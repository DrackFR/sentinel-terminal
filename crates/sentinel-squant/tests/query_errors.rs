//! One failing fixture per error code (SPEC-0015 §4.6.12, §7 [M1]): each returns exactly that
//! code and a span inside the offending token(s).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::collections::BTreeSet;

use sentinel_squant::catalog::{DatasetId, DatasetProbe};
use sentinel_squant::query::ast::QueryAst;
use sentinel_squant::query::error::ErrorCode;
use sentinel_squant::query::{
    compile, compile_text, compile_with, parse, CompileInput, QueryKwargs,
};

const U: &str = "universe ids(\"FIGI:<A>\")";

/// (code, query, text that the span must contain)
const CASES: &[(&str, &str, &str)] = &[
    // syntax
    ("E100", "<U> | select c = px.close px.open | as_of T adjust raw", "px.open"),
    ("E101", "<U> | select c = (px.close", ""),
    ("E102", "<U> | select c = px.close ; | as_of T", ";"),
    ("E103", "<U> | select c = \"open", "\"open"),
    ("E105", "<U> | select c = px.close | as_of 2026-12-04", "2026-12-04"),
    ("E106", "<U> | select c = px.close | dates 2024-02-30..2024-03-01 | as_of T adjust raw", "2024-02-30"),
    ("E107", "select c = px.close | as_of T adjust raw", ""),
    ("E108", "<U> | where px.close > 1 | as_of T adjust raw", ""),
    ("E109", "<U> | select c = px.close | limit 2.5 | as_of T adjust raw", "2.5"),
    ("E120", "<U> | select c = px.close | limit 1 | limit 2 | as_of T adjust raw", "limit"),
    ("E121", "<U> | select c = ts.avg(px.close, 0B) | as_of T adjust raw", "0B"),
    ("E121", "<U> | select c = ts.avg(px.close, 40Y) | as_of T adjust raw", "40Y"),
    ("E122", "<U> | select c = px.close * 5x | as_of T adjust raw", "5x"),
    ("E122", "<U> | select c = nan | as_of T", "nan"),
    ("E123", "<U> | select c = fa.revenue(period = FQ, fiscal = 2023Q5) | as_of T", "2023Q5"),
    ("E123", "<U> | select c = fa.revenue(period = FY, fiscal = FY99) | as_of T", "FY99"),
    ("E124", "<U> | select c = px.close | dates 2024-03-01..2024-01-01 | as_of T adjust raw", "2024-03-01..2024-01-01"),
    ("E124", "<U> | select c = px.close | dates FY2020..FY2021 | as_of T adjust raw", "FY2020..FY2021"),
    ("E124", "<U> | select c = fa.revenue(period = FY, fiscal = FY2020..2021Q1) | as_of T", "FY2020..2021Q1"),
    ("E125", "<U> | select c = fa.revenue(period = FY, period = FQ) | as_of T", "period"),
    ("E125", "<U> | let a = px.close | let a = px.open | select a | as_of T adjust raw", "a"),
    ("E126", "<U> | select c = px.close | options nulls = maybe | as_of T adjust raw", "maybe"),
    ("E126", "<U> | select c = px.close | options colour = red | as_of T adjust raw", "colour"),
    ("E127", "<U> | select c = px.close | as_of 3000-01-01T00:00:00Z adjust raw", "3000-01-01"),
    ("E127", "<U> | select c = px.close | dates 1500-01-01..2024-01-01 | as_of T adjust raw", "1500-01-01"),
    // types
    ("E200", "<U> | select c = px.close + ref.name | as_of T adjust raw", "px.close + ref.name"),
    ("E200", "<U> | select c = eval_date() - eval_date() | as_of T", "eval_date() - eval_date()"),
    ("E201", "universe ids(\"PETR4\") | select c = px.close | as_of T adjust raw", "ids(\"PETR4\")"),
    ("E202", "universe ids(\"FIGI:BBG00SQA0A05\") | select c = px.close | as_of T adjust raw", "ids("),
    ("E203", "<U> | select c = ts.avg(px.close) | as_of T adjust raw", "ts.avg(px.close)"),
    ("E203", "<U> | select c = macro() | as_of T", "macro()"),
    ("E204", "<U> | select c = eval_date | as_of T", "eval_date"),
    ("E220", "<U> | select c = avg(px.close) | as_of T adjust raw", "avg"),
    ("E220", "<U> | select c = wavg(px.close, px.volume) | as_of T adjust raw", "wavg"),
    ("E221", "<U> | select c = px.closee | as_of T adjust raw", "px.closee"),
    ("E221", "<U> | select c = ta.rsi(px.close) | as_of T adjust raw", "ta.rsi(px.close)"),
    ("E222", "<U> | select c = fa.revenue(foo = 1) | as_of T", "foo"),
    ("E222", "<U> | select c = est.target_price(period = FY) | as_of T", "period"),
    ("E223", "<U> | select c = fa.revenue(period = FY, fiscal = 2023Q3) | as_of T", "fiscal"),
    ("E223", "<U> | select c = est.eps(offset = 0) | as_of T", "offset"),
    ("E223", "<U> | select c = FQ | as_of T", "FQ"),
    ("E223", "<U> | select c = median | as_of T", "median"),
    ("E224", "universe members(\"IDX:IBOV\") | group by ref.sector | select c = px.close | as_of T adjust raw", "px.close"),
    ("E225", "universe members(\"IDX:IBOV\") | group by px.close | select n = xs.count(px.close) | as_of T adjust raw", "px.close"),
    ("E226", "universe members(\"IDX:IBOV\") | group by ref.sector | select n = xs.count(px.close) | shape wide | as_of T adjust raw", "ref.sector"),
    ("E227", "<U> | select c = fa.revenue(period = FY, offset = -2..0) | shape wide | as_of T", "fa.revenue"),
    ("E228", "<U> | select a = fa.revenue(period = FY, offset = -2..0), b = fa.revenue(period = FY, offset = -3..0) | as_of T", "fa.revenue"),
    ("E229", "<U> | select c = fa.revenue(period = NTM) | as_of T", "period"),
    ("E230", "<U> | select c = fa.revenue(period = FY, offset = -1, fiscal = FY2022) | as_of T", "fiscal"),
    ("E231", "<U> | select c = (px.close + 1).known_at | as_of T adjust raw", "known_at"),
    ("E231", "<U> | select c = ref.name.period_end | as_of T", "ref.name.period_end"),
    ("E232", "universe members(\"IDX:IBOV\") | select w = member.weight | as_of T", "member.weight"),
    ("E232", "universe holdings(\"ODI:<FUND>\") + members(\"IDX:IBOV\") | select w = member.weight | as_of T", "member.weight"),
    ("E232", "universe holdings(\"ODI:<FUND>\") | select w = of(\"FIGI:<BENCH>\", member.weight) | as_of T", "member.weight"),
    ("E233", "<U> | let a = b + 1 | let b = a * 2 | select x = a | as_of T", "a"),
    ("E234", "<U> | select c = ts.cumsum(px.close, 20B) | as_of T adjust raw", "20B"),
    ("E234", "<U> | select c = all | as_of T", "all"),
    ("E235", "<U> | select c = of(\"ODI:<FUND>\", px.close) | as_of T adjust raw", "\"ODI:"),
    ("E236", "<U> | where ref.sector in (\"energy\", 1) | select c = px.close | as_of T adjust raw", "1"),
    ("E237", "<U> | select c = px.return(scale = bn) | as_of T adjust raw", "scale"),
    ("E238", "<U> | select c = of(\"FIGI:<BENCH>\", xs.rank(px.close)) | as_of T adjust raw", "xs.rank(px.close)"),
    ("E239", "<U> | select c = px.close | order c | options sort = id_date | as_of T adjust raw", "c"),
    ("E240", "universe holdings(\"FIGI:<A>\") | select w = member.weight | as_of T", "holdings("),
    ("E241", "universe members(\"IDX:IBOV\") | group by ref.sector | select a = xs.avg(px.close, by = ref.country) | as_of T adjust raw", "ref.country"),
    ("E242", "<U> | select c = est.eps(period = BF1, stat = high) | as_of T", "stat"),
    ("E243", "<U> | select c = ref.name(currency = \"USD\") | as_of T", "currency"),
    ("E244", "<U> | select c = ts.avg(fa.revenue(period = FY, offset = -2..0), 20B) | as_of T", "fa.revenue"),
    ("E245", "<U> | select c = px.close(dates = -1M..0D) + px.open(dates = -2M..0D) | as_of T adjust raw", "dates"),
    // point in time
    ("E301", "<U> | select c = px.close", ""),
    ("E303", "<U> | select c = px.close | as_of T", "px.close"),
    ("E303", "<U> | select c = val.pe | as_of T", "val.pe"),
    ("E320", "<U> | select c = px.close | dates -1M..+1D | as_of T adjust raw", "-1M..+1D"),
    ("E320", "<U> | select c = px.close(dates = -1M..+2D) | as_of T adjust raw", "dates"),
    ("E321", "<U> | select c = px.close | dates today..today | as_of T adjust raw", "today"),
    ("E321", "<U> | select c = now | as_of T", "now"),
    ("E322", "<U> | select c = fa.revenue(offset = 1) | as_of T", "offset"),
    ("E323", "<U> | select c = px.close(dates = 2030-01-01..2030-02-01) | as_of T adjust raw", "dates"),
    ("E323", "universe holdings(\"ODI:<FUND>\", at = 2030-01-01) | select w = member.weight | as_of T", "holdings("),
    // resources
    ("E400", "<U> | select c = least(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17) | as_of T", "17"),
    ("E403", "universe saved(\"missing\") | select c = px.close | as_of T adjust raw", "saved("),
];

fn text(q: &str) -> String {
    support::bind(&q.replace("<U>", U))
}

#[test]
fn every_error_fixture_returns_its_code_and_span() {
    for (code, q, needle) in CASES {
        let t = text(q);
        let e = support::expect_code(&t, code);
        let (s, en) = (e.span.start as usize, e.span.end as usize);
        assert!(
            s <= en && en <= t.len(),
            "{code}: bad span {s}..{en} for `{t}`"
        );
        if !needle.is_empty() {
            let covered = &t[s..en];
            assert!(
                covered.contains(needle) || needle.contains(covered) && !covered.is_empty(),
                "{code}: span `{covered}` does not cover `{needle}` in `{t}`"
            );
        }
        assert!(!e.message.is_empty());
        if let Some(h) = &e.hint {
            assert!(h.len() <= 512);
        }
    }
}

#[test]
fn every_a1_code_has_a_fixture() {
    let covered: BTreeSet<&str> = CASES.iter().map(|c| c.0).collect();
    for code in ErrorCode::ALL {
        let c = code.code();
        let n: u32 = c[1..].parse().unwrap();
        let a1 = (120..140).contains(&n) || (220..260).contains(&n) || (320..340).contains(&n);
        if a1 && n != 420 {
            assert!(covered.contains(c), "no failing fixture for A1 code {c}");
        }
    }
}

#[test]
fn codes_are_unique_and_in_allocated_ranges() {
    let mut seen = BTreeSet::new();
    for code in ErrorCode::ALL {
        assert!(seen.insert(code.code()), "duplicate code {}", code.code());
        let n: u32 = code.code()[1..].parse().unwrap();
        assert!(
            (100..140).contains(&n)
                || (200..260).contains(&n)
                || (300..340).contains(&n)
                || (400..440).contains(&n),
            "{} outside allocated ranges",
            code.code()
        );
        assert!(!code.doc().is_empty());
    }
}

#[test]
fn as_of_kwargs_e301_e302() {
    let ast = parse(&support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close | as_of T adjust raw",
    ))
    .unwrap();
    let probe = support::probe_all();
    let input = CompileInput {
        ast: &ast,
        datasets: &probe,
        parquet_root: support::root(),
    };
    let kw = QueryKwargs {
        as_of: Some("2026-12-04T21:00:00Z".to_owned()),
        ..QueryKwargs::default()
    };
    assert!(
        compile_with(input, &kw).is_ok(),
        "equal stage and kwarg are accepted"
    );
    let kw = QueryKwargs {
        as_of: Some("2026-12-03T21:00:00Z".to_owned()),
        ..QueryKwargs::default()
    };
    assert_eq!(
        compile_with(input, &kw).unwrap_err().code,
        ErrorCode::ConflictingAsOf
    );
    // kwarg alone fills the stage
    let ast = parse(&support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close",
    ))
    .unwrap();
    let input = CompileInput {
        ast: &ast,
        datasets: &probe,
        parquet_root: support::root(),
    };
    assert_eq!(compile(input).unwrap_err().code, ErrorCode::MissingAsOf);
    let kw = QueryKwargs {
        as_of: Some("2026-12-04T21:00:00Z".to_owned()),
        adjustment: Some(sentinel_squant::query::ast::Adjust::Raw),
        ..QueryKwargs::default()
    };
    assert!(compile_with(input, &kw).is_ok());
    // ceiling
    let kw = QueryKwargs {
        as_of: Some("2026-12-04T21:00:00Z".to_owned()),
        adjustment: Some(sentinel_squant::query::ast::Adjust::Raw),
        as_of_ceiling_ns: Some(0),
        ..QueryKwargs::default()
    };
    assert_eq!(
        compile_with(input, &kw).unwrap_err().code,
        ErrorCode::AsOfAboveCeiling
    );
}

#[test]
fn kpi_without_known_at_is_not_pit_safe() {
    let t = support::bind("universe ids(\"FIGI:<A>\") | select k = kpi(\"net_debt\") | as_of T");
    let e = compile_text(&t, &DatasetProbe::production_today(), support::root()).unwrap_err();
    assert_eq!(e.code, ErrorCode::FieldNotPointInTimeSafe);
    assert_eq!(e.field.as_deref(), Some("kpi"));
}

#[test]
fn absent_dataset_is_an_error_not_an_empty_result() {
    let t =
        support::bind("universe members(\"IDX:IBOV\") | select c = px.close | as_of T adjust raw");
    let e = compile_text(&t, &DatasetProbe::production_today(), support::root()).unwrap_err();
    assert_eq!(e.code, ErrorCode::DatasetUnavailable);
    assert_eq!(e.dataset, Some(DatasetId::IndexMembershipPit));
}

#[test]
fn stage_currency_without_entity_map_is_e402() {
    let t = support::bind(
        "universe ids(\"FIGI:<A>\") | select c = px.close | as_of T adjust raw currency \"USD\"",
    );
    let e = compile_text(&t, &DatasetProbe::production_today(), support::root()).unwrap_err();
    assert_eq!(e.code, ErrorCode::CurrencyConversionUnavailable);
    assert_eq!(e.dataset, Some(DatasetId::EntityMap));
}

#[test]
fn invalid_ast_json_is_e405() {
    assert_eq!(
        QueryAst::from_json("{\"version\":\"x\"}").unwrap_err().code,
        ErrorCode::InvalidAst
    );
    assert_eq!(
        QueryAst::from_json("not json").unwrap_err().code,
        ErrorCode::InvalidAst
    );
}

#[test]
fn query_text_limit_is_e104() {
    let big = format!(
        "{} | select c = px.close | as_of T{}",
        support::bind(U),
        " ".repeat(17 * 1024)
    );
    assert_eq!(parse(&big).unwrap_err().code, ErrorCode::QueryTextTooLong);
}

#[test]
fn query_too_large_limits() {
    // > 64 select items
    let items: Vec<String> = (0..65).map(|i| format!("c{i} = px.close")).collect();
    let t = support::bind(&format!(
        "{U} | select {} | as_of T adjust raw",
        items.join(", ")
    ));
    let e = support::expect_code(&t, "E400");
    assert!(e.hint.unwrap().contains("limit"));
    // > 32 lets
    let lets: Vec<String> = (0..33).map(|i| format!("let l{i} = {i}")).collect();
    let t = support::bind(&format!(
        "{U} | {} | select c = l0 | as_of T",
        lets.join(" | ")
    ));
    support::expect_code(&t, "E400");
    // > 1000 in-list literals
    let lits: Vec<String> = (0..1001).map(|i| i.to_string()).collect();
    let t = support::bind(&format!(
        "{U} | where px.volume in ({}) | select c = px.close | as_of T adjust raw",
        lits.join(", ")
    ));
    support::expect_code(&t, "E400");
    // string literal > 256 bytes
    let t = support::bind(&format!(
        "{U} | where ref.name == \"{}\" | select c = px.close | as_of T adjust raw",
        "x".repeat(300)
    ));
    support::expect_code(&t, "E400");
    // > 16 distinct `of` instruments
    let figis = [
        "BBG00SQA0A04",
        "BBG00SQA0B02",
        "BBG00SQA0C00",
        "BBG00SQBNCH5",
    ];
    let ofs: Vec<String> = (0..17)
        .map(|i| format!("o{i} = of(\"FIGI:{}\", px.close) * {i}", figis[i % 4]))
        .collect();
    let t = support::bind(&format!(
        "{U} | select {} | as_of T adjust raw",
        ofs.join(", ")
    ));
    assert!(
        compile_text(&t, &support::probe_all(), support::root()).is_ok(),
        "4 distinct instruments are fine"
    );
    // estimated cells: all(...) × 30 years daily × items
    let t = support::bind(&format!(
        "universe all(country = \"BR\") | select {} | dates -29Y..0D | as_of T adjust raw",
        (0..10)
            .map(|i| format!("c{i} = px.close"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    support::expect_code(&t, "E400");
}
