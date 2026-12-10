//! B3 "Taxas de Mercado para Swaps" (`SWAP`, `GC` Brazil curves, `TERMP`; PersonalBB
//! `swaps.py`): the daily `TS<YYMMDD>` file of the Pesquisa por Pregão, keyless,
//! `https://www.b3.com.br/pesquisapregao/download?filelist=TS<YYMMDD>.ex_,`.
//!
//! The download is a ZIP holding a self-extracting archive; that archive is opened in
//! memory as a ZIP (never run, never written to disk) and only `TaxaSwap.txt` is read.
//! Fixed-width lines: session date `[11..19]`, curve code `[21..26]`, calendar days
//! `[41..46]`, business days `[46..51]`, sign `[51]`, rate × 10⁷ `[52..66]` (% p.a.,
//! 252 basis). Only the `PRE` (DI × pré) and `DIC` (DI × IPCA, real) curves are kept.
//! An empty outer ZIP is B3's answer for a session not published (or not traded).

use std::io::{Cursor, Read};
use std::sync::Arc;

use jiff::civil::Date;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id.
pub const B3_SWAP: &str = "b3_swap";
/// Download root.
pub const B3_SWAP_URL: &str = "https://www.b3.com.br/pesquisapregao/download";
/// Curves kept: `(code, label)`.
pub const SWAP_CURVES: [(&str, &str); 2] = [("PRE", "DI x pré"), ("DIC", "DI x IPCA")];

/// One session's curves: vertices `(calendar days, business days, rate %)` sorted by
/// calendar days.
#[derive(Debug, Clone, PartialEq)]
pub struct SwapSession {
    pub date: Date,
    pub pre: Vec<(i32, i32, f64)>,
    pub real: Vec<(i32, i32, f64)>,
}

fn bad(reason: &str) -> ProviderError {
    ProviderError::parse(B3_SWAP, reason.to_owned())
}

/// Parses `TaxaSwap.txt` (Latin-1); `None` without a `PRE` vertex.
#[must_use]
pub fn parse_taxaswap(text: &str) -> Option<SwapSession> {
    let mut date = None;
    let mut pre = Vec::new();
    let mut real = Vec::new();
    for line in text.lines() {
        let b = line.as_bytes();
        if b.len() < 66 {
            continue;
        }
        let field = |r: std::ops::Range<usize>| line.get(r).map(str::trim);
        let code = field(21..26);
        let target = match code {
            Some("PRE") => &mut pre,
            Some("DIC") => &mut real,
            _ => continue,
        };
        let (Some(dc), Some(du), Some(raw)) = (
            field(41..46).and_then(|s| s.parse::<i32>().ok()),
            field(46..51).and_then(|s| s.parse::<i32>().ok()),
            field(52..66).and_then(|s| s.parse::<i64>().ok()),
        ) else {
            continue;
        };
        #[allow(clippy::cast_precision_loss)]
        let mut rate = raw as f64 / 1e7;
        if b[51] == b'-' {
            rate = -rate;
        }
        if date.is_none() {
            date = field(11..19).and_then(|s| {
                let y = s.get(..4)?.parse().ok()?;
                let m = s.get(4..6)?.parse().ok()?;
                let d = s.get(6..8)?.parse().ok()?;
                Date::new(y, m, d).ok()
            });
        }
        target.push((dc, du, rate));
    }
    pre.sort_by_key(|p| p.0);
    real.sort_by_key(|p| p.0);
    (!pre.is_empty()).then_some(SwapSession {
        date: date?,
        pre,
        real,
    })
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}

/// Outer ZIP → inner archive (opened as a ZIP, or read as text) → `TaxaSwap.txt`;
/// `Ok(None)` for an empty outer ZIP.
///
/// # Errors
/// [`ProviderError::Parse`] for an unreadable archive.
pub fn unzip_taxaswap(blob: &[u8]) -> Result<Option<String>, ProviderError> {
    let mut outer =
        zip::ZipArchive::new(Cursor::new(blob)).map_err(|_| bad("outer file is not a zip"))?;
    if outer.is_empty() {
        return Ok(None);
    }
    let mut inner = Vec::new();
    outer
        .by_index(0)
        .map_err(|_| bad("outer member"))?
        .read_to_end(&mut inner)
        .map_err(|_| bad("outer member read"))?;
    let Ok(mut z) = zip::ZipArchive::new(Cursor::new(inner.as_slice())) else {
        return Ok(Some(latin1(&inner)));
    };
    for i in 0..z.len() {
        let mut entry = z.by_index(i).map_err(|_| bad("inner member"))?;
        let is_txt = entry
            .name()
            .is_ok_and(|n| n.to_ascii_lowercase().ends_with(".txt"));
        if is_txt {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|_| bad("inner member read"))?;
            return Ok(Some(latin1(&buf)));
        }
    }
    Ok(None)
}

/// The keyless B3 swap-file client.
#[derive(Debug, Clone)]
pub struct B3Swap {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl B3Swap {
    /// Client over `gateway`; `base` is [`B3_SWAP_URL`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// The curves of session `d`, or `None` when B3 has no file for it.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn session(&self, d: Date) -> Result<Option<SwapSession>, ProviderError> {
        let url = format!(
            "{}?filelist=TS{:02}{:02}{:02}.ex_,",
            self.base,
            d.year() % 100,
            d.month(),
            d.day()
        );
        let req = GatewayRequest::new(B3_SWAP, &url)?.with_idempotent(true);
        let body = self.gateway.get(&req).await?.body;
        let Some(text) = unzip_taxaswap(&body)? else {
            return Ok(None);
        };
        Ok(parse_taxaswap(&text).filter(|s| s.date == d))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn line(code: &str, dc: i32, du: i32, rate: f64) -> String {
        let sign = if rate < 0.0 { '-' } else { '+' };
        #[allow(clippy::cast_possible_truncation)]
        let raw = (rate.abs() * 1e7).round() as i64;
        format!(
            "0000010010120261209T1{code:<5}{:<15}{dc:05}{du:05}{sign}{raw:014}F00001",
            "X"
        )
    }

    #[test]
    fn fixed_width_lines_become_sorted_vertices() {
        let text = [
            line("PRE", 60, 42, 14.2),
            line("PRE", 30, 21, 14.0),
            line("DIC", 30, 21, -0.6),
            line("LFT", 30, 21, 0.06),
            "short".to_owned(),
        ]
        .join("\n");
        let s = parse_taxaswap(&text).unwrap();
        assert_eq!(s.date, "2026-12-09".parse::<Date>().unwrap());
        assert_eq!(s.pre, vec![(30, 21, 14.0), (60, 42, 14.2)]);
        assert_eq!(s.real, vec![(30, 21, -0.6)]);
        assert!(parse_taxaswap(&line("LFT", 30, 21, 1.0)).is_none());
    }
}
