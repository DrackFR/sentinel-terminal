//! Pure, offline EODHD payload parsers (`sonic-rs`, Rule D3).
//!
//! `adjusted_close` and the split-adjusted dividend `value` are deliberately **not
//! modelled** in any wire struct, so they can never become a stored price or cash
//! amount. Error messages carry the `sonic-rs` category, line and column only (never a
//! snippet of the body).

use std::borrow::Cow;
use std::fmt;

use jiff::civil::Date;
use sentinel_core::RawOhlcvBar;
use serde::de::{self, Deserializer, Visitor};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::official::common::date_to_ns;

pub(super) const PROVIDER: &str = "eodhd";

/// One raw traded bar of a Bulk EOD response, still keyed by the vendor code.
#[derive(Debug, Clone, PartialEq)]
pub struct EodhdBulkRecord {
    /// Vendor ticker without the exchange suffix (e.g. `AAPL`).
    pub code: String,
    /// Trading day.
    pub date: Date,
    /// Raw traded OHLCV (`timestamp_ns` = midnight UTC of `date`).
    pub bar: RawOhlcvBar,
}

/// Result of [`parse_bulk_eod`].
#[derive(Debug, Clone, Default)]
pub struct EodhdBulkParse {
    /// Complete rows, in payload order.
    pub records: Vec<EodhdBulkRecord>,
    /// Rows skipped because a raw `open`/`high`/`low`/`close` was missing.
    pub incomplete_rows: usize,
}

/// One dated raw bar of a single-symbol EOD response.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EodhdDailyRecord {
    /// Trading day.
    pub date: Date,
    /// Raw traded OHLCV.
    pub bar: RawOhlcvBar,
}

/// Vendor split row (`/api/splits/...`): `new/old` share ratio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EodhdSplitRecord {
    /// Ex-date.
    pub ex_date: Date,
    /// New shares.
    pub new_shares: f64,
    /// Old shares.
    pub old_shares: f64,
}

/// Vendor dividend row (`/api/div/...`), raw (unadjusted) cash amount only.
#[derive(Debug, Clone, PartialEq)]
pub struct EodhdDividendRecord {
    /// Ex-date (`date`).
    pub ex_date: Date,
    /// `declarationDate`, when the vendor knows it.
    pub declaration_date: Option<Date>,
    /// `recordDate`.
    pub record_date: Option<Date>,
    /// `paymentDate`.
    pub payment_date: Option<Date>,
    /// `unadjustedValue` (raw cash per share). `None` when the vendor only sent the
    /// split-adjusted `value`, which is never used (Rule D3).
    pub raw_amount: Option<f64>,
    /// ISO currency code reported by the vendor.
    pub currency: Option<String>,
}

fn json_error(what: &str, e: &sonic_rs::Error) -> ProviderError {
    ProviderError::parse(
        PROVIDER,
        format!(
            "{what}: {:?} error at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        ),
    )
}

/// Accepts a JSON number, a numeric string, or `null`; anything else is `None`.
/// Non-finite values are rejected.
fn de_num<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    struct NumVisitor;

    impl<'de> Visitor<'de> for NumVisitor {
        type Value = Option<f64>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a number, a numeric string or null")
        }

        fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
            Ok(v.is_finite().then_some(v))
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            Ok(Some(v as f64))
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok(Some(v as f64))
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            Ok(v.trim().parse::<f64>().ok().filter(|x| x.is_finite()))
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(NumVisitor)
        }
    }

    d.deserialize_any(NumVisitor)
}

/// Strict `YYYY-MM-DD` (a trailing time part is ignored).
pub(super) fn parse_date(s: &str) -> Option<Date> {
    let b = s.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i32> {
        let mut v = 0i32;
        for &c in b.get(r)? {
            if !c.is_ascii_digit() {
                return None;
            }
            v = v * 10 + i32::from(c - b'0');
        }
        Some(v)
    };
    let year = i16::try_from(num(0..4)?).ok()?;
    let month = i8::try_from(num(5..7)?).ok()?;
    let day = i8::try_from(num(8..10)?).ok()?;
    Date::new(year, month, day).ok()
}

/// Optional vendor date: `null`, empty, `0000-00-00` or unparseable -> `None`.
fn opt_date(s: Option<&str>) -> Option<Date> {
    s.and_then(parse_date)
}

fn required_date(s: &str) -> Result<Date, ProviderError> {
    parse_date(s).ok_or_else(|| ProviderError::parse(PROVIDER, format!("bad ISO date `{s}`")))
}

/// Raw OHLCV of a wire row; `None` when any price is missing (no-trade row).
fn raw_bar(
    timestamp_ns: i64,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
) -> Option<RawOhlcvBar> {
    let (Some(open), Some(high), Some(low), Some(close)) = (open, high, low, close) else {
        return None;
    };
    Some(RawOhlcvBar {
        timestamp_ns,
        open,
        high,
        low,
        close,
        volume: volume.unwrap_or(0.0),
    })
}

