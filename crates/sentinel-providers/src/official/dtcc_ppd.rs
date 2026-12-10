//! DTCC Data Repository public price dissemination (CFTC Part 43) for `SDRV`
//! (PersonalBB parity batch T): the keyless end-of-day cumulative files
//! `{base}/cftc/eod/CFTC_CUMULATIVE_{RATES|CREDITS|FOREX}_YYYY_MM_DD.zip`, published about
//! 00:15 UTC of the next day. One zip holds one CSV of every disseminated action of the
//! day; this module keeps the columns the screen reads. Capped notionals (`"1,000,000+"`)
//! count at the cap and are flagged, so volumes are lower bounds.

use std::io::{Cursor, Read};
use std::sync::Arc;

use jiff::civil::Date;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id.
pub const DTCC: &str = "dtcc";
/// File root.
pub const DTCC_BASE: &str = "https://kgc0418-tdw-data-0.s3.amazonaws.com";
/// Largest zip accepted.
pub const MAX_ZIP: usize = 40 * 1024 * 1024;
/// Largest CSV read from a zip.
pub const MAX_CSV: u64 = 600 * 1024 * 1024;

/// Asset classes: `(key, file name)`.
pub const SDR_CLASSES: [(&str, &str); 3] =
    [("rates", "RATES"), ("credit", "CREDITS"), ("fx", "FOREX")];

/// One disseminated row, reduced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SdrRow {
    pub id: String,
    pub action: String,
    pub event: String,
    /// Execution timestamp text (ISO 8601).
    pub executed: String,
    pub effective: Option<Date>,
    pub expiration: Option<Date>,
    /// Platform MIC (`XOFF` = off-facility).
    pub platform: String,
    pub cleared: bool,
    pub block: bool,
    pub notional1: Option<f64>,
    pub ccy1: String,
    pub notional2: Option<f64>,
    pub ccy2: String,
    pub capped: bool,
    pub fixed_rate: Option<f64>,
    pub underlier: String,
    pub product: String,
}

fn amount(s: &str) -> (Option<f64>, bool) {
    let capped = s.contains('+');
    let clean: String = s
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    (clean.parse::<f64>().ok().filter(|v| v.is_finite()), capped)
}

fn date(s: &str) -> Option<Date> {
    s.get(..10).and_then(|d| d.parse().ok())
}

/// Parses the CSV of one cumulative file.
///
/// # Errors
/// [`ProviderError::Parse`] when the header lacks the action column.
pub fn parse_csv<R: Read>(reader: R) -> Result<Vec<SdrRow>, ProviderError> {
    let mut rdr = csv::ReaderBuilder::new().flexible(true).from_reader(reader);
    let headers = rdr
        .headers()
        .map_err(|e| ProviderError::parse(DTCC, format!("csv header: {e}")))?
        .clone();
    let col = |name: &str| {
        headers
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(name))
    };
    let action =
        col("Action type").ok_or_else(|| ProviderError::parse(DTCC, "no action column"))?;
    let idx = [
        col("Dissemination Identifier"),
        col("Event type"),
        col("Execution Timestamp"),
        col("Effective Date"),
        col("Expiration Date"),
        col("Platform identifier"),
        col("Cleared"),
        col("Block trade election indicator"),
        col("Notional amount-Leg 1"),
        col("Notional currency-Leg 1"),
        col("Notional amount-Leg 2"),
        col("Notional currency-Leg 2"),
        col("Fixed rate-Leg 1"),
        col("Underlying Asset Name"),
        col("UPI FISN"),
        col("Underlier ID-Leg 1"),
    ];
    let mut out = Vec::new();
    for rec in rdr.records() {
        let Ok(rec) = rec else { continue };
        let get = |i: Option<usize>| i.and_then(|i| rec.get(i)).unwrap_or("").trim();
        let (n1, cap1) = amount(get(idx[8]));
        let (n2, cap2) = amount(get(idx[10]));
        let underlier = if get(idx[13]).is_empty() {
            get(idx[15])
        } else {
            get(idx[13])
        };
        out.push(SdrRow {
            id: get(idx[0]).to_owned(),
            action: rec.get(action).unwrap_or("").trim().to_ascii_uppercase(),
            event: get(idx[1]).to_ascii_uppercase(),
            executed: get(idx[2]).to_owned(),
            effective: date(get(idx[3])),
            expiration: date(get(idx[4])),
            platform: get(idx[5]).to_ascii_uppercase(),
            cleared: matches!(
                get(idx[6]).to_ascii_uppercase().as_str(),
                "Y" | "C" | "TRUE"
            ),
            block: matches!(get(idx[7]).to_ascii_uppercase().as_str(), "Y" | "TRUE"),
            notional1: n1,
            ccy1: get(idx[9]).to_ascii_uppercase(),
            notional2: n2,
            ccy2: get(idx[11]).to_ascii_uppercase(),
            capped: cap1 || cap2,
            fixed_rate: get(idx[12]).parse().ok().filter(|v: &f64| v.is_finite()),
            underlier: underlier.chars().take(120).collect(),
            product: get(idx[14]).chars().take(120).collect(),
        });
    }
    Ok(out)
}

