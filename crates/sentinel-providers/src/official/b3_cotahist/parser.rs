//! Zero-allocation streaming parser for the B3 COTAHIST fixed-width layout.
//!
//! Every record is exactly **245 bytes** (plus CR/LF). Layout (1-based, inclusive):
//!
//! | Field | Pos | Len | Notes |
//! |---|---|---|---|
//! | `TIPREG` | 1-2 | 2 | `00` header, `01` quote, `99` trailer |
//! | `DATA`   | 3-10 | 8 | `AAAAMMDD` trade date |
//! | `CODBDI` | 11-12 | 2 | BDI code |
//! | `CODNEG` | 13-24 | 12 | ticker, space padded |
//! | `TPMERC` | 25-27 | 3 | market type |
//! | `PREABE` / `PREMAX` / `PREMIN` / `PREULT` | 57-69 / 70-82 / 83-95 / 109-121 | 13 | prices, **2 implied decimals** |
//! | `TOTNEG` | 148-152 | 5 | trade count |
//! | `QUATOT` | 153-170 | 18 | quantity traded (units) |
//! | `VOLTOT` | 171-188 | 18 | financial volume, 2 implied decimals |
//! | `FATCOT` | 211-217 | 7 | quotation factor |
//! | `CODISI` | 231-242 | 12 | ISIN |
//!
//! # `FATCOT` handling
//!
//! `FATCOT` is the number of units a quoted price refers to (`1` = price per share,
//! `1000` = price per lot of 1,000 units). Raw prices are stored **per unit**:
//! `price = PRExxx / 100 / FATCOT`. A `FATCOT` of `0` (seen on some legacy rows) is
//! treated as `1`. `QUATOT` is never scaled, so `price * quantity` stays the traded
//! notional. The unscaled factor is exposed as [`QuoteRecord::quotation_factor`].
//!
//! Memory: [`for_each_quote`] reuses one line buffer, so peak RAM is the I/O buffer
//! plus a single 247-byte record regardless of file size (the 100k-line benchmark
//! file never materializes more than the caller's backing store).

use std::io::BufRead;

use crate::error::ProviderError;
use crate::official::common::{days_from_civil, NANOS_PER_DAY};

const PROVIDER: &str = "b3_cotahist";

/// Length of every COTAHIST record, excluding the line terminator.
pub const RECORD_LEN: usize = 245;

/// One daily quote (`TIPREG = 01`), borrowing text fields from the line buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteRecord<'a> {
    /// Trade year.
    pub year: i32,
    /// Trade month (1-12).
    pub month: u8,
    /// Trade day (1-31).
    pub day: u8,
    /// Trade date at midnight UTC, epoch nanoseconds.
    pub timestamp_ns: i64,
    /// BDI code.
    pub bdi_code: &'a str,
    /// Vendor ticker (`CODNEG`), trimmed.
    pub ticker: &'a str,
    /// Market type (`TPMERC`).
    pub market_type: u16,
    /// ISIN (`CODISI`), trimmed.
    pub isin: &'a str,
    /// Raw open per unit.
    pub open: f64,
    /// Raw high per unit.
    pub high: f64,
    /// Raw low per unit.
    pub low: f64,
    /// Raw last/close per unit.
    pub close: f64,
    /// Number of trades.
    pub trades: u32,
    /// Quantity traded (units, unscaled).
    pub quantity: u64,
    /// Financial volume in BRL.
    pub volume_brl: f64,
    /// Unscaled quotation factor (`FATCOT`, `1` when absent).
    pub quotation_factor: u32,
}

/// A classified COTAHIST line.
#[derive(Debug, Clone, PartialEq)]
pub enum Record<'a> {
    /// `TIPREG = 00`.
    Header {
        /// File tag such as `COTAHIST.2026`.
        file_name: &'a str,
    },
    /// `TIPREG = 01`.
    Quote(QuoteRecord<'a>),
    /// `TIPREG = 99`.
    Trailer {
        /// Total number of records including header and trailer.
        total_records: u64,
    },
}

/// Counters returned by [`for_each_quote`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CotahistStats {
    /// Quote (`01`) records seen.
    pub quotes: u64,
    /// Whether a header was present.
    pub header: bool,
    /// Trailer-declared record total, if a trailer was present.
    pub trailer_total: Option<u64>,
}

fn bad(reason: impl Into<String>) -> ProviderError {
    ProviderError::parse(PROVIDER, reason)
}

#[inline]
fn digits(field: &[u8]) -> Result<u64, ProviderError> {
    let mut n: u64 = 0;
    for &b in field {
        let d = b.wrapping_sub(b'0');
        if d > 9 {
            return Err(bad("non-digit in numeric field"));
        }
        n = n * 10 + u64::from(d);
    }
    Ok(n)
}

