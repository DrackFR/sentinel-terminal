//! Published academic factor files (keyless, official publishers):
//!
//! - `NEFIN`: NEFIN-USP daily Brazilian risk factors,
//!   `https://nefin.com.br/nefindata/risk-factors/nefin_factors.csv` (decimal fractions;
//!   columns `date`, `rm_minus_rf`, `smb`, `hml`, `wml`, `iml`, `risk_free`).
//! - `FAMA`: Kenneth R. French data library, `…/ftp/<FILE>_CSV.zip` (one CSV per zip,
//!   values in percent, `YYYYMMDD` daily or `YYYYMM` monthly rows; the annual block and
//!   the footnotes after the first non-date line are ignored).
//!
//! Both parsers return [`FactorTable`]s in decimal fractions (PersonalBB
//! `sources/nefin.py`, `sources/fama_french.py`).

use std::io::{Cursor, Read};
use std::sync::Arc;

use jiff::civil::Date;
use sentinel_core::quant::fstats::FactorTable;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id of NEFIN-USP.
pub const NEFIN: &str = "nefin_usp";
/// Provider id of the French data library.
pub const FRENCH: &str = "french_library";
/// NEFIN factor file.
pub const NEFIN_URL: &str = "https://nefin.com.br/nefindata/risk-factors/nefin_factors.csv";
/// French library file base (`{base}/{FILE}_CSV.zip`).
pub const FRENCH_BASE: &str = "https://mba.tuck.dartmouth.edu/pages/faculty/ken.french/ftp";
/// NEFIN columns in display order (`MKT` = market excess return, `RF` = risk-free).
pub const NEFIN_FACTORS: [&str; 6] = ["MKT", "SMB", "HML", "WML", "IML", "RF"];

fn is_null(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_uppercase().as_str(),
        "" | "NA" | "NAN" | "NULL" | "-"
    )
}

fn nefin_num(v: &str) -> Option<f64> {
    if is_null(v) {
        return None;
    }
    let v = v.trim().trim_matches('"');
    let v = if v.contains(',') && !v.contains('.') && v.matches(',').count() == 1 {
        v.replace(',', ".")
    } else {
        v.to_owned()
    };
    v.parse::<f64>().ok().filter(|x| x.is_finite())
}

fn nefin_date(v: &str) -> Option<Date> {
    let v = v.trim().trim_matches('"');
    if v.contains('/') {
        let mut p = v.split('/');
        let (d, m, y) = (p.next()?, p.next()?, p.next()?);
        Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).ok()
    } else {
        v.get(..10)?.parse::<Date>().ok()
    }
}

/// Parses the NEFIN factor file.
///
/// # Errors
/// [`ProviderError::Parse`] on a missing column or a file in percent units.
pub fn parse_nefin(body: &[u8]) -> Result<FactorTable, ProviderError> {
    let text = String::from_utf8_lossy(body);
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header = lines
        .next()
        .ok_or_else(|| ProviderError::parse(NEFIN, "empty file"))?;
    let delim = if header.matches(';').count() > header.matches(',').count() {
        ';'
    } else {
        ','
    };
    let cols: Vec<String> = header
        .split(delim)
        .map(|c| c.trim().trim_matches('"').to_ascii_lowercase())
        .collect();
    let find = |name: &str| cols.iter().position(|c| c == name);
    let date_col = find("date").ok_or_else(|| ProviderError::parse(NEFIN, "no date column"))?;
    let idx: Vec<Option<usize>> = ["rm_minus_rf", "smb", "hml", "wml", "iml", "risk_free"]
        .iter()
        .map(|c| find(c))
        .collect();
    if idx[0].is_none() || idx[5].is_none() {
        return Err(ProviderError::parse(NEFIN, "missing factor columns"));
    }
    let mut rows: Vec<(Date, Vec<Option<f64>>)> = Vec::new();
    for line in lines {
        let cells: Vec<&str> = line.split(delim).collect();
        let Some(d) = cells.get(date_col).and_then(|c| nefin_date(c)) else {
            continue;
        };
        let vals = idx
            .iter()
            .map(|i| i.and_then(|i| cells.get(i)).and_then(|c| nefin_num(c)))
            .collect();
        rows.push((d, vals));
    }
    rows.sort_by_key(|r| r.0);
    // A repeated date keeps its last row.
    let mut out: Vec<(Date, Vec<Option<f64>>)> = Vec::with_capacity(rows.len());
    for r in rows {
        match out.last_mut() {
            Some(l) if l.0 == r.0 => *l = r,
            _ => out.push(r),
        }
    }
    let mut rf: Vec<f64> = out.iter().filter_map(|r| r.1[5]).map(f64::abs).collect();
    rf.sort_by(f64::total_cmp);
    if rf.get(rf.len() / 2).is_some_and(|m| *m > 0.005) {
        return Err(ProviderError::parse(
            NEFIN,
            "values look like percent, not fractions",
        ));
    }
    if out.is_empty() {
        return Err(ProviderError::parse(NEFIN, "no rows"));
    }
    Ok(FactorTable {
        names: NEFIN_FACTORS.iter().map(|s| (*s).to_owned()).collect(),
        rows: out,
    })
}

