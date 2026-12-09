//! SPEC-0028 §4.4 calendar vectors, asserted literally (§7 M2).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use jiff::civil::{date, Date};
use jiff::Timestamp;
use sentinel_core::calendar::{
    easter, holidays, market, static_memory_bytes, status, Anbima, B3Sessions, CalendarError,
    CalendarId, Coverage, MarketPhase, MARKETS, SP_CLOSURES,
};
use sentinel_core::ExchangeMic;

fn d(s: &str) -> Date {
    s.parse().unwrap()
}

fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn mic(code: &str) -> CalendarId {
    CalendarId::Mic(ExchangeMic::parse(code).unwrap())
}

// ---------------------------------------------------------------- §4.4.1 Easter

#[test]
fn easter_vectors() {
    let cases = [
        (1943, "1943-04-25"),
        (2000, "2000-04-23"),
        (2008, "2008-03-23"),
        (2011, "2011-04-24"),
        (2019, "2019-04-21"),
        (2023, "2023-04-09"),
        (2024, "2024-03-31"),
        (2025, "2025-04-20"),
        (2026, "2026-04-05"),
        (2038, "2038-04-25"),
        (2285, "2285-03-22"),
    ];
    for (year, want) in cases {
        assert_eq!(easter(year).unwrap(), d(want), "{year}");
    }
}

#[test]
fn easter_is_a_sunday_between_03_22_and_04_25_from_1990_to_2060() {
    for year in 1990..=2060 {
        let e = easter(year).unwrap();
        assert_eq!(e.weekday(), jiff::civil::Weekday::Sunday, "{year}");
        assert!(
            e >= date(year, 3, 22) && e <= date(year, 4, 25),
            "{year}: {e}"
        );
    }
}

#[test]
fn easter_1582_is_outside_coverage() {
    assert!(matches!(
        easter(1582),
        Err(CalendarError::OutsideCoverage { .. })
    ));
}

// ---------------------------------------------------------------- §4.4.2 ANBIMA

#[test]
fn anbima_holiday_counts_and_lists() {
    assert_eq!(Anbima::holidays(2023).unwrap().len(), 12);
    assert_eq!(Anbima::holidays(2024).unwrap().len(), 13);
    assert!(Anbima::is_holiday(d("2024-11-20")).unwrap());
    assert!(!Anbima::is_holiday(d("2023-11-20")).unwrap());
    for day in ["2024-02-12", "2024-02-13", "2024-03-29", "2024-05-30"] {
        assert!(Anbima::is_holiday(d(day)).unwrap(), "{day}");
        assert!(!Anbima::is_business_day(d(day)).unwrap(), "{day}");
    }
}

#[test]
fn anbima_business_days_vectors() {
    let cases = [
        ("2024-12-02", "2025-01-02", 21),
        ("2025-01-01", "2026-01-01", 252),
        ("2024-01-01", "2025-01-01", 253),
        ("2024-02-09", "2024-02-16", 3),
        ("2025-04-14", "2025-04-25", 7),
        ("2025-01-03", "2025-01-06", 1),
        ("2025-01-06", "2025-01-03", 0), // reversed interval
    ];
    for (start, end, du) in cases {
        assert_eq!(
            Anbima::business_days(d(start), d(end)).unwrap(),
            du,
            "[{start}, {end})"
        );
    }
}

#[test]
fn anbima_add_business_days_vectors() {
    let cases = [
        ("2024-02-09", 1, "2024-02-14"),
        ("2024-11-19", 1, "2024-11-21"),
        ("2025-12-24", 2, "2025-12-29"),
        ("2025-04-17", 1, "2025-04-22"),
    ];
    for (start, n, want) in cases {
        assert_eq!(
            Anbima::add_business_days(d(start), n).unwrap(),
            d(want),
            "{start} + {n}"
        );
    }
    assert_eq!(
        Anbima::add_business_days(d("2024-02-14"), -1).unwrap(),
        d("2024-02-09")
    );
}

