//! Shared helpers for the SQQ integration tests (included with `#[path]`).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sentinel_squant::catalog::DatasetProbe;
use sentinel_squant::query::{compile_text, CompiledQuery, QueryError};

/// Fixture Parquet root used by every golden (stands for the host-provided canonical path).
pub const ROOT: &str = "/sentinel/data/parquet";

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("query")
}

pub fn ids() -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(fixtures().join("ids.toml")).unwrap();
    toml::from_str(&text).unwrap()
}

/// Replaces `<A>`-style placeholders and the bare `T` instant.
pub fn bind(sqq: &str) -> String {
    let ids = ids();
    let mut out = sqq.to_owned();
    for (k, v) in &ids {
        if k != "T" {
            out = out.replace(&format!("<{k}>"), v);
        }
    }
    out.replace("as_of T", &format!("as_of {}", ids["T"]))
}

#[derive(serde::Deserialize)]
struct RefFile {
    query: Vec<RefQuery>,
}

#[derive(serde::Deserialize)]
struct RefQuery {
    id: String,
    sqq: String,
}

/// The 24 reference queries with placeholders bound, as `(id, text)`.
pub fn reference_queries() -> Vec<(String, String)> {
    let text = std::fs::read_to_string(fixtures().join("reference_queries.toml")).unwrap();
    let f: RefFile = toml::from_str(&text).unwrap();
    f.query.into_iter().map(|q| (q.id, bind(&q.sqq))).collect()
}

/// Every dataset present, plus the saved universe used by Q09.
pub fn probe_all() -> DatasetProbe {
    let mut p = DatasetProbe::all_present();
    p.saved_universes
        .insert("excluded".to_owned(), bind("ids(\"FIGI:<C>\")"));
    p.saved_universes.insert(
        "br_large".to_owned(),
        "screen(members(\"IDX:IBOV\"), mkt.market_cap > 10bn)".to_owned(),
    );
    p
}

pub fn root() -> &'static Path {
    Path::new(ROOT)
}

/// The reference instant `T`.
pub fn t() -> String {
    ids()["T"].clone()
}

/// Compiles against the all-datasets probe.
pub fn compile(text: &str) -> Result<CompiledQuery, QueryError> {
    compile_text(text, &probe_all(), root())
}

/// Compiles `select x = <expr>` for one fixture instrument.
pub fn compile_expr(expr: &str) -> Result<CompiledQuery, QueryError> {
    compile(&bind(&format!(
        "universe ids(\"FIGI:<A>\") | select x = {expr} | as_of T adjust raw"
    )))
}

/// Asserts that `text` fails with `code` and that the span lies inside the text.
pub fn expect_code(text: &str, code: &str) -> QueryError {
    match compile(text) {
        Ok(_) => panic!("expected {code} for: {text}"),
        Err(e) => {
            assert_eq!(e.code.code(), code, "wrong code for `{text}`: {e}");
            assert!(
                e.span.end as usize <= text.len(),
                "span outside text for `{text}`: {e}"
            );
            e
        }
    }
}

