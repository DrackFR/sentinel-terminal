//! SPEC-0028 §4.7 golden corpus: accounting over `tests/corpus/**` and the 19 executed
//! cases, each run through a per-id adapter over the case's own `inputs` / `expected`.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![allow(
    clippy::print_stdout,
    reason = "the runner prints its accounting line (§7)"
)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use jiff::civil::{Date, Weekday};
use jiff::Timestamp;
use sentinel_core::calendar::{
    easter, holidays, Anbima, B3Sessions, CalendarError, CalendarId, SP_CLOSURES,
};
use sentinel_core::{DataHubTopic, DataProvider, ExchangeMic, ProviderRequest, SeriesId};
use sentinel_providers::http::ScriptedTransport;
use sentinel_providers::official::bcb::{
    parse_ptax, Bcb, BcbConfig, BcbPayload, Currency, PtaxBulletin, PtaxQuote,
};
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

const CASE_FILES: [&str; 10] = [
    "calendars.json",
    "corporate_actions.json",
    "fx_rebalancing.json",
    "official.json",
    "options.json",
    "performance.json",
    "pit.json",
    "portfolio_reconcile.json",
    "rates.json",
    "risk.json",
];

const EXECUTED: [&str; 19] = [
    "CAL-EASTER",
    "CAL-BR-HOLIDAYS",
    "CAL-BR-DU",
    "CAL-B3-SESSIONS",
    "CAL-NYSE-HOLIDAYS",
    "OFF-ANBIMA-DU",
    "OFF-CDI-DAYS-BCB",
    "OFF-B3-SESSIONS",
    "OFF-B3-SP-CLOSURES",
    "OFF-B3-SESSIONS-2010-2018",
    "OFF-B3-SP-CLOSURES-2010-2018",
    "OFF-B3-SESSIONS-1998-2009",
    "OFF-B3-CLOSURES-1998-2009",
    "OFF-NYSE-HOLIDAYS",
    "OFF-NYSE-HOLIDAYS-ARCHIVE",
    "OFF-B3-SESSIONS-BEFORE-1998",
    "OFF-PTAX",
    "OFF-PTAX-YEAR-END",
    "OFF-CDI-POINTS",
];

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(corpus_dir().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn json(rel: &str) -> Value {
    sonic_rs::from_str(&read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn fixture(name: &str) -> Value {
    json(&format!("fixtures/{name}.json"))
}

fn toml_ids(rel: &str) -> Vec<(String, String)> {
    let table: toml::Table = read(rel).parse().unwrap();
    table["case"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap().to_owned(),
                c["owner"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

// ------------------------------------------------------------------ JSON helpers

fn date(v: &Value) -> Date {
    v.as_str().unwrap().parse().unwrap()
}

fn dates(v: &Value) -> Vec<Date> {
    v.as_array().unwrap().iter().map(date).collect()
}

fn f64s(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn i16_of(v: &Value) -> i16 {
    i16::try_from(v.as_i64().unwrap()).unwrap()
}

/// `{"<year>": <value>}` as `(year, value)` pairs.
fn by_year(v: &Value) -> Vec<(i16, &Value)> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, x)| (k.parse().unwrap(), x))
        .collect()
}

fn close(case: &str, what: &str, got: f64, want: f64, tol: f64) {
    assert!(
        (got - want).abs() <= tol,
        "{case} {what}: got {got}, want {want} (tol {tol})"
    );
}

fn tol(case: &Value, key: &str) -> f64 {
    case["tolerances"][key].as_f64().unwrap()
}

fn weekdays(year: i16) -> impl Iterator<Item = Date> {
    let first = Date::new(year, 1, 1).unwrap();
    (0..first.days_in_year())
        .map(move |i| first.checked_add(jiff::Span::new().days(i)).unwrap())
        .filter(|d| !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday))
}

/// ANBIMA business days on which B3 held no session.
fn closed_national_business_days(year: i16) -> Vec<Date> {
    weekdays(year)
        .filter(|d| Anbima::is_business_day(*d).unwrap() && !B3Sessions::is_session(*d).unwrap())
        .collect()
}

fn xnys() -> CalendarId {
    CalendarId::Mic(ExchangeMic::parse("XNYS").unwrap())
}

fn sao_paulo_local(ts: Timestamp) -> (Date, String) {
    let z = ts.in_tz("America/Sao_Paulo").unwrap();
    (z.date(), format!("{:02}:{:02}", z.hour(), z.minute()))
}

fn ptax(fx: &Value, ccy: &str) -> Vec<PtaxQuote> {
    let body = sonic_rs::to_string(&fx[ccy]).unwrap();
    parse_ptax(Currency::parse(ccy).unwrap(), body.as_bytes()).unwrap()
}

fn closes(quotes: &[PtaxQuote]) -> Vec<&PtaxQuote> {
    quotes
        .iter()
        .filter(|q| q.bulletin == PtaxBulletin::Close)
        .collect()
}

fn bulletin_label(b: PtaxBulletin) -> &'static str {
    match b {
        PtaxBulletin::Open => "OPEN",
        PtaxBulletin::Mid => "MID",
        PtaxBulletin::Close => "CLOSE",
    }
}

// ------------------------------------------------------------------ adapters

fn nyse_years(id: &str, expected: &Value) {
    for (year, want) in by_year(expected) {
        assert_eq!(holidays(&xnys(), year).unwrap(), dates(want), "{id} {year}");
    }
}

fn sessions_per_year(id: &str, expected: &Value) {
    for (year, want) in by_year(&expected["sessions_per_year"]) {
        assert_eq!(
            i64::from(B3Sessions::sessions_in_year(year).unwrap()),
            want.as_i64().unwrap(),
            "{id} sessions {year}"
        );
    }
}

/// Weekdays of the `[first, last]` year span, minus `handed_off` dates compared by another case.
fn weekdays_compared(id: &str, years: &Value, handed_off: usize, expected: &Value) {
    let (a, b) = (i16_of(&years[0]), i16_of(&years[1]));
    let n: usize = (a..=b).map(|y| weekdays(y).count()).sum();
    assert_eq!(
        (n - handed_off) as i64,
        expected["weekdays_compared"].as_i64().unwrap(),
        "{id}"
    );
}

fn all_sessions(id: &str, key: &str, expected: &Value) {
    for d in dates(&expected[key]) {
        assert!(B3Sessions::is_session(d).unwrap(), "{id} {key} {d}");
    }
}

fn closed_by_year(id: &str, expected: &Value) {
    for (year, want) in by_year(&expected["closed_national_business_days"]) {
        assert_eq!(
            closed_national_business_days(year),
            dates(want),
            "{id} closed national business days {year}"
        );
    }
}

fn no_session_on(id: &str, input_dates: &Value) {
    for d in dates(input_dates) {
        assert!(!B3Sessions::is_session(d).unwrap(), "{id} {d}");
        assert!(SP_CLOSURES.contains(&d), "{id} {d} not in SP_CLOSURES");
    }
}

fn run_case(id: &str, case: &Value) {
    let inputs = &case["inputs"];
    let expected = &case["expected"];
    match id {
        "CAL-EASTER" => {
            let got: Vec<Date> = inputs["years"]
                .as_array()
                .unwrap()
                .iter()
                .map(|y| easter(i16_of(y)).unwrap())
                .collect();
            assert_eq!(got, dates(&expected["easter"]), "{id}");
        }
        "CAL-BR-HOLIDAYS" => {
            for (year, want) in by_year(expected) {
                assert_eq!(Anbima::holidays(year).unwrap(), dates(want), "{id} {year}");
            }
        }
        "CAL-BR-DU" => {
            let du: Vec<i64> = inputs["intervals"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| i64::from(Anbima::business_days(date(&p[0]), date(&p[1])).unwrap()))
                .collect();
            let want: Vec<i64> = expected["du"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_i64().unwrap())
                .collect();
            assert_eq!(du, want, "{id} du");
            let add: Vec<Date> = inputs["add"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    let n = i32::try_from(p[1].as_i64().unwrap()).unwrap();
                    Anbima::add_business_days(date(&p[0]), n).unwrap()
                })
                .collect();
            assert_eq!(add, dates(&expected["add"]), "{id} add");
        }
        "CAL-B3-SESSIONS" => {
            let ds = dates(&inputs["dates"]);
            let session: Vec<bool> = ds
                .iter()
                .map(|d| B3Sessions::is_session(*d).unwrap())
                .collect();
            let business: Vec<bool> = ds
                .iter()
                .map(|d| Anbima::is_business_day(*d).unwrap())
                .collect();
            let want = |k: &str| -> Vec<bool> {
                expected[k]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|b| b.as_bool().unwrap())
                    .collect()
            };
            assert_eq!(session, want("session"), "{id} session");
            assert_eq!(business, want("business_day"), "{id} business_day");
        }
        "CAL-NYSE-HOLIDAYS" | "OFF-NYSE-HOLIDAYS" | "OFF-NYSE-HOLIDAYS-ARCHIVE" => {
            nyse_years(id, expected);
        }
        "OFF-ANBIMA-DU" => {
            let (a, b) = (i16_of(&inputs["years"][0]), i16_of(&inputs["years"][1]));
            let table = by_year(&expected["du_per_year"]);
            assert_eq!(table.len(), usize::try_from(b - a + 1).unwrap(), "{id}");
            for (year, want) in table {
                let du = Anbima::business_days(
                    Date::new(year, 1, 1).unwrap(),
                    Date::new(year + 1, 1, 1).unwrap(),
                )
                .unwrap();
                assert_eq!(i64::from(du), want.as_i64().unwrap(), "{id} {year}");
            }
        }
        "OFF-CDI-DAYS-BCB" => {
            let (a, b) = (i16_of(&inputs["years"][0]), i16_of(&inputs["years"][1]));
            let table = &fixture("bcb_sgs_cdi")["sgs12_days_per_year"]["years"];
            let mut total = 0;
            for year in a..=b {
                let row = &table[year.to_string().as_str()];
                let du = Anbima::business_days(
                    Date::new(year, 1, 1).unwrap(),
                    Date::new(year + 1, 1, 1).unwrap(),
                )
                .unwrap();
                let observations = row["observations"].as_i64().unwrap();
                assert_eq!(i64::from(du), observations, "{id} observations {year}");
                let no_rate: Vec<Date> = weekdays(year)
                    .filter(|d| Anbima::is_holiday(*d).unwrap())
                    .collect();
                assert_eq!(no_rate, dates(&row["weekdays_without_rate"]), "{id} {year}");
                total += observations;
            }
            assert_eq!(total, 6281, "{id} total observations");
        }
        "OFF-B3-SESSIONS" => {
            sessions_per_year(id, expected);
            let years = &inputs["years"];
            let n = years.as_array().unwrap().len();
            let span = Value::from(vec![years[0].clone(), years[n - 1].clone()]);
            // The São Paulo closures of 2019 and 2021 are compared in OFF-B3-SP-CLOSURES.
            let handed_off = inputs["left_to_OFF-B3-SP-CLOSURES"]
                .as_array()
                .unwrap()
                .len();
            weekdays_compared(id, &span, handed_off, expected);
            all_sessions(id, "trading_on_sao_paulo_holidays", expected);
            all_sessions(id, "late_open_is_a_session", expected);
            no_session_on(id, &inputs["left_to_OFF-B3-SP-CLOSURES"]);
        }
        "OFF-B3-SP-CLOSURES" => {
            let events = expected["events"].as_array().unwrap().len();
            assert_eq!(events, inputs["dates"].as_array().unwrap().len(), "{id}");
            assert!(expected["session"]
                .as_array()
                .unwrap()
                .iter()
                .all(|b| !b.as_bool().unwrap()));
            no_session_on(id, &inputs["dates"]);
        }
        "OFF-B3-SESSIONS-2010-2018" => {
            sessions_per_year(id, expected);
            weekdays_compared(id, &inputs["years"], 0, expected);
            closed_by_year(id, expected);
            all_sessions(id, "shortened_sessions_2014_world_cup", expected);
            // Method check: 2019-2021 closures derive the same way.
            let (a, b) = (
                i16_of(&inputs["method_check_years"][0]),
                i16_of(&inputs["method_check_years"][1]),
            );
            for year in a..=b {
                let closed = closed_national_business_days(year);
                assert!(closed.contains(&B3Sessions::year_end_closure(year).unwrap()));
            }
        }
        "OFF-B3-SP-CLOSURES-2010-2018" => {
            assert!(!expected["session"].as_bool().unwrap());
            no_session_on(id, &inputs["dates"]);
            let in_window = SP_CLOSURES
                .iter()
                .filter(|d| (2010..=2021).contains(&d.year()))
                .count();
            assert_eq!(
                in_window as i64,
                expected["all_local_closures_2010_2021"].as_i64().unwrap(),
                "{id}"
            );
        }
        "OFF-B3-SESSIONS-1998-2009" => {
            sessions_per_year(id, expected);
            weekdays_compared(id, &inputs["years"], 0, expected);
            closed_by_year(id, expected);
            all_sessions(id, "sessions_on_20_nov_before_the_city_holiday", expected);
            all_sessions(id, "session_on", expected);
        }
        "OFF-B3-CLOSURES-1998-2009" => {
            assert!(!expected["session"].as_bool().unwrap());
            no_session_on(id, &inputs["dates"]);
            for d in dates(&inputs["holy_thursday"]) {
                assert!(
                    !B3Sessions::is_session(d).unwrap(),
                    "{id} holy thursday {d}"
                );
            }
            assert_eq!(
                SP_CLOSURES.len() as i64,
                expected["all_closures_1998_2021"].as_i64().unwrap(),
                "{id}"
            );
        }
        "OFF-B3-SESSIONS-BEFORE-1998" => {
            assert_eq!(
                B3Sessions::VALID_FROM,
                date(&expected["valid_from"]),
                "{id}"
            );
            let (a, b) = (i16_of(&inputs["years"][0]), i16_of(&inputs["years"][1]));
            for year in a..=b {
                let first = Date::new(year, 1, 1).unwrap();
                for i in 0..first.days_in_year() {
                    let d = first.checked_add(jiff::Span::new().days(i)).unwrap();
                    assert!(
                        matches!(
                            B3Sessions::is_session(d),
                            Err(CalendarError::OutsideCoverage { .. })
                        ),
                        "{id} {d}"
                    );
                }
            }
        }
        "OFF-PTAX" => run_ptax(id, case),
        "OFF-PTAX-YEAR-END" => run_ptax_year_end(id, case),
        "OFF-CDI-POINTS" => run_cdi_points(id, case),
        other => panic!("no adapter for {other}"),
    }
}

