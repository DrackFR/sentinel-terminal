//! Cboe VIX futures and VIX-family index closes (`VXC`; PersonalBB `cboe.py` /
//! `optionsus.vx_view`): official, public, keyless files.
//!
//! * One CSV per monthly VX contract,
//!   `https://cdn.cboe.com/data/us/futures/market_statistics/historical_data/VX/VX_<expiry>.csv`
//!   (`Trade Date,Futures,Open,High,Low,Close,Settle,Change,Total Volume,EFP,Open Interest`,
//!   every session since listing). A missing file answers 403/404.
//! * Index closes, `https://cdn-api.cboe.com/api/global/us_indices/daily_prices/<SYM>_History.csv`
//!   (`DATE,OPEN,HIGH,LOW,CLOSE`, `MM/DD/YYYY`).
//!
//! Expiries follow the CFE rule (the Wednesday 30 days before the third Friday of the
//! next month, moved back over exchange holidays). A settlement of a session is known
//! from the start of the next day in Chicago (date-only publication, Rule D3).

use std::sync::Arc;

use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id.
pub const CBOE: &str = "cboe";
/// VX contract files.
pub const VX_BASE: &str =
    "https://cdn.cboe.com/data/us/futures/market_statistics/historical_data/VX";
/// Index history files.
pub const INDEX_BASE: &str = "https://cdn-api.cboe.com/api/global/us_indices/daily_prices";
/// The VIX-family indexes of the term structure, by horizon (days).
pub const VIX_TERM: [(&str, u32); 5] = [
    ("VIX9D", 9),
    ("VIX", 30),
    ("VIX3M", 93),
    ("VIX6M", 182),
    ("VIX1Y", 365),
];

/// One session of a VX contract.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VxSession {
    pub date: Date,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: Option<f64>,
    pub settle: Option<f64>,
    pub volume: Option<f64>,
    pub open_interest: Option<f64>,
}

/// One daily index close.
pub type IndexClose = (Date, f64);

fn cell(v: Option<&str>) -> Option<f64> {
    let x: f64 = v?.trim().parse().ok()?;
    (x.is_finite() && x > 0.0).then_some(x)
}

fn count(v: Option<&str>) -> Option<f64> {
    let x: f64 = v?.trim().parse().ok()?;
    x.is_finite().then_some(x)
}

/// Parses one VX contract CSV, ascending by date. A `0` settle / price is no value.
///
/// # Errors
/// [`ProviderError::Parse`] when the header lacks the needed columns.
pub fn parse_vx(body: &[u8]) -> Result<Vec<VxSession>, ProviderError> {
    let text = String::from_utf8_lossy(body);
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let head: Vec<String> = lines
        .next()
        .unwrap_or_default()
        .split(',')
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let ix = |name: &str| head.iter().position(|h| h == name);
    let (Some(d), Some(s)) = (ix("trade date"), ix("settle")) else {
        return Err(ProviderError::parse(CBOE, "VX CSV format changed"));
    };
    let (o, h, l, c, v, oi) = (
        ix("open"),
        ix("high"),
        ix("low"),
        ix("close"),
        ix("total volume"),
        ix("open interest"),
    );
    let mut out: Vec<VxSession> = lines
        .filter_map(|line| {
            let cols: Vec<&str> = line.split(',').collect();
            let get = |i: Option<usize>| i.and_then(|i| cols.get(i).copied());
            let date: Date = get(Some(d))?.trim().get(..10)?.parse().ok()?;
            Some(VxSession {
                date,
                open: cell(get(o)),
                high: cell(get(h)),
                low: cell(get(l)),
                close: cell(get(c)),
                settle: cell(get(Some(s))),
                volume: count(get(v)),
                open_interest: count(get(oi)),
            })
        })
        .collect();
    out.sort_by_key(|r| r.date);
    out.dedup_by_key(|r| r.date);
    Ok(out)
}

/// Parses a Cboe index history CSV (`MM/DD/YYYY`), ascending.
///
/// # Errors
/// [`ProviderError::Parse`] when no row parses.
pub fn parse_index(body: &[u8]) -> Result<Vec<IndexClose>, ProviderError> {
    let text = String::from_utf8_lossy(body);
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let head: Vec<String> = lines
        .next()
        .unwrap_or_default()
        .split(',')
        .map(|h| h.trim().to_ascii_uppercase())
        .collect();
    let close = head
        .iter()
        .position(|h| h == "CLOSE")
        .or_else(|| (head.len() == 2).then_some(1))
        .ok_or_else(|| ProviderError::parse(CBOE, "index CSV format changed"))?;
    let mut out: Vec<IndexClose> = lines
        .filter_map(|line| {
            let cols: Vec<&str> = line.split(',').collect();
            let mut parts = cols.first()?.trim().split('/');
            let m: i8 = parts.next()?.parse().ok()?;
            let d: i8 = parts.next()?.parse().ok()?;
            let y: i16 = parts.next()?.parse().ok()?;
            Some((Date::new(y, m, d).ok()?, cell(cols.get(close).copied())?))
        })
        .collect();
    if out.is_empty() {
        return Err(ProviderError::parse(CBOE, "empty index history"));
    }
    out.sort_by_key(|r| r.0);
    out.dedup_by_key(|r| r.0);
    Ok(out)
}

