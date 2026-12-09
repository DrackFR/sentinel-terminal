//! "No user string in SQL text" property test (SPEC-0015 §7 [M1]): 10,000 seeded random
//! literal strings, placed in every string-literal position of SQQ, never appear in the
//! generated SQL and always appear among the bound parameters.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use sentinel_squant::query::SqlValue;

/// Deterministic xorshift64* generator (no property-testing crate needed).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const ALPHABET: &[char] = &[
    'a', 'b', 'c', 'x', 'y', 'z', 'A', 'B', 'Q', 'Z', '0', '1', '7', '9', ' ', '\'', '"', '\\',
    ';', '-', '/', '*', '(', ')', ',', '.', '$', '%', '_', '|', '=', '<', '>', '?', ':', '\t',
    '\n', 'é', 'ç', 'ß', '中', '😀', '\u{0}',
];

/// Random string with at least one SQL-meaningful character and length 10..40.
fn random_string(rng: &mut Rng, no_ws: bool) -> String {
    loop {
        let len = 10 + rng.below(30);
        let mut s = String::new();
        for _ in 0..len {
            let c = ALPHABET[rng.below(ALPHABET.len())];
            if no_ws && (c.is_whitespace() || c.is_control()) {
                continue;
            }
            s.push(c);
        }
        if s.chars().count() >= 10
            && s.chars().any(|c| matches!(c, '\'' | ';' | '-' | '"' | '$'))
            && s.len() <= 256
        {
            return s;
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// String-literal positions. `{}` is replaced by the escaped random string.
const TEMPLATES: &[(&str, bool)] = &[
    ("universe ids(\"FIGI:<A>\") | where ref.name == \"{}\" | select c = px.close | as_of T adjust raw", false),
    ("universe ids(\"FIGI:<A>\") | select c = contains(ref.name, \"{}\") | as_of T", false),
    ("universe ids(\"FIGI:<A>\") | select c = starts_with(ref.name, \"{}\") or ends_with(ref.sector, \"{}\") | as_of T", false),
    ("universe ids(\"FIGI:<A>\") | where ref.sector in (\"{}\", \"x\") | select c = px.close | as_of T adjust raw", false),
    ("universe ids(\"FIGI:<A>\") | select c = if_else(ref.name == \"{}\", 1, 0) | as_of T", false),
    ("universe ids(\"FIGI:<A>\") | select c = concat(ref.name, \"{}\") | as_of T", false),
    ("universe members(\"IDX:{}\") | select c = px.close | as_of T adjust raw", true),
    ("universe watchlist(\"{}\") | select c = px.close | as_of T adjust raw", false),
    ("universe all(sector = \"{}\") | select c = px.close | as_of T adjust raw", false),
    ("universe holdings(\"PORT:{}\") | select q = member.quantity | as_of T", false),
    ("universe peers(\"FIGI:<A>\", scheme = \"curated:{}\") | select r = member.rank | as_of T", false),
    ("universe holdings(\"ODI:{}\") | select w = member.weight | as_of T", true),
    ("universe ids(\"FIGI:<A>\") | select m = macro(\"{}\") | as_of T", true),
    ("universe ids(\"FIGI:<A>\") | select k = kpi(\"{}\", review = \"any\") | as_of T", false),
    ("universe ids(\"FIGI:<A>\", \"ODI:{}\") | select c = px.close | as_of T adjust raw", true),
    ("universe screen(all(country = \"BR\"), ref.name != \"{}\") | group by ref.sector | select n = xs.count(px.close) | as_of T adjust raw", false),
];

#[test]
fn no_user_string_reaches_sql_text() {
    let mut rng = Rng(0x5EED_2026_1208_0015);
    let mut compiled = 0usize;
    for i in 0..10_000 {
        let (tmpl, no_ws) = TEMPLATES[i % TEMPLATES.len()];
        let s = random_string(&mut rng, no_ws);
        let text = support::bind(tmpl).replace("{}", &escape(&s));
        match support::compile(&text) {
            Ok(c) => {
                compiled += 1;
                assert!(
                    !c.sql.contains(&s),
                    "user string reached SQL text: {s:?}\n{text}"
                );
                // The value is bound (possibly inside a prefixed literal body).
                let bound = c.params.iter().any(|p| matches!(&p.value, SqlValue::Utf8(v) if v.contains(&s) || s.contains(v.as_str()) && !v.is_empty()));
                assert!(
                    bound,
                    "user string not found among parameters: {s:?}\n{text}"
                );
                // Parameter placeholders are the only `$` in the SQL text.
                assert_eq!(
                    c.sql.matches('$').count(),
                    c.sql.matches("::").count().min(c.sql.matches('$').count())
                );
            }
            Err(e) => {
                // Only identifier validation may reject a random body (no SQL produced at all).
                assert!(
                    matches!(e.code.code(), "E202" | "E201" | "E400" | "E102"),
                    "{e}\n{text}"
                );
            }
        }
    }
    assert!(
        compiled >= 8_000,
        "only {compiled} of 10,000 random literals compiled"
    );
}

#[test]
fn identifiers_and_aliases_never_reach_sql_text() {
    let text = support::bind(
        "universe ids(\"FIGI:<A>\") | let zzzletname = px.close | select zzzaliasname = zzzletname * 2 | order zzzaliasname | as_of T adjust raw",
    );
    let c = support::compile(&text).unwrap();
    assert!(!c.sql.contains("zzz"), "{}", c.sql);
    assert_eq!(c.output_schema.field(2).name(), "zzzaliasname");
    // Host paths are single-quoted with quotes doubled.
    let c = sentinel_squant::query::compile_text(
        &text,
        &support::probe_all(),
        std::path::Path::new("/data/o'brien"),
    )
    .unwrap();
    assert!(
        c.sql.contains("'/data/o''brien/raw_ohlcv/**/*.parquet'"),
        "{}",
        c.sql
    );
}
