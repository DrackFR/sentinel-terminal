//! CFTC Commitments of Traders (`COT`; PersonalBB `CFTC` / `COTR`): the official,
//! public, keyless Socrata API `https://publicreporting.cftc.gov/resource/<id>.json`,
//! futures-only reports:
//!
//! * legacy `6dca-aqww` (every contract): non-commercial, commercial, non-reportable;
//! * disaggregated `72hh-3qpy` (commodities): producer/merchant, swap dealers, managed
//!   money, other reportables;
//! * traders in financial futures `gpe5-46if` (financials): dealers, asset managers,
//!   leveraged funds, other reportables.
//!
//! Positions are as of the report's **Tuesday**; the CFTC releases them on the
//! **Friday** at 15:30 New York (one business day later in a week with a US federal
//! holiday). [`release_instant`] is the row's `known_at` (Rule D3): a row is never
//! known before its release.

use std::sync::Arc;

use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, iso_date, num, text};

/// Provider id.
pub const CFTC: &str = "cftc";
/// Socrata base URL.
pub const CFTC_API: &str = "https://publicreporting.cftc.gov/resource";
/// Most rows asked per query.
pub const MAX_COT_ROWS: usize = 50_000;

/// A COT report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CotReport {
    Legacy,
    Disaggregated,
    Financial,
}

impl CotReport {
    /// Every report.
    pub const ALL: [Self; 3] = [Self::Legacy, Self::Disaggregated, Self::Financial];

    /// Socrata dataset id.
    #[must_use]
    pub const fn dataset(self) -> &'static str {
        match self {
            Self::Legacy => "6dca-aqww",
            Self::Disaggregated => "72hh-3qpy",
            Self::Financial => "gpe5-46if",
        }
    }

    /// Short tag.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Legacy => "L",
            Self::Disaggregated => "D",
            Self::Financial => "T",
        }
    }

    /// The trader classes of the report: `(class key, long field, short field, spread field)`.
    #[must_use]
    pub const fn classes(
        self,
    ) -> &'static [(
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
    )] {
        match self {
            Self::Legacy => &[
                (
                    "NONCOMM",
                    "noncomm_positions_long_all",
                    "noncomm_positions_short_all",
                    Some("noncomm_postions_spread_all"),
                ),
                (
                    "COMM",
                    "comm_positions_long_all",
                    "comm_positions_short_all",
                    None,
                ),
                (
                    "NONREPT",
                    "nonrept_positions_long_all",
                    "nonrept_positions_short_all",
                    None,
                ),
            ],
            Self::Disaggregated => &[
                (
                    "PM",
                    "prod_merc_positions_long",
                    "prod_merc_positions_short",
                    None,
                ),
                (
                    "SWAP",
                    "swap_positions_long_all",
                    "swap__positions_short_all",
                    Some("swap__positions_spread_all"),
                ),
                (
                    "MM",
                    "m_money_positions_long_all",
                    "m_money_positions_short_all",
                    Some("m_money_positions_spread"),
                ),
                (
                    "OTHER",
                    "other_rept_positions_long",
                    "other_rept_positions_short",
                    Some("other_rept_positions_spread"),
                ),
            ],
            Self::Financial => &[
                (
                    "DEALER",
                    "dealer_positions_long_all",
                    "dealer_positions_short_all",
                    Some("dealer_positions_spread_all"),
                ),
                (
                    "AM",
                    "asset_mgr_positions_long",
                    "asset_mgr_positions_short",
                    Some("asset_mgr_positions_spread"),
                ),
                (
                    "LEV",
                    "lev_money_positions_long",
                    "lev_money_positions_short",
                    Some("lev_money_positions_spread"),
                ),
                (
                    "OTHERF",
                    "other_rept_positions_long",
                    "other_rept_positions_short",
                    Some("other_rept_positions_spread"),
                ),
            ],
        }
    }

    fn fields(self) -> Vec<&'static str> {
        let mut out = vec![
            "cftc_contract_market_code",
            "market_and_exchange_names",
            "contract_market_name",
            "commodity_name",
            "commodity_group_name",
            "commodity_subgroup_name",
            "contract_units",
            "report_date_as_yyyy_mm_dd",
            "open_interest_all",
            "change_in_open_interest_all",
        ];
        for (_, l, s, sp) in self.classes() {
            out.push(l);
            out.push(s);
            if let Some(sp) = sp {
                out.push(sp);
            }
        }
        out
    }
}