/// One query per production (stage, universe term, operator, literal kind, argument form,
/// parameter-value kind, option). `T` and `<A>` are bound by `support::bind`.
pub const PRODUCTIONS: &[&str] = &[
    // stages
    "universe ids(\"FIGI:<A>\") | select px.close | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\", \"FIGI:<B>\") | let a = px.close | let b = a * 2 | where a > 1 | where b < 100 | select x = a, y = b | select z = a + b | as_of T adjust raw",
    "universe members(\"IDX:IBOV\") | group by s = ref.sector, ref.country | select n = xs.count(px.close), k = 1 | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | select c = px.close | dates 2024-01-01..2024-06-30 freq W fill prev(3) | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | select c = px.close | dates 2024-01-01T00:00:00Z..-1D freq M fill none | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | select c = px.close | dates -1Y..0D freq Q fill prev | as_of T pit fixed adjust split_adjusted currency \"USD\"",
    "universe ids(\"FIGI:<A>\") | select c = px.close | dates -5Y..-1Y freq Y | as_of 2026-12-04T18:00:00-03:00 pit rolling adjust total_return",
    "universe members(\"IDX:IBOV\") | select c = px.close | order c desc | limit 5 | shape long | as_of T adjust raw",
    "universe members(\"IDX:IBOV\") | select c = px.close | order c asc | as_of T adjust raw",
    "universe members(\"IDX:IBOV\") | select c = px.close | order c | shape wide | as_of T adjust raw",
    "universe members(\"IDX:IBOV\") | select c = px.close | options nulls = keep, sort = id_date, date_format = date, scale = none, addcols = none | as_of T adjust raw",
    "universe members(\"IDX:IBOV\") | select c = px.close | options nulls = drop_empty_rows, scale = k, addcols = meta, date_format = timestamp | as_of T adjust raw",
    "universe members(\"IDX:IBOV\") | select c = px.close | options nulls = drop_any, sort = date_id, scale = tn | as_of T adjust raw",
    // universe terms and set algebra
    "universe watchlist(\"core\") + saved(\"excluded\") | select c = px.close | as_of T adjust raw",
    "universe members(\"IDX:IBOV\") & (members(\"IDX:SMLL\") - ids(\"FIGI:<C>\")) | select c = px.close | as_of T adjust raw",
    "universe screen(members(\"IDX:IBOV\"), px.close > 10 and not ref.sector == \"banks\") | select c = px.close | as_of T adjust raw",
    "universe holdings(\"ODI:<FUND>\", at = -1M) | select w = member.weight | as_of T",
    "universe holdings(\"ODI:<FUND>\", at = 2026-06-30) | select w = member.weight | as_of T",
    "universe holdings(\"PORT:core_br\") | select q = member.quantity | as_of T",
    "universe portfolio(\"core_br\") | select q = member.quantity | as_of T",
    "universe peers(\"FIGI:<A>\") | select c = px.close | as_of T adjust raw",
    "universe peers(\"FIGI:<A>\", scheme = \"curated:big5\") | select r = member.rank | as_of T",
    "universe all(sector = \"energy\", country = (\"BR\", \"US\"), asset_class = \"equity\", mic = \"BVMF\", currency = \"BRL\") | select c = px.close | as_of T adjust raw",
    "universe listing(members(\"IDX:IBOV\"), mic = \"BVMF\") | select c = px.close | as_of T adjust raw",
    "universe primary(ids(\"FIGI:<A>\", \"LEI:<LEI>\", \"ODI:odi-x\")) | select c = px.close | as_of T adjust raw",
    // expressions: precedence, unary, power (right-assoc), comparisons, in, between
    "universe ids(\"FIGI:<A>\") | select x = -px.close + 2 * 3 - 4 / 5 ^ 2 ^ 1, y = (px.close - 1) * -2 | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | where px.close == 1 or px.close != 2 and px.close < 3 or px.close <= 4 or px.close > 5 or px.close >= 6 | select c = px.close | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | where ref.sector in (\"energy\", \"banks\") and ref.country not in (\"US\") | select c = px.close | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | where px.close between 1 and 10 and px.open not between 2bn and 5.5m | select c = px.close | as_of T adjust raw",
    // literals
    "universe ids(\"FIGI:<A>\") | select a = 1, b = 2.5, c = 1e9, d = 3k, e = 1.5e3k, f = \"s\\\"q\\\\\", g = true, h = false, i = null, j = 2024-01-02, k = 2024-01-02T03:04:05Z | as_of T",
    "universe ids(\"FIGI:<A>\") | select d = eval_date() - 3B, e = eval_date() + 2M, f = eval_date() - 1Y, g = eval_date() - 2W, h = eval_date() - 1Q, i = eval_date() - 10D | as_of T",
    // calls, named params, metadata accessors, enum and word values, tuples, `all`
    "universe ids(\"FIGI:<A>\") | select a = px.close.known_at, b = fa.revenue(period = FY).period_end, c = fa.revenue.currency, d = ref.currency.known_at, e = px.close.date, f = fa.eps_diluted(period = FY).vintage_id | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | select a = ts.max(px.high, all), b = ts.quantile(px.return, 0.05, 1Y, min_obs = 50), c = xs.zscore(px.close, by = (ref.sector, ref.country)) | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | select a = est.eps(period = FQ, offset = 1..4, stat = median, source = guidance) | as_of T",
    "universe ids(\"FIGI:<A>\") | select a = fa.revenue(period = FQ, fiscal = 2022Q1..2023Q4) | as_of T",
    "universe ids(\"FIGI:<A>\") | select a = fa.revenue(period = FY, fiscal = FY2022, calendarize = true) | as_of T",
    "universe ids(\"FIGI:<A>\") | select a = px.close(dates = -1M..0D, freq = W, fill = prev(2), currency = \"USD\"), b = px.volume(scale = m) | as_of T adjust raw",
    "universe ids(\"FIGI:<A>\") | select a = macro(\"BR_IPCA\", include_preliminary = true), b = kpi(\"net_debt\", review = \"any\"), c = fx.close(\"USDBRL\") | as_of T",
    "universe ids(\"FIGI:<A>\") | select b = ts.beta(px.return, of(\"FIGI:<BENCH>\", px.return), 252B), c = rolling(px.return, 63B, std, 10) | as_of T adjust raw",
];