fn third_friday(year: i16, month: i8) -> Option<Date> {
    Date::new(year, month, 1)
        .ok()?
        .nth_weekday_of_month(3, Weekday::Friday)
        .ok()
}

/// CFE final settlement date of the VX contract of `(year, month)`; `is_holiday` says
/// whether a weekday is an exchange holiday.
#[must_use]
pub fn vx_expiry(year: i16, month: i8, is_holiday: &dyn Fn(Date) -> bool) -> Option<Date> {
    let business =
        |d: Date| !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) && !is_holiday(d);
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let mut fri = third_friday(ny, nm)?;
    while !business(fri) {
        fri = fri.yesterday().ok()?;
    }
    let mut wed = fri.checked_sub(30.days()).ok()?;
    while !business(wed) {
        wed = wed.yesterday().ok()?;
    }
    Some(wed)
}

/// Monthly VX expiries in `[start, end]`.
#[must_use]
pub fn vx_expiries(start: Date, end: Date, is_holiday: &dyn Fn(Date) -> bool) -> Vec<Date> {
    let mut out = Vec::new();
    let (mut y, mut m) = (start.year(), start.month());
    for _ in 0..240 {
        let Some(e) = vx_expiry(y, m, is_holiday) else {
            break;
        };
        if e > end {
            break;
        }
        if e >= start {
            out.push(e);
        }
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
    out
}

/// When a settlement / close of `date` is known: 00:00 Chicago of the next day.
#[must_use]
pub fn known_from(date: Date) -> Option<Timestamp> {
    let tz = TimeZone::get("America/Chicago").ok()?;
    tz.to_ambiguous_timestamp(date.tomorrow().ok()?.at(0, 0, 0, 0))
        .later()
        .ok()
}

/// The Cboe files client.
#[derive(Debug, Clone)]
pub struct CboeFiles {
    gateway: Arc<HttpGateway>,
    vx_base: String,
    index_base: String,
}

impl CboeFiles {
    /// Client over `gateway`; the bases are [`VX_BASE`] and [`INDEX_BASE`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, vx_base: &str, index_base: &str) -> Self {
        Self {
            gateway,
            vx_base: vx_base.trim_end_matches('/').to_owned(),
            index_base: index_base.trim_end_matches('/').to_owned(),
        }
    }

    /// One VX contract's sessions; `Ok(None)` when Cboe has no file for that expiry.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn vx(&self, expiry: Date) -> Result<Option<Vec<VxSession>>, ProviderError> {
        let req = GatewayRequest::new(CBOE, &format!("{}/VX_{expiry}.csv", self.vx_base))?
            .with_idempotent(true);
        match self.gateway.get(&req).await {
            Ok(r) => parse_vx(&r.body).map(Some),
            Err(ProviderError::Status {
                status: 403 | 404, ..
            }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// One index's daily closes (`VIX`, `VIX3M`, …).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn index(&self, symbol: &str) -> Result<Vec<IndexClose>, ProviderError> {
        if !symbol.bytes().all(|b| b.is_ascii_alphanumeric()) || symbol.len() > 12 {
            return Err(ProviderError::parse(CBOE, "bad index symbol"));
        }
        let req = GatewayRequest::new(CBOE, &format!("{}/{symbol}_History.csv", self.index_base))?
            .with_idempotent(true);
        parse_index(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn vx_files_and_index_histories_parse() {
        let vx = parse_vx(
            b"Trade Date,Futures,Open,High,Low,Close,Settle,Change,Total Volume,EFP,Open Interest\n\
2026-12-08,Z (Dec 2026),22.01,22.3,20.75,21.15,20.9049,-1.09,87595,0,83084\n\
2026-03-23,Z (Dec 2026),0.0000,17.5,0.0,0.0,23.675,0,0,0,0\n",
        )
        .unwrap();
        assert_eq!(vx.len(), 2);
        assert_eq!(vx[0].date.to_string(), "2026-03-23");
        assert_eq!(vx[0].open, None);
        assert_eq!(vx[1].settle, Some(20.9049));
        assert!(parse_vx(b"a,b\n1,2").is_err());
        let ix = parse_index(
            b"DATE,OPEN,HIGH,LOW,CLOSE\n12/09/2026,22.7,23.3,20.4,20.73\n12/08/2026,1,1,1,21.83\n",
        )
        .unwrap();
        assert_eq!(ix[1], ("2026-12-09".parse().unwrap(), 20.73));
    }

    #[test]
    fn expiries_follow_the_cfe_rule() {
        let none = |_: Date| false;
        // Third Friday of Jan 2027 = 01-15; minus 30 days = Wed 2026-12-16.
        assert_eq!(
            vx_expiry(2026, 12, &none).unwrap().to_string(),
            "2026-12-16"
        );
        let list = vx_expiries(
            "2026-12-01".parse().unwrap(),
            "2027-03-31".parse().unwrap(),
            &none,
        );
        assert_eq!(list.len(), 4);
        assert_eq!(
            known_from("2026-12-08".parse().unwrap())
                .unwrap()
                .to_string(),
            "2026-12-09T06:00:00Z"
        );
    }
}