fn run_ptax(id: &str, case: &Value) {
    let expected = &case["expected"];
    let fx = fixture("bcb_ptax");
    let usd = ptax(&fx, "USD");
    let usd_closes = closes(&usd);
    let fixing_dates: Vec<Date> = usd_closes
        .iter()
        .map(|q| sao_paulo_local(q.quoted_at).0)
        .collect();
    assert_eq!(
        fixing_dates,
        dates(&expected["fixing_dates"]),
        "{id} fixing dates"
    );
    let t = tol(case, "fixing");
    for (q, (ask, bid)) in usd_closes.iter().zip(
        f64s(&expected["usd_close_ask"])
            .into_iter()
            .zip(f64s(&expected["usd_close_bid"])),
    ) {
        close(id, "usd ask", q.ask, ask, t);
        close(id, "usd bid", q.bid, bid, t);
    }
    let eur = ptax(&fx, "EUR");
    let eur_closes = closes(&eur);
    assert_eq!(eur_closes.len(), 4, "{id}");
    for (q, ask) in eur_closes.iter().zip(f64s(&expected["eur_close_ask"])) {
        close(id, "eur ask", q.ask, ask, t);
    }
    for (q, parity) in eur_closes.iter().zip(f64s(&expected["eur_parity_ask"])) {
        close(id, "eur parity", q.parity_ask, parity, tol(case, "parity"));
    }
    // Ash Wednesday (2024-02-14): the market opens at 13:00; the first bulletin follows.
    let ash = Date::new(2024, 2, 14).unwrap();
    let open = usd
        .iter()
        .find(|q| q.bulletin == PtaxBulletin::Open && sao_paulo_local(q.quoted_at).0 == ash)
        .unwrap();
    assert_eq!(
        sao_paulo_local(open.quoted_at).1,
        expected["ash_wednesday_open"].as_str().unwrap(),
        "{id}"
    );
    // Carried fixing: the latest close at or before the date.
    let carried_at = |d: Date| {
        usd_closes
            .iter()
            .rev()
            .find(|q| sao_paulo_local(q.quoted_at).0 <= d)
            .unwrap()
            .ask
    };
    for (day, want) in expected["carried"].as_object().unwrap().iter() {
        close(
            id,
            "carried",
            carried_at(day.parse().unwrap()),
            want.as_f64().unwrap(),
            t,
        );
    }
    // Carnaval Tuesday (2024-02-13) reads the two latest fixings before it, newest first.
    let carnaval_tuesday = Date::new(2024, 2, 13).unwrap();
    let matrix: Vec<Date> = fixing_dates
        .iter()
        .rev()
        .filter(|d| **d <= carnaval_tuesday)
        .take(2)
        .copied()
        .collect();
    assert_eq!(
        matrix,
        dates(&expected["matrix_date_on_carnaval_tuesday"]),
        "{id}"
    );
    // The EUR/USD cross rebuilt from the two BRL selling rates reproduces the parity.
    for ((e, u), parity) in eur_closes
        .iter()
        .zip(usd_closes.iter())
        .zip(f64s(&expected["eur_parity_ask"]))
    {
        close(id, "eur cross", e.ask / u.ask, parity, tol(case, "parity"));
    }
    let usd_series = &case["inputs"]["usd_series"];
    for ((day, px), want) in dates(&usd_series["dates"])
        .into_iter()
        .zip(f64s(&usd_series["close"]))
        .zip(f64s(&expected["brl_close"]))
    {
        close(
            id,
            "brl close",
            px * carried_at(day),
            want,
            tol(case, "brl"),
        );
    }
}

