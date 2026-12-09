//! The M1 route table (SPEC-0026 §0.5.5), host-owned constants.
//!
//! **v0.1 owner scope (deviation from §0.5.5):** only brapi (B3) and Tiingo (US) are
//! routed. COTAHIST and EODHD have no route arm: a B3 request without a usable brapi
//! credential gets the brapi refusal code (`VAULT_LOCKED`, `MISSING_CREDENTIAL`, or
//! `PROVIDER_PLAN_UNSUPPORTED` after a `plan_lacks_include_raw` mark), never a fallback.
//!
//! **Personal-use fallback (owner decision 2026-12-09):** each route lists the unofficial
//! Yahoo source last. It is eligible only while `personal_use_sources_enabled` is on in
//! `host.toml` (off by default); the BYOK provider keeps priority whenever its credential
//! is usable, and with the setting off the route behaves exactly as above.

use std::collections::HashMap;

use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use sentinel_core::calendar::{holidays, B3Sessions, CalendarId};
use sentinel_core::{BarClock, ExchangeMic, ProviderId};

/// A routed provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RouteProvider {
    /// brapi.dev (B3).
    Brapi,
    /// Tiingo (US).
    Tiingo,
    /// Yahoo Finance (B3 and US), personal use only: off by default, last in every route.
    Yahoo,
}

impl RouteProvider {
    /// Every routed provider: the quota-ledger set of §0.5.5 for this build.
    pub const ALL: [Self; 3] = [Self::Brapi, Self::Tiingo, Self::Yahoo];

    /// Provider id.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Brapi => "brapi",
            Self::Tiingo => "tiingo",
            Self::Yahoo => "yahoo",
        }
    }

    /// Whether this is a personal-use source (no credential; gated by the host setting).
    #[must_use]
    pub fn is_personal_use(self) -> bool {
        sentinel_core::is_personal_use_provider_id(self.id())
    }

    /// Parses a routed provider id.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// `ProviderId` of this provider.
    pub(crate) fn provider_id(self) -> Result<ProviderId, sentinel_core::CoreError> {
        ProviderId::new(self.id())
    }

    /// Logical vendor calls per window (§0.5.5: brapi 2 for `includeRaw` and its
    /// refusal retry, Tiingo 1; Yahoo worst case: chart, cookie, crumb, chart with crumb,
    /// then one forced session refresh and a last chart).
    #[must_use]
    pub const fn logical_calls(self) -> u64 {
        match self {
            Self::Brapi => 2,
            Self::Tiingo => 1,
            Self::Yahoo => 7,
        }
    }

    /// Worst-case wire attempts reserved per window: `calls × (1 + 4 + 2)`.
    #[must_use]
    pub const fn reservation_units(self) -> u64 {
        self.logical_calls() * 7
    }
}

/// A market of the route table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Market {
    /// B3 (`BVMF`, `B3`, `BZ`).
    B3,
    /// US (`XNYS`, `XNAS`, `ARCX`, `US`).
    Us,
}

/// Floor of the modelled holiday tables (§0.5.6 step 1).
pub(crate) const HOLIDAY_FLOOR: Date = Date::constant(1998, 1, 1);

/// One route.
#[derive(Debug, Clone)]
pub struct Route {
    /// Market.
    pub market: Market,
    /// Providers, in order.
    pub providers: &'static [RouteProvider],
    /// `region` stored with the bars.
    pub region: &'static str,
    /// Exchange zone.
    pub tz: TimeZone,
}

impl Route {
    /// The route of an exchange token, or `None` (`NO_ROUTE`).
    #[must_use]
    pub fn for_token(token: &str) -> Option<Self> {
        let (market, providers, region, zone): (Market, &'static [RouteProvider], _, _) =
            match token {
                "BVMF" | "B3" | "BZ" => (
                    Market::B3,
                    &[RouteProvider::Brapi, RouteProvider::Yahoo],
                    "BR",
                    "America/Sao_Paulo",
                ),
                "XNYS" | "XNAS" | "ARCX" | "US" => (
                    Market::Us,
                    &[RouteProvider::Tiingo, RouteProvider::Yahoo],
                    "US",
                    "America/New_York",
                ),
                _ => return None,
            };
        let tz = TimeZone::get(zone).ok()?;
        Some(Self {
            market,
            providers,
            region,
            tz,
        })
    }

    /// The exchange token a vendor symbol mapper expects for this market.
    #[must_use]
    pub const fn exchange_token(&self) -> &'static str {
        match self.market {
            Market::B3 => "B3",
            Market::Us => "US",
        }
    }

    /// The route's `BarClock`.
    #[must_use]
    pub fn clock(&self) -> BarClock {
        BarClock::Daily {
            exchange_tz: Some(self.tz.clone()),
        }
    }

    /// `L*`: the latest label whose `bar_known_at_ns <= requested_at`, i.e. the civil
    /// date of `requested_at` in the exchange zone minus one day.
    #[must_use]
    pub fn latest_knowable_label(&self, requested_at: Timestamp) -> Option<Date> {
        requested_at
            .to_zoned_datetime(self.tz.clone())
            .date()
            .checked_sub(1.day())
            .ok()
    }
}

/// What the session calendar says about a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayKind {
    /// Saturday or Sunday.
    Weekend,
    /// A modelled holiday.
    Holiday,
    /// A session per the holiday table.
    Session,
    /// A weekday below the holiday-table floor or in a year the calendar cannot answer.
    UncheckedWeekday,
}

