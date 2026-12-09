//! Rule-based exchange holiday sets — SPEC-0028 §4.4.4.
//!
//! Each set yields the **weekday** closures of a year (a holiday that falls on a weekend
//! and is not moved is not a closure). Substitution conventions:
//!
//! - NYSE (`observed`): a Saturday holiday moves to Friday and a Sunday holiday to
//!   Monday; New Year's Day on a Saturday is not observed.
//! - London, Canada and Australia (`next_monday`): a weekend holiday moves to the next
//!   Monday, and 12-25/12-26 are pushed to the next free weekdays (a Saturday 12-25 moves
//!   to Monday and 12-26 to Tuesday).
//! - Japan: a Sunday holiday moves to the next non-holiday day, and a weekday between two
//!   holidays is a holiday.

use jiff::civil::{Date, Weekday};

use super::markets::HolidaySet;
use super::{add_days, easter, is_weekend, ymd, CalendarError};

type R<T> = Result<T, CalendarError>;

/// `n`-th `weekday` of `month` (`n < 0` counts from the end of the month).
fn nth(year: i16, month: i8, n: i8, weekday: Weekday) -> R<Date> {
    ymd(year, month, 1)?
        .nth_weekday_of_month(n, weekday)
        .map_err(CalendarError::jiff)
}

/// NYSE observance: Saturday → Friday, Sunday → Monday.
fn observed(d: Date) -> R<Date> {
    match d.weekday() {
        Weekday::Saturday => add_days(d, -1),
        Weekday::Sunday => add_days(d, 1),
        _ => Ok(d),
    }
}

/// A weekend holiday moved to the next Monday.
fn next_monday(d: Date) -> R<Date> {
    match d.weekday() {
        Weekday::Saturday => add_days(d, 2),
        Weekday::Sunday => add_days(d, 1),
        _ => Ok(d),
    }
}

/// 12-25 and 12-26 with substitute weekdays (UK, Canada, Australia).
fn christmas_pair(year: i16) -> R<[Date; 2]> {
    let xmas = next_monday(ymd(year, 12, 25)?)?;
    let mut boxing = ymd(year, 12, 26)?;
    while is_weekend(boxing) || boxing == xmas {
        boxing = add_days(boxing, 1)?;
    }
    Ok([xmas, boxing])
}

/// `floor(c + 0.242194·(y−1980) − floor((y−1980)/4))`.
fn equinox_day(year: i16, c: f64) -> R<i8> {
    let dy = i32::from(year) - 1980;
    let day = (c + 0.242_194 * f64::from(dy) - f64::from(dy.div_euclid(4))).floor();
    if (1.0..=31.0).contains(&day) {
        // Bounded by the check above.
        Ok(day as i8)
    } else {
        Err(CalendarError::Jiff(format!(
            "equinox formula out of range for {year}"
        )))
    }
}

fn japan(year: i16) -> R<Vec<Date>> {
    let base = vec![
        ymd(year, 1, 1)?,
        nth(year, 1, 2, Weekday::Monday)?,
        ymd(year, 2, 11)?,
        ymd(year, 2, 23)?,
        ymd(year, 3, equinox_day(year, 20.8431)?)?,
        ymd(year, 4, 29)?,
        ymd(year, 5, 3)?,
        ymd(year, 5, 4)?,
        ymd(year, 5, 5)?,
        nth(year, 7, 3, Weekday::Monday)?,
        ymd(year, 8, 11)?,
        nth(year, 9, 3, Weekday::Monday)?,
        ymd(year, 9, equinox_day(year, 23.2488)?)?,
        nth(year, 10, 2, Weekday::Monday)?,
        ymd(year, 11, 3)?,
        ymd(year, 11, 23)?,
    ];
    let mut out = base.clone();
    for &h in &base {
        if h.weekday() == Weekday::Sunday {
            let mut sub = add_days(h, 1)?;
            while base.contains(&sub) {
                sub = add_days(sub, 1)?;
            }
            out.push(sub);
        }
    }
    for &h in &base {
        let mid = add_days(h, 1)?;
        if base.contains(&add_days(h, 2)?) && !base.contains(&mid) && !is_weekend(mid) {
            out.push(mid);
        }
    }
    // Exchange closures around the turn of the year.
    out.extend([ymd(year, 1, 2)?, ymd(year, 1, 3)?, ymd(year, 12, 31)?]);
    Ok(out)
}

fn euro(year: i16) -> R<Vec<Date>> {
    let e = easter(year)?;
    Ok(vec![
        ymd(year, 1, 1)?,
        add_days(e, -2)?,
        add_days(e, 1)?,
        ymd(year, 5, 1)?,
        ymd(year, 12, 25)?,
        ymd(year, 12, 26)?,
    ])
}