fn run_ptax_year_end(id: &str, case: &Value) {
    let expected = &case["expected"];
    let fx = fixture("bcb_ptax_2024_year_end");
    let t = tol(case, "fixing");
    let usd = ptax(&fx, "USD");
    let usd_closes = closes(&usd);
    let fixing_dates: Vec<Date> = usd_closes
        .iter()
        .map(|q| sao_paulo_local(q.quoted_at).0)
        .collect();
    assert_eq!(fixing_dates, dates(&expected["fixing_dates"]), "{id}");
    for (q, ask) in usd_closes.iter().zip(f64s(&expected["usd_close_ask"])) {
        close(id, "usd ask", q.ask, ask, t);
    }
    for (key, day) in [
        ("usd_bulletins_30_dec", Date::new(2024, 12, 30).unwrap()),
        ("usd_bulletins_31_dec", Date::new(2024, 12, 31).unwrap()),
    ] {
        let got: Vec<(&str, String, f64)> = usd
            .iter()
            .filter(|q| sao_paulo_local(q.quoted_at).0 == day)
            .map(|q| {
                (
                    bulletin_label(q.bulletin),
                    sao_paulo_local(q.quoted_at).1,
                    q.ask,
                )
            })
            .collect();
        let want = expected[key].as_array().unwrap();
        assert_eq!(got.len(), want.len(), "{id} {key}");
        for (g, w) in got.iter().zip(want.iter()) {
            assert_eq!(g.0, w[0].as_str().unwrap(), "{id} {key}");
            assert_eq!(g.1, w[1].as_str().unwrap(), "{id} {key}");
            close(id, key, g.2, w[2].as_f64().unwrap(), t);
        }
    }
    let dec30 = Date::new(2024, 12, 30).unwrap();
    let close_on = |ccy: &str, day: Date| -> PtaxQuote {
        *closes(&ptax(&fx, ccy))
            .into_iter()
            .find(|q| sao_paulo_local(q.quoted_at).0 == day)
            .unwrap()
    };
    for (ccy, want) in expected["close_ask_30_dec"].as_object().unwrap().iter() {
        close(id, ccy, close_on(ccy, dec30).ask, want.as_f64().unwrap(), t);
    }
    // Type B (US dollars per unit): the published selling parity, rebuilt as the
    // currency's BRL selling rate over the dollar's. Type A (units per US dollar): the
    // published buying parity, rebuilt as the dollar's BRL selling rate over the currency's.
    let usd_ask = close_on("USD", dec30).ask;
    for (ccy, want) in expected["parity_30_dec"].as_object().unwrap().iter() {
        let want = want.as_f64().unwrap();
        let tolerance = if ccy == "JPY" {
            tol(case, "parity_jpy")
        } else {
            tol(case, "parity")
        };
        let q = close_on(ccy, dec30);
        let (published, rebuilt) = match expected["type"][ccy].as_str().unwrap() {
            "A" => (q.parity_bid, usd_ask / q.ask),
            "B" => (q.parity_ask, q.ask / usd_ask),
            other => panic!("{id}: unknown type {other}"),
        };
        close(id, ccy, published, want, tolerance);
        close(id, ccy, rebuilt, want, tolerance);
    }
    let dec31 = Date::new(2024, 12, 31).unwrap();
    close(
        id,
        "jpy 31 dec",
        close_on("JPY", dec31).ask,
        expected["jpy_close_ask_31_dec"].as_f64().unwrap(),
        t,
    );
}