#[test]
fn anbima_du_per_year_2001_2050() {
    let table: [[i32; 10]; 5] = [
        [250, 253, 253, 252, 251, 249, 250, 254, 250, 251],
        [251, 251, 253, 253, 250, 251, 249, 250, 253, 251],
        [251, 251, 249, 253, 252, 249, 251, 248, 249, 252],
        [252, 252, 251, 248, 249, 253, 249, 251, 251, 250],
        [252, 252, 249, 251, 248, 249, 252, 250, 251, 251],
    ];
    for (decade, row) in table.iter().enumerate() {
        for (i, du) in row.iter().enumerate() {
            let year = 2001 + i16::try_from(decade * 10 + i).unwrap();
            assert_eq!(
                Anbima::business_days(date(year, 1, 1), date(year + 1, 1, 1)).unwrap(),
                *du,
                "{year}"
            );
        }
    }
}

#[test]
fn anbima_and_b3_reject_1997_12_31() {
    let day = d("1997-12-31");
    assert!(matches!(
        Anbima::is_business_day(day),
        Err(CalendarError::OutsideCoverage {
            calendar: "ANBIMA",
            ..
        })
    ));
    assert!(matches!(
        B3Sessions::is_session(day),
        Err(CalendarError::OutsideCoverage { calendar: "B3", .. })
    ));
    assert!(matches!(
        Anbima::is_business_day(d("2100-01-01")),
        Err(CalendarError::OutsideCoverage { .. })
    ));
}

// ---------------------------------------------------------------- §4.4.3 B3

const SP_CLOSURES_LITERAL: &str = "
1998-04-09 1998-07-09 1999-01-25 1999-04-01 1999-07-09 2000-01-25
2001-01-25 2001-07-09 2002-01-25 2002-07-09 2003-07-09 2004-07-09 2005-01-25
2006-01-25 2006-11-20 2007-01-25 2007-07-09 2007-11-20 2008-01-25 2008-07-09 2008-11-20
2009-07-09 2009-11-20 2010-01-25 2010-07-09 2011-01-25 2012-01-25 2012-07-09 2012-11-20
2013-01-25 2013-07-09 2013-11-20 2014-06-12 2014-07-09 2014-11-20 2015-07-09 2015-11-20
2016-01-25 2017-01-25 2017-11-20 2018-01-25 2018-07-09 2018-11-20
2019-01-25 2019-07-09 2019-11-20 2021-01-25 2021-07-09
";

#[test]
fn sp_closures_equal_the_literal_list() {
    let literal: Vec<Date> = SP_CLOSURES_LITERAL.split_whitespace().map(d).collect();
    assert_eq!(literal.len(), 48);
    assert_eq!(SP_CLOSURES.len(), 48);
    assert_eq!(SP_CLOSURES.to_vec(), literal);
    for day in literal {
        assert!(!B3Sessions::is_session(day).unwrap(), "{day}");
    }
}

#[test]
fn b3_valid_from_is_1998() {
    assert_eq!(B3Sessions::VALID_FROM, d("1998-01-01"));
}

#[test]
fn b3_sessions_per_year_2019_2026() {
    let want = [248, 249, 247, 250, 248, 251, 250, 247];
    for (i, n) in want.iter().enumerate() {
        let year = 2019 + i16::try_from(i).unwrap();
        assert_eq!(B3Sessions::sessions_in_year(year).unwrap(), *n, "{year}");
    }
}

#[test]
fn b3_last_business_day_of_the_year_is_closed() {
    for day in [
        "2022-12-30",
        "2023-12-29",
        "2028-12-29",
        "2033-12-30",
        "2034-12-29",
        "2039-12-30",
    ] {
        let day = d(day);
        assert!(Anbima::is_business_day(day).unwrap(), "{day}");
        assert!(!B3Sessions::is_session(day).unwrap(), "{day}");
        assert_eq!(B3Sessions::year_end_closure(day.year()).unwrap(), day);
    }
}

#[test]
fn cal_b3_sessions_vector() {
    let dates = [
        "2024-12-23",
        "2024-12-24",
        "2024-12-27",
        "2024-12-30",
        "2024-12-31",
        "2025-01-02",
        "2024-11-20",
    ];
    let session = [true, false, true, true, false, true, false];
    let business = [true, true, true, true, true, true, false];
    for (i, day) in dates.iter().enumerate() {
        assert_eq!(B3Sessions::is_session(d(day)).unwrap(), session[i], "{day}");
        assert_eq!(
            Anbima::is_business_day(d(day)).unwrap(),
            business[i],
            "{day}"
        );
    }
}

#[test]
fn b3_ash_wednesday_is_a_session() {
    for day in [
        "2019-03-06",
        "2020-02-26",
        "2021-02-17",
        "2022-03-02",
        "2023-02-22",
        "2024-02-14",
        "2025-03-05",
        "2026-02-18",
    ] {
        assert!(B3Sessions::is_session(d(day)).unwrap(), "{day}");
    }
}