fn germany(year: i16) -> R<Vec<Date>> {
    let mut v = euro(year)?;
    v.extend([ymd(year, 12, 24)?, ymd(year, 12, 31)?]);
    Ok(v)
}

fn nyse(year: i16) -> R<Vec<Date>> {
    let mut v = Vec::with_capacity(10);
    let new_year = ymd(year, 1, 1)?;
    match new_year.weekday() {
        Weekday::Saturday => {}
        _ => v.push(observed(new_year)?),
    }
    let e = easter(year)?;
    v.extend([
        nth(year, 1, 3, Weekday::Monday)?,
        nth(year, 2, 3, Weekday::Monday)?,
        add_days(e, -2)?,
        nth(year, 5, -1, Weekday::Monday)?,
        observed(ymd(year, 7, 4)?)?,
        nth(year, 9, 1, Weekday::Monday)?,
        nth(year, 11, 4, Weekday::Thursday)?,
        observed(ymd(year, 12, 25)?)?,
    ]);
    if year >= 2022 {
        v.push(observed(ymd(year, 6, 19)?)?);
    }
    Ok(v)
}

fn london(year: i16) -> R<Vec<Date>> {
    let e = easter(year)?;
    let mut v = vec![
        next_monday(ymd(year, 1, 1)?)?,
        add_days(e, -2)?,
        add_days(e, 1)?,
        nth(year, 5, 1, Weekday::Monday)?,
        nth(year, 5, -1, Weekday::Monday)?,
        nth(year, 8, -1, Weekday::Monday)?,
    ];
    v.extend(christmas_pair(year)?);
    Ok(v)
}

fn canada(year: i16) -> R<Vec<Date>> {
    let e = easter(year)?;
    let may24 = ymd(year, 5, 24)?;
    let victoria = add_days(may24, -i64::from(may24.weekday().to_monday_zero_offset()))?;
    let mut v = vec![
        next_monday(ymd(year, 1, 1)?)?,
        nth(year, 2, 3, Weekday::Monday)?,
        add_days(e, -2)?,
        victoria,
        next_monday(ymd(year, 7, 1)?)?,
        nth(year, 8, 1, Weekday::Monday)?,
        nth(year, 9, 1, Weekday::Monday)?,
        nth(year, 10, 2, Weekday::Monday)?,
    ];
    v.extend(christmas_pair(year)?);
    Ok(v)
}

fn australia(year: i16) -> R<Vec<Date>> {
    let e = easter(year)?;
    let mut v = vec![
        next_monday(ymd(year, 1, 1)?)?,
        next_monday(ymd(year, 1, 26)?)?,
        add_days(e, -2)?,
        add_days(e, 1)?,
        ymd(year, 4, 25)?,
        nth(year, 6, 2, Weekday::Monday)?,
    ];
    v.extend(christmas_pair(year)?);
    Ok(v)
}

fn sweden(year: i16) -> R<Vec<Date>> {
    let e = easter(year)?;
    let mut v = euro(year)?;
    let mut midsummer_eve = ymd(year, 6, 19)?;
    while midsummer_eve.weekday() != Weekday::Friday {
        midsummer_eve = add_days(midsummer_eve, 1)?;
    }
    v.extend([
        ymd(year, 1, 6)?,
        ymd(year, 6, 6)?,
        ymd(year, 12, 24)?,
        ymd(year, 12, 31)?,
        add_days(e, 39)?,
        midsummer_eve,
    ]);
    Ok(v)
}

/// Weekday closures of a rule-based set in `year`, sorted and de-duplicated.
/// [`HolidaySet::B3`] and [`HolidaySet::NotModelled`] are handled by the caller.
pub(crate) fn weekday_closures(set: HolidaySet, year: i16) -> R<Vec<Date>> {
    let mut v = match set {
        HolidaySet::Nyse => nyse(year)?,
        HolidaySet::London => london(year)?,
        HolidaySet::Euro => euro(year)?,
        HolidaySet::Germany => germany(year)?,
        HolidaySet::Milan => {
            let mut v = germany(year)?;
            v.push(ymd(year, 8, 15)?);
            v
        }
        HolidaySet::Swiss => {
            let e = easter(year)?;
            let mut v = germany(year)?;
            v.extend([
                ymd(year, 1, 2)?,
                ymd(year, 8, 1)?,
                add_days(e, 39)?,
                add_days(e, 50)?,
            ]);
            v
        }
        HolidaySet::Sweden => sweden(year)?,
        HolidaySet::Canada => canada(year)?,
        HolidaySet::Australia => australia(year)?,
        HolidaySet::Japan => japan(year)?,
        HolidaySet::B3 | HolidaySet::NotModelled => Vec::new(),
    };
    v.retain(|d| d.year() == year && !is_weekend(*d));
    v.sort_unstable();
    v.dedup();
    Ok(v)
}