fn sgs_observations(code: u32, rows: &Value) -> Vec<(Date, f64)> {
    let p = Bcb::with_endpoints(
        common::gateway(&ScriptedTransport::new()),
        BcbConfig::default(),
        "https://example.invalid/sgs",
        "https://example.invalid/focus",
    )
    .unwrap();
    let query = p
        .transform_query(&ProviderRequest {
            topic: DataHubTopic::MacroPit(SeriesId::new(format!("bcb.sgs.{code}")).unwrap()),
            as_of_date: "2026-11-10T12:00:00Z".parse().unwrap(),
            start: Some(Date::new(2023, 12, 1).unwrap()),
            end: Some(Date::new(2026, 11, 10).unwrap()),
        })
        .unwrap();
    let obs = p
        .parse_payload(&BcbPayload {
            bodies: vec![sonic_rs::to_string(rows).unwrap().into_bytes()],
            query,
            captured_at: "2026-11-10T12:00:00Z".parse().unwrap(),
        })
        .unwrap();
    obs.iter().map(|o| (o.observation_date, o.value)).collect()
}

fn run_cdi_points(id: &str, case: &Value) {
    let inputs = &case["inputs"];
    let expected = &case["expected"];
    let fx = fixture("bcb_sgs_cdi");
    // Series 12 (CDI % a.d.) is outside the 35-code catalogue; its rows share the SGS body
    // format, so they run through the same parser under the catalogued 4389 query.
    let daily: BTreeMap<Date, f64> = sgs_observations(4389, &fx["sgs12"]["rows"])
        .into_iter()
        .collect();
    let annual: BTreeMap<Date, f64> = sgs_observations(4389, &fx["sgs4389"]["rows"])
        .into_iter()
        .collect();
    assert_eq!(
        daily.len() as i64,
        expected["observations"].as_i64().unwrap(),
        "{id}"
    );
    let since = date(&inputs["since"]);
    assert_eq!(daily.keys().next(), Some(&since), "{id} first row");
    for ((d, rate), annualised) in dates(&inputs["dates"])
        .into_iter()
        .zip(f64s(&expected["rate_pct_ad"]))
        .zip(f64s(&expected["annualised_pct_aa"]))
    {
        close(id, "rate", daily[&d], rate, tol(case, "rate"));
        close(
            id,
            "annualised",
            annual[&d],
            annualised,
            tol(case, "annualised"),
        );
        let compounded = ((1.0 + daily[&d] / 100.0).powi(252) - 1.0) * 100.0;
        close(
            id,
            "compounded",
            compounded,
            annualised,
            tol(case, "annualised"),
        );
    }
    for d in dates(&inputs["no_rate"]) {
        assert!(!daily.contains_key(&d), "{id} {d} has a rate");
    }
}