#[test]
fn b3_trades_on_sao_paulo_only_holidays_after_2021() {
    for day in [
        "2022-01-25",
        "2023-01-25",
        "2023-11-20",
        "2024-01-25",
        "2020-07-09",
        "2020-11-20",
    ] {
        assert!(B3Sessions::is_session(d(day)).unwrap(), "{day}");
    }
}

#[test]
fn b3_next_and_previous_session() {
    assert_eq!(
        B3Sessions::next_session_after(d("2023-12-28")).unwrap(),
        d("2024-01-02")
    );
    assert_eq!(
        B3Sessions::previous_session_before(d("2024-01-02")).unwrap(),
        d("2023-12-28")
    );
}

// ---------------------------------------------------------------- §4.4.4 markets

struct Want {
    phase: MarketPhase,
    next_open: Option<&'static str>,
    next_close: Option<&'static str>,
}

fn check(id: &CalendarId, at: &str, want: &Want) {
    let st = status(id, ts(at)).unwrap();
    assert_eq!(st.phase, want.phase, "{id:?} @ {at}");
    if let Some(open) = want.next_open {
        assert_eq!(st.next_open, ts(open), "{id:?} @ {at}: next_open");
    }
    match want.next_close {
        Some(close) => assert_eq!(st.next_close, Some(ts(close)), "{id:?} @ {at}"),
        None => assert_eq!(st.next_close.is_some(), st.phase == MarketPhase::Open),
    }
}

#[test]
fn market_status_vectors() {
    use MarketPhase::*;
    let w = |phase, next_open, next_close| Want {
        phase,
        next_open,
        next_close,
    };
    let cases: Vec<(CalendarId, &str, Want)> = vec![
        (
            mic("BVMF"),
            "2026-10-29T19:00:00Z",
            w(Open, None, Some("2026-10-29T20:00:00Z")),
        ),
        (
            mic("XNYS"),
            "2026-10-29T19:00:00Z",
            w(Open, None, Some("2026-10-29T20:00:00Z")),
        ),
        (
            mic("BVMF"),
            "2026-10-29T20:30:00Z",
            w(AfterClose, Some("2026-10-30T13:00:00Z"), None),
        ),
        (
            mic("BVMF"),
            "2026-10-29T12:00:00Z",
            w(BeforeOpen, Some("2026-10-29T13:00:00Z"), None),
        ),
        (
            mic("XNYS"),
            "2026-10-31T15:00:00Z",
            w(Weekend, Some("2026-11-02T14:30:00Z"), None),
        ),
        (mic("XNYS"), "2026-11-26T15:00:00Z", w(Holiday, None, None)),
        (mic("BVMF"), "2026-11-02T15:00:00Z", w(Holiday, None, None)),
        (
            mic("BVMF"),
            "2026-12-23T22:00:00Z",
            w(AfterClose, None, None),
        ),
        (
            mic("XETR"),
            "2026-11-25T10:00:00Z",
            w(Open, None, Some("2026-11-25T16:30:00Z")),
        ),
        (
            mic("XTKS"),
            "2026-11-25T03:00:00Z",
            w(Break, Some("2026-11-25T03:30:00Z"), None),
        ),
        (
            mic("XHKG"),
            "2026-11-25T09:00:00Z",
            w(AfterClose, Some("2026-11-26T01:30:00Z"), None),
        ),
        (
            mic("XLON"),
            "2026-11-28T12:00:00Z",
            w(Weekend, Some("2026-11-30T08:00:00Z"), None),
        ),
        (mic("XLON"), "2026-07-01T07:00:00Z", w(Open, None, None)),
        (mic("XLON"), "2026-12-01T08:00:00Z", w(Open, None, None)),
        (
            CalendarId::Fx,
            "2026-11-25T03:00:00Z",
            w(Open, None, Some("2026-11-27T22:00:00Z")),
        ),
        (
            CalendarId::Fx,
            "2026-11-28T12:00:00Z",
            w(Weekend, Some("2026-11-29T22:00:00Z"), None),
        ),
        (
            CalendarId::CmeGlobex,
            "2026-11-24T22:30:00Z",
            w(Break, Some("2026-11-24T23:00:00Z"), None),
        ),
    ];
    assert_eq!(cases.len(), 17);
    for (id, at, want) in &cases {
        check(id, at, want);
    }
    // "next_open on 2026-12-28": the local date of the next B3 open.
    let st = status(&mic("BVMF"), ts("2026-12-23T22:00:00Z")).unwrap();
    assert_eq!(
        st.next_open.in_tz("America/Sao_Paulo").unwrap().date(),
        d("2026-12-28")
    );
}