// `adjusted_close` and every `filter=extended` indicator are deliberately not modelled.
#[derive(Deserialize)]
struct BulkRow<'a> {
    #[serde(borrow)]
    code: Cow<'a, str>,
    #[serde(borrow)]
    date: Cow<'a, str>,
    #[serde(default, deserialize_with = "de_num")]
    open: Option<f64>,
    #[serde(default, deserialize_with = "de_num")]
    high: Option<f64>,
    #[serde(default, deserialize_with = "de_num")]
    low: Option<f64>,
    #[serde(default, deserialize_with = "de_num")]
    close: Option<f64>,
    #[serde(default, deserialize_with = "de_num")]
    volume: Option<f64>,
}

/// Parses a Bulk EOD body (`/api/eod-bulk-last-day/{EXCHANGE}?fmt=json&filter=extended`)
/// into raw bars. Pure and offline: no identity resolution, no look-ahead filtering.
pub fn parse_bulk_eod(body: &[u8]) -> Result<EodhdBulkParse, ProviderError> {
    let rows: Vec<BulkRow<'_>> =
        sonic_rs::from_slice(body).map_err(|e| json_error("bulk eod json", &e))?;
    let mut records = Vec::with_capacity(rows.len());
    let mut incomplete_rows = 0usize;
    // A bulk day almost always shares one date: parse it once.
    let mut cached: Option<(&str, Date, i64)> = None;
    for row in &rows {
        let (date, ts_ns) = match cached {
            Some((s, d, ns)) if s == row.date.as_ref() => (d, ns),
            _ => {
                let d = required_date(&row.date)?;
                let ns = date_to_ns(d)?;
                cached = Some((row.date.as_ref(), d, ns));
                (d, ns)
            }
        };
        match raw_bar(ts_ns, row.open, row.high, row.low, row.close, row.volume) {
            Some(bar) => records.push(EodhdBulkRecord {
                code: row.code.as_ref().to_owned(),
                date,
                bar,
            }),
            None => incomplete_rows += 1,
        }
    }
    Ok(EodhdBulkParse {
        records,
        incomplete_rows,
    })
}

// `adjusted_close` is deliberately not modelled (Rule D3).
#[derive(Deserialize)]
struct DailyRow<'a> {
    #[serde(borrow)]
    date: Cow<'a, str>,
    #[serde(default, deserialize_with = "de_num")]
    open: Option<f64>,
    #[serde(default, deserialize_with = "de_num")]
    high: Option<f64>,
    #[serde(default, deserialize_with = "de_num")]
    low: Option<f64>,
    #[serde(default, deserialize_with = "de_num")]
    close: Option<f64>,
    #[serde(default, deserialize_with = "de_num")]
    volume: Option<f64>,
}

/// Parses a single-symbol EOD body (`/api/eod/{TICKER}.{EXCHANGE}?fmt=json`). Rows with
/// a missing raw price are skipped.
pub fn parse_daily_eod(body: &[u8]) -> Result<Vec<EodhdDailyRecord>, ProviderError> {
    let rows: Vec<DailyRow<'_>> =
        sonic_rs::from_slice(body).map_err(|e| json_error("eod json", &e))?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let date = required_date(&row.date)?;
        if let Some(bar) = raw_bar(
            date_to_ns(date)?,
            row.open,
            row.high,
            row.low,
            row.close,
            row.volume,
        ) {
            out.push(EodhdDailyRecord { date, bar });
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
struct SplitRow<'a> {
    #[serde(borrow)]
    date: Cow<'a, str>,
    #[serde(borrow)]
    split: Cow<'a, str>,
}

/// `"4.000000/1.000000"` -> `(4.0, 1.0)`; both sides finite and positive.
pub(super) fn parse_split_ratio(s: &str) -> Option<(f64, f64)> {
    let (new, old) = s.split_once('/')?;
    let new = new.trim().parse::<f64>().ok()?;
    let old = old.trim().parse::<f64>().ok()?;
    (new.is_finite() && old.is_finite() && new > 0.0 && old > 0.0).then_some((new, old))
}

/// Parses `/api/splits/{TICKER}.{EXCHANGE}?fmt=json`. A malformed ratio is a payload
/// error (never silently dropped: a missing split corrupts every adjusted view).
pub fn parse_splits(body: &[u8]) -> Result<Vec<EodhdSplitRecord>, ProviderError> {
    let rows: Vec<SplitRow<'_>> =
        sonic_rs::from_slice(body).map_err(|e| json_error("splits json", &e))?;
    rows.iter()
        .map(|r| {
            let (new_shares, old_shares) = parse_split_ratio(&r.split).ok_or_else(|| {
                ProviderError::parse(PROVIDER, format!("bad split ratio `{}`", r.split))
            })?;
            Ok(EodhdSplitRecord {
                ex_date: required_date(&r.date)?,
                new_shares,
                old_shares,
            })
        })
        .collect()
}

// The split-adjusted `value` is deliberately not modelled (Rule D3).
#[derive(Deserialize)]
struct DividendRow<'a> {
    #[serde(borrow)]
    date: Cow<'a, str>,
    #[serde(default, borrow, rename = "declarationDate")]
    declaration_date: Option<Cow<'a, str>>,
    #[serde(default, borrow, rename = "recordDate")]
    record_date: Option<Cow<'a, str>>,
    #[serde(default, borrow, rename = "paymentDate")]
    payment_date: Option<Cow<'a, str>>,
    #[serde(default, rename = "unadjustedValue", deserialize_with = "de_num")]
    unadjusted_value: Option<f64>,
    #[serde(default, borrow)]
    currency: Option<Cow<'a, str>>,
}