// ------------------------------------------------------------------ runner

#[test]
fn corpus_runner() {
    let mut cases: BTreeMap<String, Value> = BTreeMap::new();
    let mut referenced: BTreeSet<String> = BTreeSet::new();
    for file in CASE_FILES {
        let doc = json(file);
        for case in doc["cases"].as_array().unwrap().iter() {
            let id = case["id"].as_str().unwrap().to_owned();
            assert!(case["sentinel_target"].as_str().is_some(), "{id}");
            if let Some(fx) = case["fixtures"].as_array() {
                referenced.extend(fx.iter().map(|f| f.as_str().unwrap().to_owned()));
            }
            assert!(
                cases.insert(id.clone(), case.clone()).is_none(),
                "duplicate {id}"
            );
        }
    }
    let excluded = toml_ids("EXCLUDED.toml");
    let deferred = toml_ids("DEFERRED.toml");
    for (_, owner) in &excluded {
        assert_eq!(owner, "P-01 (PR #8 follow-up)");
    }
    for (id, owner) in &deferred {
        assert!(
            owner.starts_with("SPEC-") || owner == "P-01" || owner == "future",
            "{id}: {owner}"
        );
        assert_eq!(
            cases[id]["sentinel_target"].as_str(),
            Some("deferred"),
            "{id}"
        );
    }

    // Disjoint lists that cover every case.
    let executed: BTreeSet<&str> = EXECUTED.into_iter().collect();
    let deferred_ids: BTreeSet<&str> = deferred.iter().map(|(i, _)| i.as_str()).collect();
    let excluded_ids: BTreeSet<&str> = excluded.iter().map(|(i, _)| i.as_str()).collect();
    assert_eq!(executed.len(), 19);
    assert!(executed.is_disjoint(&deferred_ids));
    assert!(executed.is_disjoint(&excluded_ids));
    assert!(deferred_ids.is_disjoint(&excluded_ids));
    let imported: BTreeSet<&str> = cases.keys().map(String::as_str).collect();
    assert!(imported.is_disjoint(&excluded_ids));
    let union: BTreeSet<&str> = executed.union(&deferred_ids).copied().collect();
    assert_eq!(union, imported);
    assert_eq!(imported.len(), executed.len() + deferred_ids.len());
    let total = imported.len() + excluded_ids.len();
    assert_eq!(total, 89);

    // Every fixture a case references exists; all 22 fixtures were imported.
    let mut fixtures: Vec<String> = std::fs::read_dir(corpus_dir().join("fixtures"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    fixtures.sort();
    for name in &referenced {
        assert!(
            fixtures.contains(&format!("{name}.json")),
            "missing fixture {name}"
        );
    }

    let mut ran = 0;
    for id in EXECUTED {
        run_case(id, &cases[id]);
        ran += 1;
    }
    let line = format!(
        "CORPUS imported={} executed={ran} deferred={} excluded={} total={total} fixtures={}",
        imported.len(),
        deferred_ids.len(),
        excluded_ids.len(),
        fixtures.len()
    );
    println!("{line}");
    assert_eq!(
        line,
        "CORPUS imported=78 executed=19 deferred=59 excluded=11 total=89 fixtures=22"
    );
}

#[test]
fn corpus_names_no_vendor() {
    fn walk(dir: &std::path::Path, hits: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, hits);
            } else if std::fs::read_to_string(&path)
                .unwrap()
                .to_lowercase()
                .contains("brapi")
            {
                hits.push(path.display().to_string());
            }
        }
    }
    let mut hits = Vec::new();
    walk(&corpus_dir(), &mut hits);
    assert!(hits.is_empty(), "{hits:?}");
}