#[test]
fn market_holiday_membership_vectors() {
    let cases: [(&str, &[&str], &[&str]); 8] = [
        ("XLON", &["2026-08-31", "2026-12-28"], &[]),
        ("XETR", &["2026-12-24"], &["2026-05-25"]),
        ("XPAR", &[], &["2026-12-24"]),
        ("XSWX", &["2026-05-25"], &[]),
        ("XSTO", &["2026-06-19"], &[]),
        ("XTKS", &["2026-05-06", "2026-09-22"], &["2026-11-24"]),
        ("XTSE", &["2026-10-12"], &[]),
        ("XASX", &["2026-01-26"], &[]),
    ];
    for (code, yes, no) in cases {
        let list = holidays(&mic(code), 2026).unwrap();
        for day in yes {
            assert!(list.contains(&d(day)), "{code} {day} should be a holiday");
        }
        for day in no {
            assert!(!list.contains(&d(day)), "{code} {day} should trade");
        }
    }
}

#[test]
fn nyse_holiday_sets() {
    let sets: [(i16, &str); 8] = [
        (
            2020,
            "01-01 01-20 02-17 04-10 05-25 07-03 09-07 11-26 12-25",
        ),
        (
            2021,
            "01-01 01-18 02-15 04-02 05-31 07-05 09-06 11-25 12-24",
        ),
        (
            2022,
            "01-17 02-21 04-15 05-30 06-20 07-04 09-05 11-24 12-26",
        ),
        (
            2023,
            "01-02 01-16 02-20 04-07 05-29 06-19 07-04 09-04 11-23 12-25",
        ),
        (
            2024,
            "01-01 01-15 02-19 03-29 05-27 06-19 07-04 09-02 11-28 12-25",
        ),
        (
            2026,
            "01-01 01-19 02-16 04-03 05-25 06-19 07-03 09-07 11-26 12-25",
        ),
        (
            2027,
            "01-01 01-18 02-15 03-26 05-31 06-18 07-05 09-06 11-25 12-24",
        ),
        (
            2028,
            "01-17 02-21 04-14 05-29 06-19 07-04 09-04 11-23 12-25",
        ),
    ];
    for (year, list) in sets {
        let want: Vec<Date> = list
            .split_whitespace()
            .map(|md| d(&format!("{year}-{md}")))
            .collect();
        assert_eq!(holidays(&mic("XNYS"), year).unwrap(), want, "{year}");
        assert_eq!(holidays(&mic("XNAS"), year).unwrap(), want, "XNAS {year}");
    }
}

#[test]
fn market_table_and_aliases() {
    assert_eq!(MARKETS.len(), 23);
    assert_eq!(market(&mic("XNAS")).unwrap().id, "XNYS");
    assert_eq!(market(&mic("GLBX")).unwrap().id, "GLBX");
    assert_eq!(market(&CalendarId::CmeGlobex).unwrap().id, "GLBX");
    assert!(matches!(
        market(&mic("ZZZZ")),
        Err(CalendarError::UnknownCalendar(_))
    ));
    assert!(holidays(&mic("XHKG"), 2026).unwrap().is_empty());
    assert_eq!(
        market(&mic("XHKG")).unwrap().date_coverage,
        Coverage::NotModelled
    );
    assert_eq!(market(&mic("BVMF")).unwrap().date_coverage, Coverage::Full);
}

#[test]
fn b3_closes_at_18_without_us_dst() {
    // 2026-11-25: US DST over, B3 closes 18:00 local = 21:00Z.
    let st = status(&mic("BVMF"), ts("2026-11-25T20:30:00Z")).unwrap();
    assert_eq!(st.phase, MarketPhase::Open);
    assert_eq!(st.next_close, Some(ts("2026-11-25T21:00:00Z")));
}

// ---------------------------------------------------------------- §4.4.5 memory

#[test]
fn calendar_memory_is_within_64_kib() {
    let bytes = static_memory_bytes().unwrap();
    assert!(bytes <= 64 * 1024, "{bytes} bytes");
}