/// One class's positions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CotClass {
    pub key: &'static str,
    pub long: Option<f64>,
    pub short: Option<f64>,
    pub spread: Option<f64>,
}

impl CotClass {
    /// Long minus short.
    #[must_use]
    pub fn net(&self) -> Option<f64> {
        Some(self.long? - self.short?)
    }
}

/// One contract-week of one report.
#[derive(Debug, Clone, PartialEq)]
pub struct CotRow {
    pub report: CotReport,
    pub code: String,
    pub name: String,
    pub commodity: Option<String>,
    pub group: Option<String>,
    pub subgroup: Option<String>,
    pub units: Option<String>,
    /// The Tuesday the positions are as of.
    pub as_of: Date,
    pub open_interest: Option<f64>,
    pub oi_change: Option<f64>,
    pub classes: Vec<CotClass>,
}

/// A contract market code: 3–8 of `A-Z 0-9`.
#[must_use]
pub fn is_cot_code(code: &str) -> bool {
    (3..=8).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// Parses a Socrata answer of `report`. Rows without code or date are dropped.
///
/// # Errors
/// [`ProviderError::Parse`] when the body is not a JSON array.
pub fn parse_rows(report: CotReport, body: &[u8]) -> Result<Vec<CotRow>, ProviderError> {
    let d = doc(body, CFTC)?;
    let list = d
        .as_array()
        .ok_or_else(|| ProviderError::parse(CFTC, "not a row list"))?;
    Ok(list
        .iter()
        .filter_map(|r| {
            let code = text(r.get("cftc_contract_market_code"))?.to_ascii_uppercase();
            if !is_cot_code(&code) {
                return None;
            }
            let name = text(r.get("market_and_exchange_names"))
                .or_else(|| text(r.get("contract_market_name")))?;
            Some(CotRow {
                report,
                as_of: iso_date(r.get("report_date_as_yyyy_mm_dd"))?,
                commodity: text(r.get("commodity_name")),
                group: text(r.get("commodity_group_name")),
                subgroup: text(r.get("commodity_subgroup_name")),
                units: text(r.get("contract_units")),
                open_interest: num(r.get("open_interest_all")),
                oi_change: num(r.get("change_in_open_interest_all")),
                classes: report
                    .classes()
                    .iter()
                    .map(|(k, l, s, sp)| CotClass {
                        key: k,
                        long: num(r.get(*l)),
                        short: num(r.get(*s)),
                        spread: sp.and_then(|f| num(r.get(f))),
                    })
                    .collect(),
                code,
                name,
            })
        })
        .collect())
}

fn nth_weekday(year: i16, month: i8, weekday: Weekday, n: i8) -> Option<Date> {
    Date::new(year, month, 1)
        .ok()?
        .nth_weekday_of_month(n, weekday)
        .ok()
}

fn observed(d: Date) -> Date {
    match d.weekday() {
        Weekday::Saturday => d.yesterday().unwrap_or(d),
        Weekday::Sunday => d.tomorrow().unwrap_or(d),
        _ => d,
    }
}

/// US federal holidays of `year` (observed dates), the days the CFTC is closed.
#[must_use]
pub fn federal_holidays(year: i16) -> Vec<Date> {
    let fixed = |m: i8, d: i8| Date::new(year, m, d).ok().map(observed);
    [
        fixed(1, 1),
        nth_weekday(year, 1, Weekday::Monday, 3),
        nth_weekday(year, 2, Weekday::Monday, 3),
        nth_weekday(year, 5, Weekday::Monday, -1),
        fixed(6, 19),
        fixed(7, 4),
        nth_weekday(year, 9, Weekday::Monday, 1),
        nth_weekday(year, 10, Weekday::Monday, 2),
        fixed(11, 11),
        nth_weekday(year, 11, Weekday::Thursday, 4),
        fixed(12, 25),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn is_holiday(d: Date) -> bool {
    federal_holidays(d.year()).contains(&d)
        || (d.month() == 12 && d.day() == 31 && federal_holidays(d.year() + 1).contains(&d))
}

/// The release instant of a report as of `tuesday`: the Friday after it at 15:30 New
/// York, moved to the next business day when the report week (Monday–Friday) holds a
/// US federal holiday or the Friday itself is one.
#[must_use]
pub fn release_instant(tuesday: Date) -> Option<Timestamp> {
    let monday = tuesday.checked_sub(1.day()).ok()?;
    let mut friday = tuesday.checked_add(3.days()).ok()?;
    let mut day = monday;
    let mut holiday_week = false;
    while day <= friday {
        holiday_week |= is_holiday(day);
        day = day.tomorrow().ok()?;
    }
    if holiday_week {
        friday = friday.tomorrow().ok()?;
        while matches!(friday.weekday(), Weekday::Saturday | Weekday::Sunday) || is_holiday(friday)
        {
            friday = friday.tomorrow().ok()?;
        }
    }
    let tz = TimeZone::get("America/New_York").ok()?;
    tz.to_ambiguous_timestamp(friday.at(15, 30, 0, 0))
        .later()
        .ok()
}

/// The Socrata client.
#[derive(Debug, Clone)]
pub struct Cftc {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl Cftc {
    /// Client over `gateway`; `base` is [`CFTC_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// Rows of `report` dated on or after `since`, for `codes` (empty = every contract),
    /// newest first.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn rows(
        &self,
        report: CotReport,
        since: Date,
        codes: &[String],
    ) -> Result<Vec<CotRow>, ProviderError> {
        let mut filter = format!("report_date_as_yyyy_mm_dd >= '{since}T00:00:00.000'");
        let codes: Vec<&String> = codes.iter().filter(|c| is_cot_code(c)).collect();
        if !codes.is_empty() {
            let list: Vec<String> = codes.iter().map(|c| format!("'{c}'")).collect();
            filter.push_str(&format!(
                " AND cftc_contract_market_code in({})",
                list.join(",")
            ));
        }
        let req = GatewayRequest::new(CFTC, &format!("{}/{}.json", self.base, report.dataset()))?
            .with_query("$select", report.fields().join(","))
            .with_query("$where", filter)
            .with_query("$order", "report_date_as_yyyy_mm_dd DESC")
            .with_query("$limit", MAX_COT_ROWS.to_string())
            .with_idempotent(true);
        parse_rows(report, &self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn release_is_friday_afternoon_and_slips_on_holiday_weeks() {
        let d = |s: &str| s.parse::<Date>().unwrap();
        // Tuesday 2026-12-01 → Friday 2026-12-04 15:30 EST.
        assert_eq!(
            release_instant(d("2026-12-01")).unwrap().to_string(),
            "2026-12-04T20:30:00Z"
        );
        // Thanksgiving week 2026 (Thu 11-26): Monday 11-30 15:30 EST.
        assert_eq!(
            release_instant(d("2026-11-24")).unwrap().to_string(),
            "2026-11-30T20:30:00Z"
        );
        // Summer: EDT.
        assert_eq!(
            release_instant(d("2026-06-02")).unwrap().to_string(),
            "2026-06-05T19:30:00Z"
        );
    }

    #[test]
    fn rows_parse_classes_and_nets() {
        let body = br#"[{"cftc_contract_market_code":"067651","market_and_exchange_names":"CRUDE OIL - SYNTHETIC",
          "report_date_as_yyyy_mm_dd":"2026-12-01T00:00:00.000","open_interest_all":"1000",
          "m_money_positions_long_all":"300","m_money_positions_short_all":"100","commodity_group_name":"NATURAL RESOURCES"},
          {"cftc_contract_market_code":"bad code!","report_date_as_yyyy_mm_dd":"2026-12-01T00:00:00.000"}]"#;
        let rows = parse_rows(CotReport::Disaggregated, body).unwrap();
        assert_eq!(rows.len(), 1);
        let mm = rows[0].classes.iter().find(|c| c.key == "MM").unwrap();
        assert_eq!(mm.net(), Some(200.0));
        assert_eq!(rows[0].as_of.to_string(), "2026-12-01");
        assert!(parse_rows(CotReport::Legacy, b"{}").is_err());
    }
}