/// Parses `/api/div/{TICKER}.{EXCHANGE}?fmt=json`.
pub fn parse_dividends(body: &[u8]) -> Result<Vec<EodhdDividendRecord>, ProviderError> {
    let rows: Vec<DividendRow<'_>> =
        sonic_rs::from_slice(body).map_err(|e| json_error("dividends json", &e))?;
    rows.iter()
        .map(|r| {
            Ok(EodhdDividendRecord {
                ex_date: required_date(&r.date)?,
                declaration_date: opt_date(r.declaration_date.as_deref()),
                record_date: opt_date(r.record_date.as_deref()),
                payment_date: opt_date(r.payment_date.as_deref()),
                raw_amount: r.unadjusted_value.filter(|v| *v >= 0.0),
                currency: r
                    .currency
                    .as_deref()
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                    .map(str::to_owned),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn dates_are_strict_and_placeholders_are_none() {
        assert_eq!(
            parse_date("2026-12-04"),
            Some(jiff::civil::date(2026, 12, 4))
        );
        assert_eq!(
            parse_date("2026-12-04 00:00:00"),
            Some(jiff::civil::date(2026, 12, 4))
        );
        assert_eq!(parse_date("0000-00-00"), None);
        assert_eq!(parse_date("2026-02-30"), None);
        assert_eq!(parse_date("26-12-04"), None);
        assert_eq!(opt_date(Some("")), None);
        assert_eq!(opt_date(None), None);
    }

    #[test]
    fn split_ratios_parse_new_over_old() {
        assert_eq!(parse_split_ratio("4.000000/1.000000"), Some((4.0, 1.0)));
        assert_eq!(parse_split_ratio("1/10"), Some((1.0, 10.0)));
        assert_eq!(parse_split_ratio("0/1"), None);
        assert_eq!(parse_split_ratio("4:1"), None);
        assert_eq!(parse_split_ratio("NaN/1"), None);
    }

    #[test]
    fn bulk_rows_ignore_adjusted_close_and_skip_incomplete_rows() {
        let body = br#"[
            {"code":"AAA","exchange_short_name":"XX","date":"2026-12-04","open":10,"high":"11.5","low":9.5,"close":11,"adjusted_close":5.5,"volume":1000,"ema_50":1.0},
            {"code":"BBB","exchange_short_name":"XX","date":"2026-12-04","open":null,"high":1,"low":1,"close":1,"adjusted_close":1,"volume":0}
        ]"#;
        let p = parse_bulk_eod(body).unwrap();
        assert_eq!(p.incomplete_rows, 1);
        assert_eq!(p.records.len(), 1);
        let r = &p.records[0];
        assert_eq!(r.code, "AAA");
        assert_eq!(
            (r.bar.open, r.bar.high, r.bar.low, r.bar.close),
            (10.0, 11.5, 9.5, 11.0)
        );
        assert_eq!(r.bar.timestamp_ns, date_to_ns(r.date).unwrap());
    }

    #[test]
    fn parse_errors_never_echo_the_body() {
        let err = parse_bulk_eod(b"[{\"code\": \"SECRET-IN-BODY\", \"date\": 7").unwrap_err();
        assert!(!err.to_string().contains("SECRET-IN-BODY"), "{err}");
    }

    #[test]
    fn dividends_keep_only_the_unadjusted_amount() {
        let body = br#"[
            {"date":"2026-08-10","declarationDate":"2026-07-30","recordDate":"2026-08-11","paymentDate":"2026-08-20","value":0.05,"unadjustedValue":0.2,"currency":"USD"},
            {"date":"2026-05-10","declarationDate":null,"value":0.05,"currency":""}
        ]"#;
        let d = parse_dividends(body).unwrap();
        assert_eq!(d[0].raw_amount, Some(0.2));
        assert_eq!(d[0].declaration_date, Some(jiff::civil::date(2026, 7, 30)));
        assert_eq!(d[0].currency.as_deref(), Some("USD"));
        assert_eq!(d[1].raw_amount, None);
        assert_eq!(d[1].declaration_date, None);
        assert_eq!(d[1].currency, None);
    }
}