/// A French library region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Us,
    Developed,
    Emerging,
}

/// A French library model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    F3,
    F5,
    Mom,
}

impl Model {
    /// Expected columns (in display order).
    #[must_use]
    pub fn columns(self) -> &'static [&'static str] {
        match self {
            Self::F3 => &["MKT", "SMB", "HML", "RF"],
            Self::F5 => &["MKT", "SMB", "HML", "RMW", "CMA", "RF"],
            Self::Mom => &["MOM"],
        }
    }
}

/// The library file of `(region, daily, model)`, or `None` when it is not published
/// (Developed is daily only, Emerging monthly 5F / MOM only).
#[must_use]
pub fn french_file(region: Region, daily: bool, model: Model) -> Option<&'static str> {
    Some(match (region, daily, model) {
        (Region::Us, true, Model::F3) => "F-F_Research_Data_Factors_daily",
        (Region::Us, false, Model::F3) => "F-F_Research_Data_Factors",
        (Region::Us, true, Model::F5) => "F-F_Research_Data_5_Factors_2x3_daily",
        (Region::Us, false, Model::F5) => "F-F_Research_Data_5_Factors_2x3",
        (Region::Us, true, Model::Mom) => "F-F_Momentum_Factor_daily",
        (Region::Us, false, Model::Mom) => "F-F_Momentum_Factor",
        (Region::Developed, true, Model::F3) => "Developed_3_Factors_Daily",
        (Region::Developed, true, Model::F5) => "Developed_5_Factors_Daily",
        (Region::Developed, true, Model::Mom) => "Developed_Mom_Factor_Daily",
        (Region::Emerging, false, Model::F5) => "Emerging_5_Factors",
        (Region::Emerging, false, Model::Mom) => "Emerging_MOM_Factor",
        _ => return None,
    })
}

fn alias(c: &str) -> String {
    let c = c.trim().trim_matches('"').to_ascii_uppercase();
    match c.as_str() {
        "MKT-RF" | "RM-RF" => "MKT".to_owned(),
        "WML" => "MOM".to_owned(),
        _ => c,
    }
}

/// Parses the CSV inside a French library zip (`daily`: `YYYYMMDD` rows, else `YYYYMM`
/// dated at the month end).
///
/// # Errors
/// [`ProviderError::Parse`] when the zip has not exactly one CSV or no header row.
pub fn parse_french(
    zip_bytes: &[u8],
    model: Model,
    daily: bool,
) -> Result<FactorTable, ProviderError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|_| ProviderError::parse(FRENCH, "not a zip"))?;
    let mut csvs: Vec<usize> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|_| ProviderError::parse(FRENCH, "unreadable zip entry"))?;
        let csv = entry.name().is_ok_and(|n| {
            AsRef::<str>::as_ref(&n)
                .to_ascii_lowercase()
                .ends_with(".csv")
        });
        if csv {
            csvs.push(i);
        }
    }
    if csvs.len() != 1 {
        return Err(ProviderError::parse(FRENCH, "expected one CSV in the zip"));
    }
    let mut raw = Vec::new();
    archive
        .by_index(csvs[0])
        .map_err(|_| ProviderError::parse(FRENCH, "unreadable zip entry"))?
        .take(64 * 1024 * 1024)
        .read_to_end(&mut raw)
        .map_err(|_| ProviderError::parse(FRENCH, "unreadable zip entry"))?;
    // Latin-1: every byte is its code point.
    let text: String = raw.iter().map(|&b| char::from(b)).collect();
    parse_french_csv(&text, model, daily)
}