fn text(field: &[u8]) -> Result<&str, ProviderError> {
    std::str::from_utf8(field)
        .map(str::trim)
        .map_err(|_| bad("non-ASCII text in identifier field"))
}

/// Days in a month (Gregorian).
const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}

/// Parses one 245-byte line (without CR/LF).
pub fn parse_line(line: &[u8]) -> Result<Record<'_>, ProviderError> {
    if line.len() != RECORD_LEN {
        return Err(bad(format!("record length {} != {RECORD_LEN}", line.len())));
    }
    match &line[0..2] {
        b"00" => Ok(Record::Header {
            file_name: text(&line[2..15])?,
        }),
        b"99" => Ok(Record::Trailer {
            total_records: digits(&line[31..42])?,
        }),
        b"01" => parse_quote(line).map(Record::Quote),
        other => Err(bad(format!(
            "unknown TIPREG `{}`",
            String::from_utf8_lossy(other)
        ))),
    }
}

fn parse_quote(line: &[u8]) -> Result<QuoteRecord<'_>, ProviderError> {
    let year = digits(&line[2..6])? as i32;
    let month = digits(&line[6..8])? as u8;
    let day = digits(&line[8..10])? as u8;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return Err(bad(format!(
            "invalid trade date {year:04}{month:02}{day:02}"
        )));
    }
    let fatcot = digits(&line[210..217])?;
    let factor = if fatcot == 0 { 1 } else { fatcot };
    let price = |range: std::ops::Range<usize>| -> Result<f64, ProviderError> {
        Ok(digits(&line[range])? as f64 / 100.0 / factor as f64)
    };
    Ok(QuoteRecord {
        year,
        month,
        day,
        timestamp_ns: days_from_civil(year, u32::from(month), u32::from(day))
            .checked_mul(NANOS_PER_DAY)
            .ok_or_else(|| {
                bad(format!(
                    "trade date {year:04}{month:02}{day:02} out of range"
                ))
            })?,
        bdi_code: text(&line[10..12])?,
        ticker: text(&line[12..24])?,
        market_type: digits(&line[24..27])? as u16,
        isin: text(&line[230..242])?,
        open: price(56..69)?,
        high: price(69..82)?,
        low: price(82..95)?,
        close: price(108..121)?,
        trades: digits(&line[147..152])? as u32,
        quantity: digits(&line[152..170])?,
        volume_brl: digits(&line[170..188])? as f64 / 100.0,
        quotation_factor: factor as u32,
    })
}

/// Streams a COTAHIST file, invoking `on_quote` for every `01` record.
///
/// Validates the line length of every record and, when a trailer is present, that its
/// declared total equals the number of records read.
pub fn for_each_quote<R: BufRead>(
    mut reader: R,
    mut on_quote: impl FnMut(&QuoteRecord<'_>) -> Result<(), ProviderError>,
) -> Result<CotahistStats, ProviderError> {
    let mut buf: Vec<u8> = Vec::with_capacity(RECORD_LEN + 2);
    let mut stats = CotahistStats::default();
    let mut lines: u64 = 0;
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| bad(format!("read error: {e}")))?;
        if n == 0 {
            break;
        }
        let mut end = buf.len();
        while end > 0 && matches!(buf[end - 1], b'\n' | b'\r') {
            end -= 1;
        }
        if end == 0 {
            continue;
        }
        lines += 1;
        match parse_line(&buf[..end]).map_err(|e| bad(format!("line {lines}: {e}")))? {
            Record::Header { .. } => stats.header = true,
            Record::Quote(q) => {
                stats.quotes += 1;
                on_quote(&q)?;
            }
            Record::Trailer { total_records } => stats.trailer_total = Some(total_records),
        }
    }
    if let Some(total) = stats.trailer_total {
        if total != lines {
            return Err(bad(format!(
                "trailer declares {total} records but {lines} were read"
            )));
        }
    }
    Ok(stats)
}

/// Fixture / benchmark helper: renders one quote line (245 bytes, no terminator).
///
/// Prices are given in cents (the on-disk integer).
#[must_use]
pub fn format_quote_line(
    date: (i32, u32, u32),
    ticker: &str,
    prices_cents: [u64; 4],
    quantity: u64,
    volume_cents: u64,
    fatcot: u64,
) -> String {
    let mut s = String::with_capacity(RECORD_LEN);
    s.push_str("01");
    s.push_str(&format!("{:04}{:02}{:02}", date.0, date.1, date.2));
    s.push_str("02");
    s.push_str(&format!("{ticker:<12}"));
    s.push_str("010");
    s.push_str(&format!("{:<12}", "NOME RES"));
    s.push_str(&format!("{:<10}", "ON"));
    s.push_str("   ");
    s.push_str("R$  ");
    let [open, high, low, close] = prices_cents;
    let med = (open + high + low + close) / 4;
    for p in [open, high, low, med, close, close, close] {
        s.push_str(&format!("{p:013}"));
    }
    s.push_str("00042");
    s.push_str(&format!("{quantity:018}"));
    s.push_str(&format!("{volume_cents:018}"));
    s.push_str(&format!("{:013}", 0));
    s.push('0');
    s.push_str("99991231");
    s.push_str(&format!("{fatcot:07}"));
    s.push_str(&format!("{:013}", 0));
    s.push_str(&format!("{:<12}", "BRTESTACNOR0"));
    s.push_str("123");
    s
}