/// Parses a cumulative zip (its first CSV entry).
///
/// # Errors
/// [`ProviderError::Parse`] for a bad archive or CSV.
pub fn parse_zip(bytes: &[u8]) -> Result<Vec<SdrRow>, ProviderError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| ProviderError::parse(DTCC, format!("zip: {e}")))?;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| ProviderError::parse(DTCC, format!("zip entry: {e}")))?;
        let is_csv = entry
            .name()
            .map(|n| n.to_ascii_lowercase().ends_with(".csv"))
            .unwrap_or(false);
        if is_csv {
            return parse_csv(entry.take(MAX_CSV));
        }
    }
    Err(ProviderError::parse(DTCC, "zip without a csv"))
}

/// The file name of one class and day.
#[must_use]
pub fn eod_path(file: &str, day: Date) -> String {
    format!(
        "cftc/eod/CFTC_CUMULATIVE_{file}_{:04}_{:02}_{:02}.zip",
        day.year(),
        day.month(),
        day.day()
    )
}

/// The client.
#[derive(Debug, Clone)]
pub struct DtccPpd {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl DtccPpd {
    /// Client over `gateway`; `base` is [`DTCC_BASE`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// The zip of one class and day, `None` when the repository has no such file.
    ///
    /// # Errors
    /// Gateway errors other than 403/404; a zip over [`MAX_ZIP`].
    pub async fn eod_zip(&self, file: &str, day: Date) -> Result<Option<Vec<u8>>, ProviderError> {
        let url = format!("{}/{}", self.base, eod_path(file, day));
        let req = GatewayRequest::new(DTCC, &url)?.with_idempotent(true);
        match self.gateway.get(&req).await {
            Ok(r) if r.body.len() > MAX_ZIP => {
                Err(ProviderError::parse(DTCC, "file larger than expected"))
            }
            Ok(r) => Ok(Some(r.body)),
            Err(ProviderError::Status {
                status: 403 | 404, ..
            }) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn csv_rows_keep_the_columns_read() {
        let csv = "Dissemination Identifier,Action type,Event type,Execution Timestamp,Effective Date,Expiration Date,Platform identifier,Cleared,Notional amount-Leg 1,Notional currency-Leg 1,Notional amount-Leg 2,Notional currency-Leg 2,UPI FISN\n\
1,NEWT,TRAD,2026-12-09T14:00:00Z,2026-12-11,2036-12-11,XOFF,Y,\"250,000,000+\",USD,,,NA/O Fix Flt USD\n\
2,CANC,TRAD,2026-12-09T15:00:00Z,,,BBSF,N,1000,EUR,,,X\n";
        let rows = parse_csv(csv.as_bytes()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].notional1, Some(250_000_000.0));
        assert!(rows[0].capped && rows[0].cleared);
        assert_eq!(rows[0].expiration, Some(Date::constant(2036, 12, 11)));
        assert_eq!(rows[1].action, "CANC");
        assert_eq!(
            eod_path("RATES", Date::constant(2026, 1, 2)),
            "cftc/eod/CFTC_CUMULATIVE_RATES_2026_01_02.zip"
        );
        assert!(parse_csv("a,b\n1,2\n".as_bytes()).is_err());
    }
}