/// Parses the CSV text of a French library file.
///
/// # Errors
/// [`ProviderError::Parse`] when no header row names every expected column.
pub fn parse_french_csv(
    text: &str,
    model: Model,
    daily: bool,
) -> Result<FactorTable, ProviderError> {
    let want = model.columns();
    let mut idx: Option<Vec<usize>> = None;
    let mut rows = Vec::new();
    let mut started = false;
    for line in text.lines() {
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        let Some(map) = &idx else {
            let names: Vec<String> = cells.iter().map(|c| alias(c)).collect();
            let pos: Option<Vec<usize>> = want
                .iter()
                .map(|w| names.iter().position(|n| n == w))
                .collect();
            idx = pos;
            continue;
        };
        let first = cells.first().copied().unwrap_or_default();
        let digits = first.bytes().all(|b| b.is_ascii_digit());
        let date = match (digits, first.len(), daily) {
            (true, 8, true) => Date::new(
                first[..4].parse().unwrap_or(0),
                first[4..6].parse().unwrap_or(0),
                first[6..8].parse().unwrap_or(0),
            )
            .ok(),
            (true, 6, false) => Date::new(
                first[..4].parse().unwrap_or(0),
                first[4..6].parse().unwrap_or(0),
                1,
            )
            .ok()
            .map(|d| d.last_of_month()),
            _ => None,
        };
        let Some(date) = date else {
            if started {
                break;
            }
            continue;
        };
        started = true;
        let vals = map
            .iter()
            .map(|&i| {
                cells
                    .get(i)
                    .and_then(|c| c.parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v != -99.99 && *v != -999.0)
                    .map(|v| v / 100.0)
            })
            .collect();
        rows.push((date, vals));
    }
    if idx.is_none() {
        return Err(ProviderError::parse(
            FRENCH,
            "no header row with the expected columns",
        ));
    }
    if rows.is_empty() {
        return Err(ProviderError::parse(FRENCH, "no data rows"));
    }
    rows.sort_by_key(|r| r.0);
    Ok(FactorTable {
        names: want.iter().map(|s| (*s).to_owned()).collect(),
        rows,
    })
}

/// The client of both file sources.
#[derive(Debug, Clone)]
pub struct FactorFiles {
    gateway: Arc<HttpGateway>,
    nefin_url: String,
    french_base: String,
}

impl FactorFiles {
    /// Client over `gateway` ([`NEFIN_URL`] and [`FRENCH_BASE`] in production).
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, nefin_url: &str, french_base: &str) -> Self {
        Self {
            gateway,
            nefin_url: nefin_url.to_owned(),
            french_base: french_base.trim_end_matches('/').to_owned(),
        }
    }

    /// The NEFIN daily factors.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn nefin(&self) -> Result<FactorTable, ProviderError> {
        let req = GatewayRequest::new(NEFIN, &self.nefin_url)?.with_idempotent(true);
        parse_nefin(&self.gateway.get(&req).await?.body)
    }

    /// One French library file.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn french(
        &self,
        file: &str,
        model: Model,
        daily: bool,
    ) -> Result<FactorTable, ProviderError> {
        if !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(ProviderError::parse(FRENCH, "bad file name"));
        }
        let url = format!("{}/{file}_CSV.zip", self.french_base);
        let req = GatewayRequest::new(FRENCH, &url)?.with_idempotent(true);
        parse_french(&self.gateway.get(&req).await?.body, model, daily)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use std::io::Write;

    use super::*;

    #[test]
    fn nefin_parses_semicolons_bom_and_decimal_commas() {
        let body =
            "\u{feff}\"\";\"date\";\"rm_minus_rf\";\"smb\";\"hml\";\"wml\";\"iml\";\"risk_free\"\n\
            1;2026-03-05;0,01;-0,002;NA;0.003;0.0;0.0004\n\
            2;06/03/2026;-0.005;0.001;0.002;0.0;0.001;0.0004\n\
            3;2026-03-05;0.02;0.0;0.0;0.0;0.0;0.0004\n";
        let t = parse_nefin(body.as_bytes()).unwrap();
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.rows[0].0, Date::constant(2026, 3, 5));
        assert_eq!(
            t.rows[0].1[0],
            Some(0.02),
            "a repeated date keeps its last row"
        );
        assert_eq!(t.rows[1].1[2], Some(0.002));
        let pct = "date,rm_minus_rf,smb,hml,wml,iml,risk_free\n2026-03-05,1,1,1,1,1,0.04\n";
        assert!(parse_nefin(pct.as_bytes()).is_err());
    }

    #[test]
    fn french_zip_parses_the_first_block_only() {
        let csv = "This file was created by CMPT_ME_BEME_RETS\r\n\r\n,Mkt-RF,SMB,HML,RF\r\n\
            202601,   1.20,  -0.50,   0.30,   0.40\r\n202602,  -2.00,-99.99,   0.10,   0.35\r\n\r\n\
            Annual Factors: January-December\r\n,Mkt-RF,SMB,HML,RF\r\n2025,  10.0, 1.0, 2.0, 4.0\r\n";
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file(
                "F-F_Research_Data_Factors.CSV",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            z.write_all(csv.as_bytes()).unwrap();
            z.finish().unwrap();
        }
        let t = parse_french(&buf.into_inner(), Model::F3, false).unwrap();
        assert_eq!(t.names, vec!["MKT", "SMB", "HML", "RF"]);
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.rows[0].0, Date::constant(2026, 1, 31));
        assert_eq!(t.rows[0].1[0], Some(0.012));
        assert_eq!(t.rows[1].1[1], None);
        assert!(french_file(Region::Developed, false, Model::F3).is_none());
        assert!(parse_french(b"nope", Model::F3, false).is_err());
    }
}
