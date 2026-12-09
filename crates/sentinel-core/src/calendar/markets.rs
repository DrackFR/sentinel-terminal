//! Market hours: 21 exchanges keyed by ISO MIC, FX 24×5 and CME Globex — SPEC-0028 §4.4.4.

use std::sync::OnceLock;

use jiff::civil::{Date, DateTime, Weekday};
use jiff::tz::TimeZone;
use jiff::Timestamp;

use super::anbima::Anbima;
use super::b3::{B3Sessions, SP_CLOSURES};
use super::{
    add_days, is_weekend, rules, CalendarError, CalendarId, Coverage, MarketPhase, MarketStatus,
};

/// Which holiday rules a market follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HolidaySet {
    /// [`B3Sessions`].
    B3,
    /// NYSE (XNYS; XNAS is an alias).
    Nyse,
    /// London Stock Exchange.
    London,
    /// Euronext-style: 01-01, Good Friday, Easter Monday, 05-01, 12-25, 12-26.
    Euro,
    /// Euro + 12-24 + 12-31.
    Germany,
    /// Germany + 08-15.
    Milan,
    /// Germany + 01-02 + 08-01 + Ascension + Whit Monday.
    Swiss,
    /// Euro + Epiphany, National Day, Ascension, Midsummer Eve, 12-24 and 12-31.
    Sweden,
    /// Toronto Stock Exchange.
    Canada,
    /// ASX.
    Australia,
    /// Japan Exchange Group.
    Japan,
    /// No holidays modelled: every weekday trades.
    NotModelled,
}

/// How the session hours of a market are produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoursRule {
    /// The listed local sessions on every trading day.
    Fixed,
    /// B3: opens 10:00 and closes 17:00 while US daylight-saving time is in force on that
    /// date (second Sunday of March to first Sunday of November), otherwise 18:00.
    B3UsDst,
    /// One continuous week, Sunday 17:00 to Friday 17:00 (New York).
    FxWeek,
    /// Sunday 18:00 to Friday 17:00 (New York) with a daily 17:00–18:00 break.
    CmeGlobex,
}

/// One local wall-clock session `[open, close)` as `(hour, minute)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LocalSession {
    /// Local open.
    pub open: (i8, i8),
    /// Local close.
    pub close: (i8, i8),
}

/// A market of the hours table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Market {
    /// MIC (or `FX` / `GLBX`).
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// IANA time zone of the local sessions.
    pub zone: &'static str,
    /// Local sessions of a trading day (for [`HoursRule::Fixed`] and B3).
    pub sessions: &'static [LocalSession],
    /// How hours are produced.
    pub hours: HoursRule,
    /// Holiday rules.
    pub holidays: HolidaySet,
    /// Fidelity of the trading-date rules.
    pub date_coverage: Coverage,
    /// Fidelity of the session hours.
    pub hours_coverage: Coverage,
}

const fn s(oh: i8, om: i8, ch: i8, cm: i8) -> LocalSession {
    LocalSession {
        open: (oh, om),
        close: (ch, cm),
    }
}

const fn exchange(
    id: &'static str,
    name: &'static str,
    zone: &'static str,
    sessions: &'static [LocalSession],
    holidays: HolidaySet,
) -> Market {
    let date_coverage = match holidays {
        HolidaySet::NotModelled => Coverage::NotModelled,
        _ => Coverage::Approximate,
    };
    Market {
        id,
        name,
        zone,
        sessions,
        hours: HoursRule::Fixed,
        holidays,
        date_coverage,
        hours_coverage: Coverage::Approximate,
    }
}

const DAY_0930_1600: &[LocalSession] = &[s(9, 30, 16, 0)];
const DAY_0900_1730: &[LocalSession] = &[s(9, 0, 17, 30)];