impl DayKind {
    /// Whether the day belongs in a need (sessions, or weekdays where unchecked).
    #[must_use]
    pub const fn is_need_day(self) -> bool {
        matches!(self, Self::Session | Self::UncheckedWeekday)
    }
}

fn is_weekday(date: Date) -> bool {
    !matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday)
}

/// A per-call session calendar with a holiday cache.
#[derive(Debug)]
pub struct SessionCalendar {
    market: Market,
    us_holidays: HashMap<i16, Option<Vec<Date>>>,
}

impl SessionCalendar {
    /// The calendar of `market`.
    #[must_use]
    pub fn new(market: Market) -> Self {
        Self {
            market,
            us_holidays: HashMap::new(),
        }
    }

    /// Classifies `date`.
    pub fn day(&mut self, date: Date) -> DayKind {
        if !is_weekday(date) {
            return DayKind::Weekend;
        }
        if date < HOLIDAY_FLOOR {
            return DayKind::UncheckedWeekday;
        }
        match self.market {
            Market::B3 => match B3Sessions::is_session(date) {
                Ok(true) => DayKind::Session,
                Ok(false) => DayKind::Holiday,
                Err(_) => DayKind::UncheckedWeekday,
            },
            Market::Us => {
                let year = date.year();
                let set = self.us_holidays.entry(year).or_insert_with(|| {
                    let mic = ExchangeMic::parse("XNYS").ok()?;
                    holidays(&CalendarId::Mic(mic), year).ok()
                });
                match set {
                    Some(list) if list.contains(&date) => DayKind::Holiday,
                    Some(_) => DayKind::Session,
                    None => DayKind::UncheckedWeekday,
                }
            }
        }
    }

    /// Need days in `[from, to]` (inclusive), ascending.
    pub fn need_days(&mut self, from: Date, to: Date) -> Vec<Date> {
        let mut out = Vec::new();
        let mut day = from;
        while day <= to {
            if self.day(day).is_need_day() {
                out.push(day);
            }
            match day.tomorrow() {
                Ok(next) => day = next,
                Err(_) => break,
            }
        }
        out
    }

    /// `S*`: the last need day `<= l_star` (searched over at most 31 days).
    pub fn latest_session(&mut self, l_star: Date) -> Option<Date> {
        let mut day = l_star;
        for _ in 0..31 {
            if self.day(day).is_need_day() {
                return Some(day);
            }
            day = day.yesterday().ok()?;
        }
        None
    }

    /// The first need day strictly after `date`.
    pub fn next_session_after(&mut self, date: Date) -> Option<Date> {
        let mut day = date.tomorrow().ok()?;
        for _ in 0..31 {
            if self.day(day).is_need_day() {
                return Some(day);
            }
            day = day.tomorrow().ok()?;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    #[test]
    fn route_table_tokens() {
        for token in ["BVMF", "B3", "BZ"] {
            let r = Route::for_token(token).unwrap();
            assert_eq!((r.market, r.region), (Market::B3, "BR"));
            assert_eq!(r.providers, &[RouteProvider::Brapi, RouteProvider::Yahoo]);
        }
        for token in ["XNYS", "XNAS", "ARCX", "US"] {
            let r = Route::for_token(token).unwrap();
            assert_eq!((r.market, r.region), (Market::Us, "US"));
            assert_eq!(r.providers, &[RouteProvider::Tiingo, RouteProvider::Yahoo]);
        }
        for token in ["XLON", "LSE", "bvmf", ""] {
            assert!(Route::for_token(token).is_none(), "{token}");
        }
    }

    #[test]
    fn latest_knowable_label_follows_the_exchange_zone() {
        let b3 = Route::for_token("B3").unwrap();
        let at = |s: &str| s.parse::<Timestamp>().unwrap();
        assert_eq!(
            b3.latest_knowable_label(at("2026-03-03T02:59:59Z")),
            Some(d(2026, 3, 1))
        );
        assert_eq!(
            b3.latest_knowable_label(at("2026-03-03T03:00:00Z")),
            Some(d(2026, 3, 2))
        );
        assert_eq!(
            b3.latest_knowable_label(at("2026-03-09T12:00:00Z")),
            Some(d(2026, 3, 8))
        );
    }

    #[test]
    fn sessions_and_floors() {
        let mut b3 = SessionCalendar::new(Market::B3);
        assert_eq!(b3.day(d(2026, 3, 1)), DayKind::Weekend);
        assert_eq!(b3.day(d(2026, 2, 17)), DayKind::Holiday); // Carnival Tuesday
        assert_eq!(b3.day(d(2026, 3, 2)), DayKind::Session);
        assert_eq!(b3.latest_session(d(2026, 3, 8)), Some(d(2026, 3, 6)));
        assert_eq!(b3.latest_session(d(2026, 2, 17)), Some(d(2026, 2, 13)));
        let mut us = SessionCalendar::new(Market::Us);
        assert_eq!(us.day(d(2026, 1, 19)), DayKind::Holiday); // MLK 2026
        assert_eq!(us.day(d(1997, 1, 20)), DayKind::UncheckedWeekday);
        assert_eq!(us.day(d(1997, 1, 19)), DayKind::Weekend);
        assert_eq!(us.day(d(2015, 1, 1)), DayKind::Holiday);
    }
}