/// Fixture helper: renders a `00` header line (245 bytes, no terminator).
#[must_use]
pub fn format_header_line(year: i32, generated: (i32, u32, u32)) -> String {
    let mut s = format!(
        "00COTAHIST.{year:04}BOVESPA {:04}{:02}{:02}",
        generated.0, generated.1, generated.2
    );
    s.push_str(&" ".repeat(RECORD_LEN - s.len()));
    s
}

/// Fixture helper: renders a `99` trailer line declaring `total_records`.
#[must_use]
pub fn format_trailer_line(year: i32, generated: (i32, u32, u32), total_records: u64) -> String {
    let mut s = format!(
        "99COTAHIST.{year:04}BOVESPA {:04}{:02}{:02}{total_records:011}",
        generated.0, generated.1, generated.2
    );
    s.push_str(&" ".repeat(RECORD_LEN - s.len()));
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn formatted_line_is_exactly_245_bytes_and_roundtrips() {
        let line = format_quote_line(
            (2026, 12, 4),
            "PETR4",
            [3100, 3250, 3050, 3199],
            1_000_000,
            319_000_000,
            1,
        );
        assert_eq!(line.len(), RECORD_LEN);
        let Record::Quote(q) = parse_line(line.as_bytes()).unwrap() else {
            panic!("not a quote");
        };
        assert_eq!((q.year, q.month, q.day), (2026, 12, 4));
        assert_eq!(q.ticker, "PETR4");
        assert_eq!(q.isin, "BRTESTACNOR0");
        assert_eq!(q.bdi_code, "02");
        assert_eq!(q.market_type, 10);
        assert!((q.open - 31.00).abs() < 1e-9);
        assert!((q.close - 31.99).abs() < 1e-9);
        assert_eq!(q.quantity, 1_000_000);
        assert!((q.volume_brl - 3_190_000.0).abs() < 1e-6);
        assert_eq!(q.trades, 42);
    }

    #[test]
    fn fatcot_scales_prices_to_per_unit_but_not_quantity() {
        let line = format_quote_line(
            (2026, 1, 2),
            "OLDLOT",
            [1_000_000, 1_000_000, 1_000_000, 1_000_000],
            5_000,
            500_000_000,
            1000,
        );
        let Record::Quote(q) = parse_line(line.as_bytes()).unwrap() else {
            panic!()
        };
        assert!(
            (q.close - 10.0).abs() < 1e-9,
            "10,000.00 per 1000 units = 10.00/unit"
        );
        assert_eq!(q.quantity, 5_000);
        assert_eq!(q.quotation_factor, 1000);
        let zero = format_quote_line((2026, 1, 2), "LEGACY", [100; 4], 1, 100, 0);
        let Record::Quote(z) = parse_line(zero.as_bytes()).unwrap() else {
            panic!()
        };
        assert_eq!(z.quotation_factor, 1);
        assert!((z.close - 1.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_bad_length_type_and_dates() {
        assert!(parse_line(b"01short").is_err());
        let mut line = format_quote_line((2026, 12, 4), "X", [1; 4], 1, 1, 1);
        line.replace_range(0..2, "42");
        assert!(parse_line(line.as_bytes()).is_err());
        let feb30 = format_quote_line((2026, 2, 30), "X", [1; 4], 1, 1, 1);
        assert!(parse_line(feb30.as_bytes()).is_err());
        let mut nondigit = format_quote_line((2026, 12, 4), "X", [1; 4], 1, 1, 1);
        nondigit.replace_range(56..58, "1A");
        assert!(parse_line(nondigit.as_bytes()).is_err());
        // Year 9999 does not fit i64 nanoseconds: typed error, never an overflow panic.
        let far = format_quote_line((9999, 1, 1), "X", [1; 4], 1, 1, 1);
        assert_eq!(far.len(), RECORD_LEN);
        assert!(parse_line(far.as_bytes()).is_err());
    }

    #[test]
    fn leap_day_is_valid_only_in_leap_years() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
    }
}