/// The hours table: 21 exchanges, FX and CME Globex (23 rows).
pub static MARKETS: [Market; 23] = [
    Market {
        id: "BVMF",
        name: "B3",
        zone: "America/Sao_Paulo",
        sessions: &[s(10, 0, 18, 0)],
        hours: HoursRule::B3UsDst,
        holidays: HolidaySet::B3,
        date_coverage: Coverage::Full,
        hours_coverage: Coverage::Approximate,
    },
    exchange(
        "XNYS",
        "NYSE",
        "America/New_York",
        DAY_0930_1600,
        HolidaySet::Nyse,
    ),
    exchange(
        "XLON",
        "LSE",
        "Europe/London",
        &[s(8, 0, 16, 30)],
        HolidaySet::London,
    ),
    exchange(
        "XETR",
        "XETRA",
        "Europe/Berlin",
        DAY_0900_1730,
        HolidaySet::Germany,
    ),
    exchange(
        "XPAR",
        "Euronext Paris",
        "Europe/Paris",
        DAY_0900_1730,
        HolidaySet::Euro,
    ),
    exchange(
        "XMIL",
        "Borsa Italiana",
        "Europe/Rome",
        DAY_0900_1730,
        HolidaySet::Milan,
    ),
    exchange(
        "XMAD",
        "BME",
        "Europe/Madrid",
        DAY_0900_1730,
        HolidaySet::Euro,
    ),
    exchange(
        "XSWX",
        "SIX",
        "Europe/Zurich",
        DAY_0900_1730,
        HolidaySet::Swiss,
    ),
    exchange(
        "XSTO",
        "Nasdaq Stockholm",
        "Europe/Stockholm",
        DAY_0900_1730,
        HolidaySet::Sweden,
    ),
    exchange(
        "XCSE",
        "Nasdaq Copenhagen",
        "Europe/Copenhagen",
        &[s(9, 0, 17, 0)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XHEL",
        "Nasdaq Helsinki",
        "Europe/Helsinki",
        &[s(10, 0, 18, 30)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XOSL",
        "Oslo Børs",
        "Europe/Oslo",
        &[s(9, 0, 16, 20)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XTKS",
        "Tokyo Stock Exchange",
        "Asia/Tokyo",
        &[s(9, 0, 11, 30), s(12, 30, 15, 30)],
        HolidaySet::Japan,
    ),
    exchange(
        "XHKG",
        "HKEX",
        "Asia/Hong_Kong",
        &[s(9, 30, 12, 0), s(13, 0, 16, 0)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XSHG",
        "Shanghai Stock Exchange",
        "Asia/Shanghai",
        &[s(9, 30, 11, 30), s(13, 0, 15, 0)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XKRX",
        "KRX",
        "Asia/Seoul",
        &[s(9, 0, 15, 30)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XTAI",
        "TWSE",
        "Asia/Taipei",
        &[s(9, 0, 13, 30)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XSES",
        "SGX",
        "Asia/Singapore",
        &[s(9, 0, 12, 0), s(13, 0, 17, 0)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XASX",
        "ASX",
        "Australia/Sydney",
        &[s(10, 0, 16, 0)],
        HolidaySet::Australia,
    ),
    exchange(
        "XNSE",
        "NSE India",
        "Asia/Kolkata",
        &[s(9, 15, 15, 30)],
        HolidaySet::NotModelled,
    ),
    exchange(
        "XTSE",
        "TSX",
        "America/Toronto",
        DAY_0930_1600,
        HolidaySet::Canada,
    ),
    Market {
        id: "FX",
        name: "FX 24x5",
        zone: "America/New_York",
        sessions: &[],
        hours: HoursRule::FxWeek,
        holidays: HolidaySet::NotModelled,
        date_coverage: Coverage::Full,
        hours_coverage: Coverage::Full,
    },
    Market {
        id: "GLBX",
        name: "CME Globex",
        zone: "America/New_York",
        sessions: &[],
        hours: HoursRule::CmeGlobex,
        holidays: HolidaySet::NotModelled,
        date_coverage: Coverage::Approximate,
        hours_coverage: Coverage::Approximate,
    },
];

const FX_INDEX: usize = 21;
const CME_INDEX: usize = 22;

/// Looks up a market. `XNAS` resolves to the NYSE row and `GLBX` to CME Globex.
pub fn market(id: &CalendarId) -> Result<&'static Market, CalendarError> {
    let idx = match id {
        CalendarId::Fx => FX_INDEX,
        CalendarId::CmeGlobex => CME_INDEX,
        CalendarId::Mic(mic) => {
            let code = match mic.as_str() {
                "XNAS" => "XNYS",
                other => other,
            };
            MARKETS
                .iter()
                .position(|m| m.id == code)
                .ok_or_else(|| CalendarError::UnknownCalendar(mic.as_str().to_owned()))?
        }
    };
    MARKETS
        .get(idx)
        .ok_or_else(|| CalendarError::UnknownCalendar(format!("{id:?}")))
}

static ZONES: OnceLock<Result<Vec<(&'static str, TimeZone)>, CalendarError>> = OnceLock::new();

fn zone(name: &str) -> Result<&'static TimeZone, CalendarError> {
    let zones = ZONES
        .get_or_init(|| {
            let mut v: Vec<(&'static str, TimeZone)> = Vec::new();
            for m in &MARKETS {
                if v.iter().all(|(n, _)| *n != m.zone) {
                    v.push((m.zone, TimeZone::get(m.zone).map_err(CalendarError::jiff)?));
                }
            }
            Ok(v)
        })
        .as_ref()
        .map_err(Clone::clone)?;
    zones
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, tz)| tz)
        .ok_or_else(|| CalendarError::UnknownCalendar(name.to_owned()))
}

/// Local wall time → instant (`.later()` on DST ambiguity and gaps).
fn local(tz: &TimeZone, day: Date, (h, m): (i8, i8)) -> Result<Timestamp, CalendarError> {
    let dt: DateTime = day.at(h, m, 0, 0);
    tz.to_ambiguous_timestamp(dt)
        .later()
        .map_err(CalendarError::jiff)
}

/// Weekday closures of `market` in `year`, sorted (empty when not modelled).
fn closures_of(m: &Market, year: i16) -> Result<Vec<Date>, CalendarError> {
    match m.holidays {
        HolidaySet::B3 => B3Sessions::closures(year),
        HolidaySet::NotModelled => Ok(Vec::new()),
        set => rules::weekday_closures(set, year),
    }
}

/// Weekday closures of a market in `year`, sorted. Empty for a `NotModelled` market,
/// FX and CME Globex.
pub fn holidays(id: &CalendarId, year: i16) -> Result<Vec<Date>, CalendarError> {
    closures_of(market(id)?, year)
}

/// Trading-day test with a one-year closure cache.
struct Days<'m> {
    market: &'m Market,
    cache: Option<(i16, Vec<Date>)>,
}

impl Days<'_> {
    fn is_trading(&mut self, day: Date) -> Result<bool, CalendarError> {
        if is_weekend(day) {
            return Ok(false);
        }
        if self.market.holidays == HolidaySet::B3 {
            return B3Sessions::is_session(day);
        }
        let year = day.year();
        let list = match &self.cache {
            Some((y, list)) if *y == year => list,
            _ => {
                let list = closures_of(self.market, year)?;
                &self.cache.insert((year, list)).1
            }
        };
        Ok(list.binary_search(&day).is_err())
    }
}

/// Session instants of one trading day.
fn day_sessions(
    m: &Market,
    tz: &TimeZone,
    day: Date,
) -> Result<Vec<(Timestamp, Timestamp)>, CalendarError> {
    let mut out = Vec::with_capacity(m.sessions.len());
    for sess in m.sessions {
        let mut close = sess.close;
        if m.hours == HoursRule::B3UsDst && us_dst_in_force(day)? {
            close = (17, 0);
        }
        out.push((local(tz, day, sess.open)?, local(tz, day, close)?));
    }
    Ok(out)
}

/// Whether US daylight-saving time is in force on `day` (New York, local noon).
fn us_dst_in_force(day: Date) -> Result<bool, CalendarError> {
    let ny = zone("America/New_York")?;
    let noon = local(ny, day, (12, 0))?;
    Ok(ny.to_offset_info(noon).dst().is_dst())
}

/// Lookahead for the next open (longest closure run plus margin).
const SCAN_DAYS: i64 = 40;

fn exchange_status(
    m: &'static Market,
    tz: &TimeZone,
    at: Timestamp,
) -> Result<MarketStatus, CalendarError> {
    let today = tz.to_datetime(at).date();
    let mut days = Days {
        market: m,
        cache: None,
    };
    let coverage = m.date_coverage.max(m.hours_coverage);
    let today_trading = days.is_trading(today)?;
    let today_sessions = if today_trading {
        day_sessions(m, tz, today)?
    } else {
        Vec::new()
    };
    // Next open strictly after `after`, from today's remaining sessions or later days.
    let mut next_open_after = |after: Timestamp| -> Result<Timestamp, CalendarError> {
        if let Some((o, _)) = today_sessions.iter().find(|(o, _)| *o > after) {
            return Ok(*o);
        }
        for k in 1..=SCAN_DAYS {
            let day = add_days(today, k)?;
            if days.is_trading(day)? {
                if let Some((o, _)) = day_sessions(m, tz, day)?.first() {
                    return Ok(*o);
                }
            }
        }
        Err(CalendarError::Jiff(format!(
            "{}: no session within {SCAN_DAYS} days of {today}",
            m.id
        )))
    };
    if let Some(&(_, close)) = today_sessions.iter().find(|(o, c)| *o <= at && at < *c) {
        return Ok(MarketStatus {
            phase: MarketPhase::Open,
            next_open: next_open_after(close)?,
            next_close: Some(close),
            coverage,
        });
    }
    let next_open = next_open_after(at)?;
    let phase = if is_weekend(today) {
        MarketPhase::Weekend
    } else if !today_trading {
        MarketPhase::Holiday
    } else if today_sessions.first().is_some_and(|(o, _)| at < *o) {
        MarketPhase::BeforeOpen
    } else if today_sessions.last().is_some_and(|(_, c)| at >= *c) {
        MarketPhase::AfterClose
    } else {
        MarketPhase::Break
    };
    Ok(MarketStatus {
        phase,
        next_open,
        next_close: None,
        coverage,
    })
}

/// Minutes since local midnight.
fn minutes(dt: DateTime) -> i32 {
    i32::from(dt.hour()) * 60 + i32::from(dt.minute())
}

fn fx_status(m: &Market, tz: &TimeZone, at: Timestamp) -> Result<MarketStatus, CalendarError> {
    let dt = tz.to_datetime(at);
    let today = dt.date();
    let wd = i64::from(dt.weekday().to_sunday_zero_offset());
    let t = minutes(dt);
    let five_pm = 17 * 60;
    let open = (wd == 0 && t >= five_pm) || (1..=4).contains(&wd) || (wd == 5 && t < five_pm);
    let coverage = m.date_coverage.max(m.hours_coverage);
    if open {
        let friday = add_days(today, 5 - wd)?;
        Ok(MarketStatus {
            phase: MarketPhase::Open,
            next_open: local(tz, add_days(friday, 2)?, (17, 0))?,
            next_close: Some(local(tz, friday, (17, 0))?),
            coverage,
        })
    } else {
        let sunday = add_days(today, (7 - wd) % 7)?;
        Ok(MarketStatus {
            phase: MarketPhase::Weekend,
            next_open: local(tz, sunday, (17, 0))?,
            next_close: None,
            coverage,
        })
    }
}

fn cme_status(m: &Market, tz: &TimeZone, at: Timestamp) -> Result<MarketStatus, CalendarError> {
    let dt = tz.to_datetime(at);
    let today = dt.date();
    let wd = i64::from(dt.weekday().to_sunday_zero_offset());
    let t = minutes(dt);
    let (five_pm, six_pm) = (17 * 60, 18 * 60);
    let coverage = m.date_coverage.max(m.hours_coverage);
    let evening = (0..=4).contains(&wd) && t >= six_pm;
    let daytime = (1..=5).contains(&wd) && t < five_pm;
    if evening || daytime {
        // Trading day whose session is in progress (an evening belongs to the next day).
        let trade_day = if evening { add_days(today, 1)? } else { today };
        let next_open = if trade_day.weekday() == Weekday::Friday {
            local(tz, add_days(trade_day, 2)?, (18, 0))?
        } else {
            local(tz, trade_day, (18, 0))?
        };
        return Ok(MarketStatus {
            phase: MarketPhase::Open,
            next_open,
            next_close: Some(local(tz, trade_day, (17, 0))?),
            coverage,
        });
    }
    if (1..=4).contains(&wd) && (five_pm..six_pm).contains(&t) {
        return Ok(MarketStatus {
            phase: MarketPhase::Break,
            next_open: local(tz, today, (18, 0))?,
            next_close: None,
            coverage,
        });
    }
    let sunday = add_days(today, (7 - wd) % 7)?;
    Ok(MarketStatus {
        phase: MarketPhase::Weekend,
        next_open: local(tz, sunday, (18, 0))?,
        next_close: None,
        coverage,
    })
}

/// Market status at `at`.
pub fn status(id: &CalendarId, at: Timestamp) -> Result<MarketStatus, CalendarError> {
    let m = market(id)?;
    let tz = zone(m.zone)?;
    match m.hours {
        HoursRule::FxWeek => fx_status(m, tz, at),
        HoursRule::CmeGlobex => cme_status(m, tz, at),
        HoursRule::Fixed | HoursRule::B3UsDst => exchange_status(m, tz, at),
    }
}

/// Static plus lazily built calendar memory, in bytes (SPEC-0028 §4.4.5 budget: 64 KiB).
/// Builds the lazy tables if they are not built yet.
pub fn static_memory_bytes() -> Result<usize, CalendarError> {
    let tables = Anbima::table()?.heap_bytes() + B3Sessions::table()?.heap_bytes();
    let zones = ZONES.get().and_then(|z| z.as_ref().ok()).map_or(0, |v| {
        v.capacity() * std::mem::size_of::<(&str, TimeZone)>()
    });
    Ok(std::mem::size_of_val(&MARKETS) + std::mem::size_of_val(&SP_CLOSURES) + tables + zones)
}
