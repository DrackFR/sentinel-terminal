//! Streaming ZIP + Windows-1252/ISO-8859-1 semicolon CSV parser for CVM Dados Abertos.
//!
//! Peak memory is strictly bounded (`< 32 MB` even on 100,000+ rows):
//! - ZIP entries are decompressed on the fly via [`zip::ZipArchive`] into a 64 KiB `BufReader`.
//! - Each line is read into a single reusable `raw_line: Vec<u8>` buffer and decoded once
//!   from Windows-1252 / ISO-8859-1 into a single reusable `utf8_line: String` buffer via
//!   [`encoding_rs::WINDOWS_1252`] (zero full-archive string buffering).
//! - Unquoted rows split zero-copy on `;`; RFC-4180 quoted rows (embedded `;`, `""`, or
//!   multiline quotes) are unquoted cleanly into a reusable scratch buffer.
//! - Single-slot validation caches for `Cnpj`, `CvmCode`, `Date`, and `Timestamp` avoid
//!   re-validating repeated issuer/date fields across adjacent rows while still validating every
//!   distinct value strictly.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor, Read};

use encoding_rs::{CoderResult, WINDOWS_1252};
use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{Cnpj, CvmCode};

use super::types::{
    hex_encode, sha256_bytes, CurrencyScale, CvmDataset, CvmFilingMetaArchive, CvmFilingMetaRef,
    CvmIpeArchive, CvmIpeDocumentRef, CvmIpeFilter, CvmParseStats, CvmStatementArchive,
    CvmStatementFilter, CvmStatementRowRef, FiscalOrder, PROVIDER,
};
use crate::error::ProviderError;
use crate::global::time::{date_known_at_in_tz, sao_paulo_tz, wall_clock_in_tz};

pub(super) const IO_BUF_BYTES: usize = 64 * 1024;
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// Cross-file filing receipt date lookup (`(cnpj_14, dt_refer, version) -> known_at`),
/// populated from a ZIP's root metadata index CSV only when statement CSVs omit `DT_RECEB`.
pub type MetaReceiptIndex = HashMap<(String, Date, u32), Timestamp>;

pub(super) fn parse_err(reason: impl Into<String>) -> ProviderError {
    ProviderError::parse(PROVIDER, reason)
}

#[inline]
fn trim_ascii(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if last.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

/// Decodes a Windows-1252 / ISO-8859-1 byte slice into `dst` (which is cleared first).
#[inline]
fn decode_win1252_into(src: &[u8], dst: &mut String) {
    dst.clear();
    if src.is_empty() {
        return;
    }
    if src.is_ascii() {
        if let Ok(s) = std::str::from_utf8(src) {
            dst.push_str(s);
            return;
        }
    }
    let mut decoder = WINDOWS_1252.new_decoder_without_bom_handling();
    let reserve = decoder
        .max_utf8_buffer_length(src.len())
        .unwrap_or_else(|| src.len().saturating_mul(3));
    dst.reserve(reserve);
    let mut offset = 0usize;
    loop {
        let (res, read, _) = decoder.decode_to_string(&src[offset..], dst, true);
        offset += read;
        match res {
            CoderResult::InputEmpty => break,
            CoderResult::OutputFull => {
                let extra = src.len().saturating_sub(offset).saturating_mul(3).max(16);
                dst.reserve(extra);
            }
        }
    }
}

/// Hard ceiling on a single logical CSV row in bytes (1 MiB) so malformed/unbalanced
/// quotes cannot grow the streaming line buffer unboundedly.
const MAX_CSV_LINE_BYTES: usize = 1024 * 1024;
/// Hard ceiling on total decompressed bytes read from a single CSV stream (256 MiB)
/// to bound memory and defend against zip-bomb archives.
const MAX_CSV_DECOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;

/// Zero-allocation streaming semicolon CSV reader with whole-line Windows-1252 decoding
/// and full RFC-4180 quote handling.
pub(super) struct StreamingSemicolonReader<R: Read> {
    reader: BufReader<R>,
    raw_line: Vec<u8>,
    utf8_line: String,
    unquoted_buf: String,
    fields: Vec<(usize, usize)>,
    use_unquoted: bool,
    is_first_row: bool,
    bytes_read: u64,
}

impl<R: Read> StreamingSemicolonReader<R> {
    pub(super) fn new(reader: R, buf_capacity: usize) -> Self {
        Self {
            reader: BufReader::with_capacity(buf_capacity, reader),
            raw_line: Vec::with_capacity(512),
            utf8_line: String::with_capacity(1024),
            unquoted_buf: String::with_capacity(512),
            fields: Vec::with_capacity(24),
            use_unquoted: false,
            is_first_row: true,
            bytes_read: 0,
        }
    }

    fn read_bounded_line(&mut self) -> Result<usize, ProviderError> {
        let mut total = 0usize;
        loop {
            let buf = self
                .reader
                .fill_buf()
                .map_err(|e| parse_err(format!("csv read error: {e}")))?;
            if buf.is_empty() {
                return Ok(total);
            }
            let (take, found_nl) = match buf.iter().position(|&b| b == b'\n') {
                Some(idx) => (idx + 1, true),
                None => (buf.len(), false),
            };
            if self.raw_line.len().saturating_add(take) > MAX_CSV_LINE_BYTES {
                return Err(parse_err(format!(
                    "csv line exceeds {MAX_CSV_LINE_BYTES}-byte limit"
                )));
            }
            self.bytes_read = self.bytes_read.saturating_add(take as u64);
            if self.bytes_read > MAX_CSV_DECOMPRESSED_BYTES {
                return Err(parse_err(format!(
                    "csv stream exceeds {MAX_CSV_DECOMPRESSED_BYTES}-byte decompressed limit"
                )));
            }
            self.raw_line.extend_from_slice(&buf[..take]);
            self.reader.consume(take);
            total += take;
            if found_nl {
                return Ok(total);
            }
        }
    }

    /// Reads the next non-empty logical CSV row. Returns `Ok(false)` at EOF.
    pub(super) fn next_row(&mut self) -> Result<bool, ProviderError> {
        loop {
            self.raw_line.clear();
            let n = self.read_bounded_line()?;
            if n == 0 {
                return Ok(false);
            }

            // Strip optional UTF-8 BOM on the very first line.
            if self.is_first_row {
                self.is_first_row = false;
                if self.raw_line.starts_with(UTF8_BOM) {
                    self.raw_line.drain(..UTF8_BOM.len());
                }
            }

            let has_quote = self.raw_line.contains(&b'"');
            if has_quote {
                // Handle RFC-4180 multiline quoted fields (odd number of `"` bytes).
                let mut quote_count = self.raw_line.iter().filter(|&&b| b == b'"').count();
                while quote_count % 2 == 1 {
                    let prev_len = self.raw_line.len();
                    let more = self.read_bounded_line()?;
                    if more == 0 {
                        break;
                    }
                    quote_count += self.raw_line[prev_len..]
                        .iter()
                        .filter(|&&b| b == b'"')
                        .count();
                }
            }

            // Trim trailing CR/LF.
            let mut end = self.raw_line.len();
            while end > 0 && matches!(self.raw_line[end - 1], b'\n' | b'\r') {
                end -= 1;
            }
            if end == 0 {
                continue;
            }

            decode_win1252_into(&self.raw_line[..end], &mut self.utf8_line);
            self.fields.clear();

            if !has_quote {
                // Fast zero-copy semicolon scan over the decoded UTF-8 line.
                self.use_unquoted = false;
                let bytes = self.utf8_line.as_bytes();
                let mut start = 0usize;
                for (i, &b) in bytes.iter().enumerate() {
                    if b == b';' {
                        self.fields.push((start, i));
                        start = i + 1;
                    }
                }
                self.fields.push((start, bytes.len()));
            } else {
                // RFC-4180 semicolon + double-quote parser.
                self.use_unquoted = true;
                self.unquoted_buf.clear();
                let src = self.utf8_line.as_str();
                let bytes = src.as_bytes();
                let mut i = 0usize;
                let len = bytes.len();
                loop {
                    let field_start = self.unquoted_buf.len();
                    if i < len && bytes[i] == b'"' {
                        i += 1;
                        let mut seg_start = i;
                        while i < len {
                            if bytes[i] == b'"' {
                                self.unquoted_buf.push_str(&src[seg_start..i]);
                                if i + 1 < len && bytes[i + 1] == b'"' {
                                    self.unquoted_buf.push('"');
                                    i += 2;
                                    seg_start = i;
                                } else {
                                    i += 1;
                                    seg_start = i;
                                    break;
                                }
                            } else {
                                i += 1;
                            }
                        }
                        // Consume any trailing chars until delimiter.
                        while i < len && bytes[i] != b';' {
                            i += 1;
                        }
                        if seg_start < i {
                            self.unquoted_buf.push_str(&src[seg_start..i]);
                        }
                    } else {
                        let seg_start = i;
                        while i < len && bytes[i] != b';' {
                            i += 1;
                        }
                        self.unquoted_buf.push_str(&src[seg_start..i]);
                    }
                    self.fields.push((field_start, self.unquoted_buf.len()));
                    if i < len && bytes[i] == b';' {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }

            if self.fields.len() == 1 && self.field(0).is_empty() {
                continue;
            }
            return Ok(true);
        }
    }

    #[inline]
    fn field_count(&self) -> usize {
        self.fields.len()
    }

    #[inline]
    pub(super) fn field(&self, idx: usize) -> &str {
        let Some(&(s, e)) = self.fields.get(idx) else {
            return "";
        };
        let slice = if self.use_unquoted {
            &self.unquoted_buf[s..e]
        } else {
            &self.utf8_line[s..e]
        };
        slice.trim()
    }

    #[inline]
    fn opt_field(&self, idx: Option<usize>) -> &str {
        idx.map_or("", |i| self.field(i))
    }

    pub(super) fn header_names_upper(&self) -> Vec<String> {
        (0..self.field_count())
            .map(|i| self.field(i).to_ascii_uppercase())
            .collect()
    }
}

/// Single-slot cache for validated canonical [`Cnpj`] (avoids repeated mod-11 checks across
/// consecutive rows of the same issuer while strictly validating every distinct value).
pub(super) struct CnpjCache {
    raw: [u8; 20],
    len: usize,
    parsed: Option<Cnpj>,
}

impl CnpjCache {
    pub(super) fn new() -> Self {
        Self {
            raw: [0u8; 20],
            len: 0,
            parsed: None,
        }
    }

    #[inline]
    pub(super) fn parse_cached(&mut self, field: &str) -> Result<&Cnpj, ProviderError> {
        let bytes = field.as_bytes();
        if bytes.is_empty() {
            return Err(parse_err("missing CNPJ_CIA"));
        }
        if self.parsed.is_some() && self.len == bytes.len() && &self.raw[..self.len] == bytes {
            if let Some(ref cnpj) = self.parsed {
                return Ok(cnpj);
            }
        }
        let cnpj =
            Cnpj::parse(field).map_err(|e| parse_err(format!("invalid CNPJ `{field}`: {e}")))?;
        if bytes.len() <= self.raw.len() {
            self.raw[..bytes.len()].copy_from_slice(bytes);
            self.len = bytes.len();
        } else {
            self.len = 0;
        }
        self.parsed = Some(cnpj);
        self.parsed
            .as_ref()
            .ok_or_else(|| parse_err("internal CNPJ cache error"))
    }
}

/// Single-slot cache for validated canonical [`CvmCode`].
struct CvmCodeCache {
    raw: [u8; 8],
    len: usize,
    parsed: Option<CvmCode>,
}

impl CvmCodeCache {
    fn new() -> Self {
        Self {
            raw: [0u8; 8],
            len: 0,
            parsed: None,
        }
    }

    #[inline]
    fn parse_cached(&mut self, field: &str) -> Result<&CvmCode, ProviderError> {
        let bytes = field.as_bytes();
        if bytes.is_empty() {
            return Err(parse_err("missing CD_CVM"));
        }
        if self.parsed.is_some() && self.len == bytes.len() && &self.raw[..self.len] == bytes {
            if let Some(ref code) = self.parsed {
                return Ok(code);
            }
        }
        let code = CvmCode::parse(field)
            .map_err(|e| parse_err(format!("invalid CD_CVM `{field}`: {e}")))?;
        if bytes.len() <= self.raw.len() {
            self.raw[..bytes.len()].copy_from_slice(bytes);
            self.len = bytes.len();
        } else {
            self.len = 0;
        }
        self.parsed = Some(code);
        self.parsed
            .as_ref()
            .ok_or_else(|| parse_err("internal CD_CVM cache error"))
    }
}

/// Single-slot cache for [`Date`] values.
struct DateCache {
    raw: [u8; 16],
    len: usize,
    parsed: Option<Date>,
}

impl DateCache {
    fn new() -> Self {
        Self {
            raw: [0u8; 16],
            len: 0,
            parsed: None,
        }
    }

    #[inline]
    fn parse_cached(&mut self, field: &str) -> Result<Date, ProviderError> {
        let bytes = field.as_bytes();
        if let Some(d) = self.parsed {
            if self.len == bytes.len() && &self.raw[..self.len] == bytes {
                return Ok(d);
            }
        }
        let d = parse_cvm_date(bytes)?;
        if bytes.len() <= self.raw.len() {
            self.raw[..bytes.len()].copy_from_slice(bytes);
            self.len = bytes.len();
            self.parsed = Some(d);
        }
        Ok(d)
    }
}

/// Single-slot cache for [`Timestamp`] values (`DT_RECEB` / `DT_ENTREGA`).
struct TimestampCache {
    raw: [u8; 32],
    len: usize,
    parsed: Option<Timestamp>,
}

impl TimestampCache {
    fn new() -> Self {
        Self {
            raw: [0u8; 32],
            len: 0,
            parsed: None,
        }
    }

    #[inline]
    fn parse_cached(&mut self, field: &str) -> Result<Timestamp, ProviderError> {
        let bytes = field.as_bytes();
        if let Some(ts) = self.parsed {
            if self.len == bytes.len() && &self.raw[..self.len] == bytes {
                return Ok(ts);
            }
        }
        let ts = parse_cvm_timestamp(bytes)?;
        if bytes.len() <= self.raw.len() {
            self.raw[..bytes.len()].copy_from_slice(bytes);
            self.len = bytes.len();
            self.parsed = Some(ts);
        }
        Ok(ts)
    }
}

#[inline]
fn parse_digits_u16(b: &[u8]) -> Option<u16> {
    if b.is_empty() {
        return None;
    }
    let mut n = 0u16;
    for &c in b {
        let d = c.wrapping_sub(b'0');
        if d > 9 {
            return None;
        }
        n = n.checked_mul(10)?.checked_add(u16::from(d))?;
    }
    Some(n)
}

#[inline]
pub(super) fn parse_u32_ascii(s: &str) -> Result<u32, ProviderError> {
    let trimmed = s.trim().as_bytes();
    if trimmed.is_empty() {
        return Err(parse_err("empty integer field"));
    }
    let mut n = 0u32;
    for &c in trimmed {
        let d = c.wrapping_sub(b'0');
        if d > 9 {
            return Err(parse_err(format!("invalid integer `{s}`")));
        }
        n = n
            .checked_mul(10)
            .and_then(|v| v.checked_add(u32::from(d)))
            .ok_or_else(|| parse_err("integer overflow"))?;
    }
    Ok(n)
}

/// Parses a CVM date (`YYYY-MM-DD` or `DD/MM/YYYY`, or leading `YYYY-MM-DD` of a datetime).
pub fn parse_cvm_date(bytes: &[u8]) -> Result<Date, ProviderError> {
    let b = trim_ascii(bytes);
    let bad = || parse_err(format!("bad CVM date `{}`", String::from_utf8_lossy(b)));
    if b.len() >= 10 && b[4] == b'-' && b[7] == b'-' {
        let y = parse_digits_u16(&b[0..4]).ok_or_else(bad)? as i16;
        let m = parse_digits_u16(&b[5..7]).ok_or_else(bad)? as i8;
        let d = parse_digits_u16(&b[8..10]).ok_or_else(bad)? as i8;
        return Date::new(y, m, d).map_err(|_| bad());
    }
    if b.len() == 10 && b[2] == b'/' && b[5] == b'/' {
        let d = parse_digits_u16(&b[0..2]).ok_or_else(bad)? as i8;
        let m = parse_digits_u16(&b[3..5]).ok_or_else(bad)? as i8;
        let y = parse_digits_u16(&b[6..10]).ok_or_else(bad)? as i16;
        return Date::new(y, m, d).map_err(|_| bad());
    }
    Err(bad())
}

/// Parses a CVM receipt timestamp (`YYYY-MM-DD`, `DD/MM/YYYY`, `YYYY-MM-DD HH:MM:SS`,
/// or RFC 3339 `YYYY-MM-DDTHH:MM:SSZ`) into UTC [`Timestamp`] (AGENTS.md Rule D3 &
/// `SPEC-0010` Amendment A1):
///
/// - **Date-only (`YYYY-MM-DD` / `DD/MM/YYYY`):** maps to the start of `D + 1` in
///   `America/Sao_Paulo` (DST-aware, `.later()` on ambiguity), never midnight UTC.
/// - **Local wall-clock (`YYYY-MM-DD HH:MM:SS` or `YYYY-MM-DDTHH:MM:SS` without offset):**
///   interpreted in `America/Sao_Paulo` with `.later()` on ambiguity, never UTC.
/// - **Explicit RFC 3339 (`Z` or numeric offset):** parsed directly as UTC [`Timestamp`].
pub fn parse_cvm_timestamp(bytes: &[u8]) -> Result<Timestamp, ProviderError> {
    let b = trim_ascii(bytes);
    let bad = || {
        parse_err(format!(
            "bad CVM timestamp `{}`",
            String::from_utf8_lossy(b)
        ))
    };
    // Date-only (`YYYY-MM-DD` or `DD/MM/YYYY`) -> start of D + 1 in America/Sao_Paulo.
    if b.len() == 10 {
        let d = parse_cvm_date(b)?;
        let sp = sao_paulo_tz()?;
        return date_known_at_in_tz(d, sp);
    }
    // `YYYY-MM-DD HH:MM:SS` or `YYYY-MM-DDTHH:MM:SS` (America/Sao_Paulo local wall clock).
    if b.len() == 19
        && b[4] == b'-'
        && b[7] == b'-'
        && (b[10] == b' ' || b[10] == b'T')
        && b[13] == b':'
        && b[16] == b':'
    {
        let d = parse_cvm_date(&b[..10])?;
        let hh = parse_digits_u16(&b[11..13]).ok_or_else(bad)?;
        let mm = parse_digits_u16(&b[14..16]).ok_or_else(bad)?;
        let ss = parse_digits_u16(&b[17..19]).ok_or_else(bad)?;
        if hh > 23 || mm > 59 || ss > 59 {
            return Err(bad());
        }
        let sp = sao_paulo_tz()?;
        return wall_clock_in_tz(d.at(hh as i8, mm as i8, ss as i8, 0), sp);
    }
    let s = std::str::from_utf8(b).map_err(|_| bad())?;
    s.parse::<Timestamp>().map_err(|_| bad())
}

#[inline]
fn parse_cvm_f64(s: &str) -> Result<f64, ProviderError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(parse_err("empty VL_CONTA"));
    }
    let b = trimmed.as_bytes();
    // Exact fast path for decimal numbers with <= 15 significant digits and <= 10 fractional digits.
    if b.len() <= 18 {
        let mut idx = 0usize;
        let neg = if b[0] == b'-' {
            idx = 1;
            true
        } else if b[0] == b'+' {
            idx = 1;
            false
        } else {
            false
        };
        if idx < b.len() {
            let mut int_val: u64 = 0;
            let mut frac_digits: u32 = 0;
            let mut total_digits: u32 = 0;
            let mut seen_sep = false;
            let mut ok = true;
            for &c in &b[idx..] {
                let d = c.wrapping_sub(b'0');
                if d <= 9 {
                    total_digits += 1;
                    if total_digits > 15 {
                        ok = false;
                        break;
                    }
                    int_val = int_val * 10 + u64::from(d);
                    if seen_sep {
                        frac_digits += 1;
                    }
                } else if (c == b'.' || c == b',') && !seen_sep {
                    seen_sep = true;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok && total_digits > 0 && frac_digits <= 10 {
                const POW10: [f64; 11] = [1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10];
                let mut v = (int_val as f64) / POW10[frac_digits as usize];
                if neg {
                    v = -v;
                }
                return Ok(v);
            }
        }
    }

    let val = if let Ok(v) = trimmed.parse::<f64>() {
        v
    } else if b.len() <= 64 && b.contains(&b',') && !b.contains(&b'.') {
        let mut stack = [0u8; 64];
        for (dst, &src) in stack.iter_mut().zip(b.iter()) {
            *dst = if src == b',' { b'.' } else { src };
        }
        let normalized = std::str::from_utf8(&stack[..b.len()])
            .map_err(|_| parse_err(format!("invalid VL_CONTA `{trimmed}`")))?;
        normalized
            .parse::<f64>()
            .map_err(|_| parse_err(format!("invalid VL_CONTA `{trimmed}`")))?
    } else {
        return Err(parse_err(format!("invalid VL_CONTA `{trimmed}`")));
    };
    if !val.is_finite() {
        return Err(parse_err(format!("non-finite VL_CONTA `{trimmed}`")));
    }
    Ok(val)
}

#[inline]
pub(super) fn is_zip_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

#[inline]
pub(super) fn is_csv_entry_name(name: &str) -> bool {
    !name.ends_with('/') && name.to_ascii_lowercase().ends_with(".csv")
}

/// Column index layout for DFP/ITR financial statement CSVs.
#[derive(Debug, Clone, Copy)]
struct StatementColumns {
    cnpj: usize,
    cvm_code: usize,
    denom_cia: Option<usize>,
    dt_refer: usize,
    dt_ini_exerc: Option<usize>,
    dt_fim_exerc: Option<usize>,
    dt_receb: Option<usize>,
    dt_entrega: Option<usize>,
    versao: usize,
    grupo_dfp: Option<usize>,
    moeda: Option<usize>,
    escala_moeda: Option<usize>,
    ordem_exerc: Option<usize>,
    cd_conta: usize,
    ds_conta: Option<usize>,
    vl_conta: usize,
    st_conta_fixa: Option<usize>,
    coluna_df: Option<usize>,
}

impl StatementColumns {
    fn from_headers(headers: &[String]) -> Result<Self, ProviderError> {
        let mut cnpj = None;
        let mut cvm_code = None;
        let mut denom_cia = None;
        let mut dt_refer = None;
        let mut dt_ini_exerc = None;
        let mut dt_fim_exerc = None;
        let mut dt_receb = None;
        let mut dt_entrega = None;
        let mut versao = None;
        let mut grupo_dfp = None;
        let mut moeda = None;
        let mut escala_moeda = None;
        let mut ordem_exerc = None;
        let mut cd_conta = None;
        let mut ds_conta = None;
        let mut vl_conta = None;
        let mut st_conta_fixa = None;
        let mut coluna_df = None;

        for (i, name) in headers.iter().enumerate() {
            match name.as_str() {
                "CNPJ_CIA" | "CNPJ_COMPANHIA" => cnpj = Some(i),
                "CD_CVM" | "CODIGO_CVM" => cvm_code = Some(i),
                "DENOM_CIA" | "NOME_COMPANHIA" => denom_cia = Some(i),
                "DT_REFER" | "DATA_REFERENCIA" => dt_refer = Some(i),
                "DT_INI_EXERC" => dt_ini_exerc = Some(i),
                "DT_FIM_EXERC" => dt_fim_exerc = Some(i),
                "DT_RECEB" => dt_receb = Some(i),
                "DT_ENTREGA" | "DATA_ENTREGA" => dt_entrega = Some(i),
                "VERSAO" => versao = Some(i),
                "GRUPO_DFP" | "GRUPO_ITR" => grupo_dfp = Some(i),
                "MOEDA" => moeda = Some(i),
                "ESCALA_MOEDA" => escala_moeda = Some(i),
                "ORDEM_EXERC" => ordem_exerc = Some(i),
                "CD_CONTA" => cd_conta = Some(i),
                "DS_CONTA" => ds_conta = Some(i),
                "VL_CONTA" => vl_conta = Some(i),
                "ST_CONTA_FIXA" => st_conta_fixa = Some(i),
                "COLUNA_DF" => coluna_df = Some(i),
                _ => {}
            }
        }

        Ok(Self {
            cnpj: cnpj.ok_or_else(|| parse_err("statement CSV missing CNPJ_CIA column"))?,
            cvm_code: cvm_code.ok_or_else(|| parse_err("statement CSV missing CD_CVM column"))?,
            denom_cia,
            dt_refer: dt_refer.ok_or_else(|| parse_err("statement CSV missing DT_REFER column"))?,
            dt_ini_exerc,
            dt_fim_exerc,
            dt_receb,
            dt_entrega,
            versao: versao.ok_or_else(|| parse_err("statement CSV missing VERSAO column"))?,
            grupo_dfp,
            moeda,
            escala_moeda,
            ordem_exerc,
            cd_conta: cd_conta.ok_or_else(|| parse_err("statement CSV missing CD_CONTA column"))?,
            ds_conta,
            vl_conta: vl_conta.ok_or_else(|| parse_err("statement CSV missing VL_CONTA column"))?,
            st_conta_fixa,
            coluna_df,
        })
    }
}

/// Column index layout for IPE CSVs (supports both standard uppercase and official mixed-case headers).
#[derive(Debug, Clone, Copy)]
struct IpeColumns {
    cnpj: usize,
    cvm_code: usize,
    company_name: Option<usize>,
    dt_refer: usize,
    dt_receb: Option<usize>,
    dt_entrega: Option<usize>,
    versao: Option<usize>,
    categoria: Option<usize>,
    tipo: Option<usize>,
    especie: Option<usize>,
    assunto: Option<usize>,
    tipo_apresentacao: Option<usize>,
    protocolo: Option<usize>,
    link_doc: usize,
}

impl IpeColumns {
    fn from_headers(headers: &[String]) -> Result<Self, ProviderError> {
        let mut cnpj = None;
        let mut cvm_code = None;
        let mut company_name = None;
        let mut dt_refer = None;
        let mut dt_receb = None;
        let mut dt_entrega = None;
        let mut versao = None;
        let mut categoria = None;
        let mut tipo = None;
        let mut especie = None;
        let mut assunto = None;
        let mut tipo_apresentacao = None;
        let mut protocolo = None;
        let mut link_doc = None;

        for (i, name) in headers.iter().enumerate() {
            match name.as_str() {
                "CNPJ_CIA" | "CNPJ_COMPANHIA" => cnpj = Some(i),
                "CD_CVM" | "CODIGO_CVM" => cvm_code = Some(i),
                "DENOM_CIA" | "NOME_COMPANHIA" => company_name = Some(i),
                "DT_REFER" | "DATA_REFERENCIA" => dt_refer = Some(i),
                "DT_RECEB" => dt_receb = Some(i),
                "DT_ENTREGA" | "DATA_ENTREGA" => dt_entrega = Some(i),
                "VERSAO" => versao = Some(i),
                "CATEGORIA" => categoria = Some(i),
                "TIPO" => tipo = Some(i),
                "ESPECIE" => especie = Some(i),
                "ASSUNTO" => assunto = Some(i),
                "TIPO_APRESENTACAO" => tipo_apresentacao = Some(i),
                "PROTOCOLO_ENTREGA" => protocolo = Some(i),
                "LINK_DOC" | "LINK_DOWNLOAD" => link_doc = Some(i),
                _ => {}
            }
        }

        if dt_receb.is_none() && dt_entrega.is_none() {
            return Err(parse_err(
                "IPE CSV missing DT_RECEB / DT_ENTREGA / Data_Entrega column",
            ));
        }

        Ok(Self {
            cnpj: cnpj.ok_or_else(|| parse_err("IPE CSV missing CNPJ_CIA / CNPJ_Companhia"))?,
            cvm_code: cvm_code.ok_or_else(|| parse_err("IPE CSV missing CD_CVM / Codigo_CVM"))?,
            company_name,
            dt_refer: dt_refer
                .ok_or_else(|| parse_err("IPE CSV missing DT_REFER / Data_Referencia"))?,
            dt_receb,
            dt_entrega,
            versao,
            categoria,
            tipo,
            especie,
            assunto,
            tipo_apresentacao,
            protocolo,
            link_doc: link_doc
                .ok_or_else(|| parse_err("IPE CSV missing LINK_DOC / Link_Download"))?,
        })
    }
}

/// Column index layout for FRE / FCA / DFP-index / ITR-index metadata CSVs.
#[derive(Debug, Clone, Copy)]
struct FilingMetaColumns {
    cnpj: usize,
    cvm_code: usize,
    company_name: Option<usize>,
    dt_refer: usize,
    dt_receb: Option<usize>,
    dt_entrega: Option<usize>,
    versao: usize,
    categ_doc: Option<usize>,
    id_doc: Option<usize>,
    link_doc: Option<usize>,
}

impl FilingMetaColumns {
    fn from_headers(headers: &[String]) -> Result<Self, ProviderError> {
        let mut cnpj = None;
        let mut cvm_code = None;
        let mut company_name = None;
        let mut dt_refer = None;
        let mut dt_receb = None;
        let mut dt_entrega = None;
        let mut versao = None;
        let mut categ_doc = None;
        let mut id_doc = None;
        let mut link_doc = None;

        for (i, name) in headers.iter().enumerate() {
            match name.as_str() {
                "CNPJ_CIA" | "CNPJ_COMPANHIA" => cnpj = Some(i),
                "CD_CVM" | "CODIGO_CVM" => cvm_code = Some(i),
                "DENOM_CIA" | "NOME_COMPANHIA" => company_name = Some(i),
                "DT_REFER" | "DATA_REFERENCIA" => dt_refer = Some(i),
                "DT_RECEB" => dt_receb = Some(i),
                "DT_ENTREGA" | "DATA_ENTREGA" => dt_entrega = Some(i),
                "VERSAO" => versao = Some(i),
                "CATEG_DOC" | "CATEGORIA" => categ_doc = Some(i),
                "ID_DOC" => id_doc = Some(i),
                "LINK_DOC" | "LINK_DOWNLOAD" => link_doc = Some(i),
                _ => {}
            }
        }

        if dt_receb.is_none() && dt_entrega.is_none() {
            return Err(parse_err(
                "filing metadata CSV missing DT_RECEB / DT_ENTREGA column",
            ));
        }

        Ok(Self {
            cnpj: cnpj.ok_or_else(|| parse_err("filing metadata CSV missing CNPJ_CIA"))?,
            cvm_code: cvm_code.ok_or_else(|| parse_err("filing metadata CSV missing CD_CVM"))?,
            company_name,
            dt_refer: dt_refer.ok_or_else(|| parse_err("filing metadata CSV missing DT_REFER"))?,
            dt_receb,
            dt_entrega,
            versao: versao.ok_or_else(|| parse_err("filing metadata CSV missing VERSAO"))?,
            categ_doc,
            id_doc,
            link_doc,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZipCsvKind {
    Statement { has_inline_receipt: bool },
    MetaIndex,
    Other,
}

fn classify_csv_headers(headers: &[String]) -> ZipCsvKind {
    let mut has_cd_conta = false;
    let mut has_vl_conta = false;
    let mut has_dt_receb = false;
    let mut has_dt_entrega = false;
    let mut has_cnpj = false;

    for name in headers {
        match name.as_str() {
            "CD_CONTA" => has_cd_conta = true,
            "VL_CONTA" => has_vl_conta = true,
            "DT_RECEB" => has_dt_receb = true,
            "DT_ENTREGA" | "DATA_ENTREGA" => has_dt_entrega = true,
            "CNPJ_CIA" | "CNPJ_COMPANHIA" => has_cnpj = true,
            _ => {}
        }
    }

    if has_cd_conta && has_vl_conta {
        ZipCsvKind::Statement {
            has_inline_receipt: has_dt_receb || has_dt_entrega,
        }
    } else if has_cnpj && (has_dt_receb || has_dt_entrega) {
        ZipCsvKind::MetaIndex
    } else {
        ZipCsvKind::Other
    }
}

/// Streams a single DFP/ITR semicolon CSV from `reader`, invoking `on_row` for every row.
///
/// Uses a 64 KiB read buffer and single-line Windows-1252 decoding into reusable buffers
/// so peak RAM stays constant regardless of row count.
pub fn for_each_statement_row_csv<R: Read>(
    dataset: CvmDataset,
    reader: R,
    meta_lookup: Option<&MetaReceiptIndex>,
    mut on_row: impl FnMut(&CvmStatementRowRef<'_>) -> Result<(), ProviderError>,
) -> Result<CvmParseStats, ProviderError> {
    let mut csv = StreamingSemicolonReader::new(reader, IO_BUF_BYTES);
    if !csv.next_row()? {
        return Err(parse_err("empty statement CSV"));
    }
    let headers = csv.header_names_upper();
    let cols = StatementColumns::from_headers(&headers)?;

    let mut cnpj_cache = CnpjCache::new();
    let mut cvm_cache = CvmCodeCache::new();
    let mut dt_refer_cache = DateCache::new();
    let mut dt_fim_cache = DateCache::new();
    let mut dt_ini_cache = DateCache::new();
    let mut dt_entrega_cache = DateCache::new();
    let mut known_at_cache = TimestampCache::new();

    let mut stats = CvmParseStats {
        files_read: 1,
        ..CvmParseStats::default()
    };
    let mut line_no: u64 = 1;

    while csv.next_row()? {
        line_no += 1;
        stats.rows_seen += 1;

        let cnpj = cnpj_cache
            .parse_cached(csv.field(cols.cnpj))
            .map_err(|e| parse_err(format!("row {line_no}: {e}")))?;
        let cvm_code = cvm_cache
            .parse_cached(csv.field(cols.cvm_code))
            .map_err(|e| parse_err(format!("row {line_no}: {e}")))?;
        let reference_date = dt_refer_cache
            .parse_cached(csv.field(cols.dt_refer))
            .map_err(|e| parse_err(format!("row {line_no}: {e}")))?;

        let fim_str = csv.opt_field(cols.dt_fim_exerc);
        let observation_date = if fim_str.is_empty() {
            reference_date
        } else {
            dt_fim_cache
                .parse_cached(fim_str)
                .map_err(|e| parse_err(format!("row {line_no}: {e}")))?
        };

        let ini_str = csv.opt_field(cols.dt_ini_exerc);
        let period_start = if ini_str.is_empty() {
            None
        } else {
            Some(
                dt_ini_cache
                    .parse_cached(ini_str)
                    .map_err(|e| parse_err(format!("row {line_no}: {e}")))?,
            )
        };

        let entrega_str = csv.opt_field(cols.dt_entrega);
        let delivery_date = if entrega_str.is_empty() {
            None
        } else {
            Some(
                dt_entrega_cache
                    .parse_cached(entrega_str)
                    .map_err(|e| parse_err(format!("row {line_no}: {e}")))?,
            )
        };

        let version = parse_u32_ascii(csv.field(cols.versao))
            .map_err(|e| parse_err(format!("row {line_no} VERSAO: {e}")))?;

        let receb_str = csv.opt_field(cols.dt_receb);
        let known_at = if !receb_str.is_empty() {
            known_at_cache
                .parse_cached(receb_str)
                .map_err(|e| parse_err(format!("row {line_no} DT_RECEB: {e}")))?
        } else if !entrega_str.is_empty() {
            known_at_cache
                .parse_cached(entrega_str)
                .map_err(|e| parse_err(format!("row {line_no} DT_ENTREGA: {e}")))?
        } else if let Some(index) = meta_lookup {
            let key = (cnpj.as_str().to_owned(), reference_date, version);
            *index.get(&key).ok_or_else(|| {
                parse_err(format!(
                    "row {line_no}: missing DT_RECEB for CNPJ={} DT_REFER={} VERSAO={}",
                    cnpj, reference_date, version
                ))
            })?
        } else {
            return Err(parse_err(format!(
                "row {line_no}: missing DT_RECEB/DT_ENTREGA filing receipt date (Rule D3)"
            )));
        };

        let currency_scale = CurrencyScale::parse_cvm(csv.opt_field(cols.escala_moeda));
        let fiscal_order = FiscalOrder::parse_cvm(csv.opt_field(cols.ordem_exerc));
        let value = parse_cvm_f64(csv.field(cols.vl_conta))
            .map_err(|e| parse_err(format!("row {line_no}: {e}")))?;
        let scaled_value = value * currency_scale.multiplier();

        let fixed_account = match csv.opt_field(cols.st_conta_fixa) {
            "S" | "s" => Some(true),
            "N" | "n" => Some(false),
            _ => None,
        };

        let row = CvmStatementRowRef {
            dataset,
            cnpj,
            cvm_code,
            company_name: csv.opt_field(cols.denom_cia),
            reference_date,
            observation_date,
            period_start,
            known_at,
            delivery_date,
            version,
            statement_group: csv.opt_field(cols.grupo_dfp),
            currency: csv.opt_field(cols.moeda),
            currency_scale,
            fiscal_order,
            account_code: csv.field(cols.cd_conta),
            account_name: csv.opt_field(cols.ds_conta),
            value,
            scaled_value,
            fixed_account,
            equity_column: csv.opt_field(cols.coluna_df),
        };

        on_row(&row)?;
        stats.rows_emitted += 1;
    }

    Ok(stats)
}

/// Streams a DFP/ITR ZIP archive (or raw CSV bytes), returning the raw archive SHA-256 digest
/// and streaming statistics.
///
/// Automatically resolves `DT_RECEB` from a multi-file CVM ZIP's root metadata index CSV when
/// statement CSVs omit `DT_RECEB`.
pub fn for_each_statement_row_zip(
    dataset: CvmDataset,
    bytes: &[u8],
    mut on_row: impl FnMut(&CvmStatementRowRef<'_>) -> Result<(), ProviderError>,
) -> Result<([u8; 32], CvmParseStats), ProviderError> {
    let digest = sha256_bytes(bytes);

    if !is_zip_archive(bytes) {
        let stats = for_each_statement_row_csv(dataset, bytes, None, &mut on_row)?;
        return Ok((digest, stats));
    }

    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| parse_err(format!("invalid CVM zip archive: {e}")))?;

    let mut csv_indices: Vec<usize> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| parse_err(format!("bad zip entry {i}: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| parse_err(format!("bad zip entry name {i}: {e}")))?;
        if is_csv_entry_name(name.as_ref()) {
            csv_indices.push(i);
        }
    }

    if csv_indices.is_empty() {
        return Err(parse_err("CVM zip archive contains no CSV files"));
    }

    // Fast path: single CSV entry in the ZIP — stream directly with zero peek pass!
    if csv_indices.len() == 1 {
        let entry = archive
            .by_index(csv_indices[0])
            .map_err(|e| parse_err(format!("bad zip entry: {e}")))?;
        let stats = for_each_statement_row_csv(dataset, entry, None, &mut on_row)?;
        return Ok((digest, stats));
    }

    // Multi-file CVM ZIP: classify entries by peeking only their CSV header line.
    let mut statement_indices: Vec<usize> = Vec::new();
    let mut meta_indices: Vec<usize> = Vec::new();
    let mut needs_meta_lookup = false;

    for &idx in &csv_indices {
        let entry = archive
            .by_index(idx)
            .map_err(|e| parse_err(format!("bad zip entry {idx}: {e}")))?;
        let mut rdr = StreamingSemicolonReader::new(entry, 4 * 1024);
        if !rdr.next_row()? {
            continue;
        }
        let headers = rdr.header_names_upper();
        match classify_csv_headers(&headers) {
            ZipCsvKind::Statement { has_inline_receipt } => {
                statement_indices.push(idx);
                if !has_inline_receipt {
                    needs_meta_lookup = true;
                }
            }
            ZipCsvKind::MetaIndex => meta_indices.push(idx),
            ZipCsvKind::Other => {}
        }
    }

    if statement_indices.is_empty() {
        return Err(parse_err(
            "CVM zip archive contains no financial statement CSVs (CD_CONTA/VL_CONTA)",
        ));
    }

    let mut meta_index: Option<MetaReceiptIndex> = None;
    if needs_meta_lookup && !meta_indices.is_empty() {
        let mut map: MetaReceiptIndex = HashMap::new();
        for &idx in &meta_indices {
            let entry = archive
                .by_index(idx)
                .map_err(|e| parse_err(format!("bad zip metadata entry {idx}: {e}")))?;
            for_each_filing_meta_row_csv(dataset, entry, |meta| {
                map.insert(
                    (
                        meta.cnpj.as_str().to_owned(),
                        meta.observation_date,
                        meta.version,
                    ),
                    meta.known_at,
                );
                Ok(())
            })?;
        }
        meta_index = Some(map);
    }

    let mut total = CvmParseStats::default();
    for idx in statement_indices {
        let entry = archive
            .by_index(idx)
            .map_err(|e| parse_err(format!("bad zip statement entry {idx}: {e}")))?;
        let st = for_each_statement_row_csv(dataset, entry, meta_index.as_ref(), &mut on_row)?;
        total.files_read += st.files_read;
        total.rows_seen += st.rows_seen;
        total.rows_emitted += st.rows_emitted;
        total.rows_filtered_pit += st.rows_filtered_pit;
    }

    Ok((digest, total))
}

/// Parses a DFP/ITR ZIP (or raw CSV) into an owned [`CvmStatementArchive`], enforcing optional
/// PIT `as_of_date` filtering (`known_at <= as_of_date`) and attribute filters during streaming.
pub fn parse_statement_zip(
    dataset: CvmDataset,
    bytes: &[u8],
    filter: &CvmStatementFilter,
) -> Result<CvmStatementArchive, ProviderError> {
    let mut rows = Vec::new();
    let mut filtered_pit = 0u64;
    let digest = sha256_bytes(bytes);

    let (_, mut stats) = for_each_statement_row_zip(dataset, bytes, |row| {
        if let Some(as_of) = filter.as_of_date {
            if row.known_at > as_of {
                filtered_pit += 1;
                return Ok(());
            }
        }
        if filter.matches_attributes(row) {
            rows.push(row.to_owned_row(digest)?);
        }
        Ok(())
    })?;

    stats.rows_emitted = rows.len() as u64;
    stats.rows_filtered_pit = filtered_pit;

    Ok(CvmStatementArchive {
        dataset,
        archive_sha256: digest,
        archive_sha256_hex: hex_encode(&digest),
        rows,
        stats,
    })
}

/// Streams a single IPE semicolon CSV from `reader`, invoking `on_row` for every row.
pub fn for_each_ipe_row_csv<R: Read>(
    reader: R,
    mut on_row: impl FnMut(&CvmIpeDocumentRef<'_>) -> Result<(), ProviderError>,
) -> Result<CvmParseStats, ProviderError> {
    let mut csv = StreamingSemicolonReader::new(reader, IO_BUF_BYTES);
    if !csv.next_row()? {
        return Err(parse_err("empty IPE CSV"));
    }
    let headers = csv.header_names_upper();
    let cols = IpeColumns::from_headers(&headers)?;

    let mut cnpj_cache = CnpjCache::new();
    let mut cvm_cache = CvmCodeCache::new();
    let mut dt_refer_cache = DateCache::new();
    let mut dt_entrega_cache = DateCache::new();
    let mut known_at_cache = TimestampCache::new();

    let mut stats = CvmParseStats {
        files_read: 1,
        ..CvmParseStats::default()
    };
    let mut line_no: u64 = 1;

    while csv.next_row()? {
        line_no += 1;
        stats.rows_seen += 1;

        let cnpj = cnpj_cache
            .parse_cached(csv.field(cols.cnpj))
            .map_err(|e| parse_err(format!("IPE row {line_no}: {e}")))?;
        let cvm_code = cvm_cache
            .parse_cached(csv.field(cols.cvm_code))
            .map_err(|e| parse_err(format!("IPE row {line_no}: {e}")))?;
        let observation_date = dt_refer_cache
            .parse_cached(csv.field(cols.dt_refer))
            .map_err(|e| parse_err(format!("IPE row {line_no}: {e}")))?;

        let receb_str = csv.opt_field(cols.dt_receb);
        let entrega_str = csv.opt_field(cols.dt_entrega);

        let (known_at, delivery_date) = if !receb_str.is_empty() {
            let ts = known_at_cache
                .parse_cached(receb_str)
                .map_err(|e| parse_err(format!("IPE row {line_no} DT_RECEB: {e}")))?;
            let deliv = if !entrega_str.is_empty() {
                dt_entrega_cache
                    .parse_cached(entrega_str)
                    .map_err(|e| parse_err(format!("IPE row {line_no} DT_ENTREGA: {e}")))?
            } else {
                parse_cvm_date(receb_str.as_bytes())
                    .map_err(|e| parse_err(format!("IPE row {line_no} DT_RECEB date: {e}")))?
            };
            (ts, deliv)
        } else if !entrega_str.is_empty() {
            let ts = known_at_cache
                .parse_cached(entrega_str)
                .map_err(|e| parse_err(format!("IPE row {line_no} DT_ENTREGA: {e}")))?;
            let deliv = dt_entrega_cache
                .parse_cached(entrega_str)
                .map_err(|e| parse_err(format!("IPE row {line_no} DT_ENTREGA date: {e}")))?;
            (ts, deliv)
        } else {
            return Err(parse_err(format!(
                "IPE row {line_no}: missing DT_RECEB/DT_ENTREGA filing date (Rule D3)"
            )));
        };

        let ver_str = csv.opt_field(cols.versao);
        let version = if ver_str.is_empty() {
            1
        } else {
            parse_u32_ascii(ver_str)
                .map_err(|e| parse_err(format!("IPE row {line_no} VERSAO: {e}")))?
        };

        let doc = CvmIpeDocumentRef {
            cnpj,
            cvm_code,
            company_name: csv.opt_field(cols.company_name),
            observation_date,
            known_at,
            delivery_date,
            version,
            category: csv.opt_field(cols.categoria),
            doc_type: csv.opt_field(cols.tipo),
            species: csv.opt_field(cols.especie),
            subject: csv.opt_field(cols.assunto),
            presentation_type: csv.opt_field(cols.tipo_apresentacao),
            protocol: csv.opt_field(cols.protocolo),
            link_doc: csv.field(cols.link_doc),
        };

        on_row(&doc)?;
        stats.rows_emitted += 1;
    }

    Ok(stats)
}

/// Streams an IPE ZIP archive (or raw CSV bytes), returning the archive SHA-256 digest and stats.
pub fn for_each_ipe_row_zip(
    bytes: &[u8],
    mut on_row: impl FnMut(&CvmIpeDocumentRef<'_>) -> Result<(), ProviderError>,
) -> Result<([u8; 32], CvmParseStats), ProviderError> {
    let digest = sha256_bytes(bytes);

    if !is_zip_archive(bytes) {
        let stats = for_each_ipe_row_csv(bytes, &mut on_row)?;
        return Ok((digest, stats));
    }

    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| parse_err(format!("invalid CVM IPE zip archive: {e}")))?;

    let mut total = CvmParseStats::default();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| parse_err(format!("bad IPE zip entry {i}: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| parse_err(format!("bad IPE zip entry name {i}: {e}")))?;
        if !is_csv_entry_name(name.as_ref()) {
            continue;
        }
        let st = for_each_ipe_row_csv(entry, &mut on_row)?;
        total.files_read += st.files_read;
        total.rows_seen += st.rows_seen;
        total.rows_emitted += st.rows_emitted;
        total.rows_filtered_pit += st.rows_filtered_pit;
    }

    if total.files_read == 0 {
        return Err(parse_err("CVM IPE zip archive contains no CSV files"));
    }

    Ok((digest, total))
}

/// Parses an IPE ZIP (or raw CSV) into an owned [`CvmIpeArchive`], enforcing optional PIT filtering.
pub fn parse_ipe_zip(bytes: &[u8], filter: &CvmIpeFilter) -> Result<CvmIpeArchive, ProviderError> {
    let mut documents = Vec::new();
    let mut filtered_pit = 0u64;
    let digest = sha256_bytes(bytes);

    let (_, mut stats) = for_each_ipe_row_zip(bytes, |doc| {
        if let Some(as_of) = filter.as_of_date {
            if doc.known_at > as_of {
                filtered_pit += 1;
                return Ok(());
            }
        }
        if filter.matches_attributes(doc) {
            documents.push(doc.to_owned_doc(digest)?);
        }
        Ok(())
    })?;

    stats.rows_emitted = documents.len() as u64;
    stats.rows_filtered_pit = filtered_pit;

    Ok(CvmIpeArchive {
        archive_sha256: digest,
        archive_sha256_hex: hex_encode(&digest),
        documents,
        stats,
    })
}

/// Streams a single FRE/FCA/DFP-index/ITR-index metadata CSV from `reader`.
pub fn for_each_filing_meta_row_csv<R: Read>(
    dataset: CvmDataset,
    reader: R,
    mut on_row: impl FnMut(&CvmFilingMetaRef<'_>) -> Result<(), ProviderError>,
) -> Result<CvmParseStats, ProviderError> {
    let mut csv = StreamingSemicolonReader::new(reader, IO_BUF_BYTES);
    if !csv.next_row()? {
        return Err(parse_err("empty filing metadata CSV"));
    }
    let headers = csv.header_names_upper();
    let cols = FilingMetaColumns::from_headers(&headers)?;

    let mut cnpj_cache = CnpjCache::new();
    let mut cvm_cache = CvmCodeCache::new();
    let mut dt_refer_cache = DateCache::new();
    let mut known_at_cache = TimestampCache::new();

    let mut stats = CvmParseStats {
        files_read: 1,
        ..CvmParseStats::default()
    };
    let mut line_no: u64 = 1;

    while csv.next_row()? {
        line_no += 1;
        stats.rows_seen += 1;

        let cnpj = cnpj_cache
            .parse_cached(csv.field(cols.cnpj))
            .map_err(|e| parse_err(format!("meta row {line_no}: {e}")))?;
        let cvm_code = cvm_cache
            .parse_cached(csv.field(cols.cvm_code))
            .map_err(|e| parse_err(format!("meta row {line_no}: {e}")))?;
        let observation_date = dt_refer_cache
            .parse_cached(csv.field(cols.dt_refer))
            .map_err(|e| parse_err(format!("meta row {line_no}: {e}")))?;

        let receb_str = csv.opt_field(cols.dt_receb);
        let entrega_str = csv.opt_field(cols.dt_entrega);
        let known_at = if !receb_str.is_empty() {
            known_at_cache
                .parse_cached(receb_str)
                .map_err(|e| parse_err(format!("meta row {line_no} DT_RECEB: {e}")))?
        } else if !entrega_str.is_empty() {
            known_at_cache
                .parse_cached(entrega_str)
                .map_err(|e| parse_err(format!("meta row {line_no} DT_ENTREGA: {e}")))?
        } else {
            return Err(parse_err(format!(
                "meta row {line_no}: missing DT_RECEB/DT_ENTREGA filing date (Rule D3)"
            )));
        };

        let version = parse_u32_ascii(csv.field(cols.versao))
            .map_err(|e| parse_err(format!("meta row {line_no} VERSAO: {e}")))?;

        let meta = CvmFilingMetaRef {
            dataset,
            cnpj,
            cvm_code,
            company_name: csv.opt_field(cols.company_name),
            observation_date,
            known_at,
            version,
            category: csv.opt_field(cols.categ_doc),
            doc_id: csv.opt_field(cols.id_doc),
            link_doc: csv.opt_field(cols.link_doc),
        };

        on_row(&meta)?;
        stats.rows_emitted += 1;
    }

    Ok(stats)
}

/// Streams a FRE/FCA/index ZIP archive (or raw CSV bytes).
pub fn for_each_filing_meta_row_zip(
    dataset: CvmDataset,
    bytes: &[u8],
    mut on_row: impl FnMut(&CvmFilingMetaRef<'_>) -> Result<(), ProviderError>,
) -> Result<([u8; 32], CvmParseStats), ProviderError> {
    let digest = sha256_bytes(bytes);

    if !is_zip_archive(bytes) {
        let stats = for_each_filing_meta_row_csv(dataset, bytes, &mut on_row)?;
        return Ok((digest, stats));
    }

    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| parse_err(format!("invalid CVM metadata zip archive: {e}")))?;

    let mut total = CvmParseStats::default();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| parse_err(format!("bad metadata zip entry {i}: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| parse_err(format!("bad metadata zip entry name {i}: {e}")))?;
        if !is_csv_entry_name(name.as_ref()) {
            continue;
        }
        // In multi-file FRE/FCA ZIPs, only parse metadata index CSVs that have DT_RECEB/DT_ENTREGA.
        let mut rdr = StreamingSemicolonReader::new(entry, 4 * 1024);
        let is_meta = rdr.next_row()?
            && matches!(
                classify_csv_headers(&rdr.header_names_upper()),
                ZipCsvKind::MetaIndex
            );
        drop(rdr);
        if !is_meta {
            continue;
        }
        let entry = archive
            .by_index(i)
            .map_err(|e| parse_err(format!("bad metadata zip entry {i}: {e}")))?;
        let st = for_each_filing_meta_row_csv(dataset, entry, &mut on_row)?;
        total.files_read += st.files_read;
        total.rows_seen += st.rows_seen;
        total.rows_emitted += st.rows_emitted;
        total.rows_filtered_pit += st.rows_filtered_pit;
    }

    if total.files_read == 0 {
        return Err(parse_err(
            "CVM metadata zip archive contains no filing metadata CSVs",
        ));
    }

    Ok((digest, total))
}

/// Parses a FRE/FCA/index ZIP (or raw CSV) into an owned [`CvmFilingMetaArchive`], enforcing
/// optional PIT `as_of_date` filtering (`known_at <= as_of_date`).
pub fn parse_filing_meta_zip(
    dataset: CvmDataset,
    bytes: &[u8],
    as_of: Option<Timestamp>,
    start: Option<Date>,
    end: Option<Date>,
) -> Result<CvmFilingMetaArchive, ProviderError> {
    let mut filings = Vec::new();
    let mut filtered_pit = 0u64;
    let digest = sha256_bytes(bytes);

    let (_, mut stats) = for_each_filing_meta_row_zip(dataset, bytes, |meta| {
        if let Some(cutoff) = as_of {
            if meta.known_at > cutoff {
                filtered_pit += 1;
                return Ok(());
            }
        }
        if start.is_none_or(|s| meta.observation_date >= s)
            && end.is_none_or(|e| meta.observation_date <= e)
        {
            filings.push(meta.to_owned_meta(digest)?);
        }
        Ok(())
    })?;

    stats.rows_emitted = filings.len() as u64;
    stats.rows_filtered_pit = filtered_pit;

    Ok(CvmFilingMetaArchive {
        dataset,
        archive_sha256: digest,
        archive_sha256_hex: hex_encode(&digest),
        filings,
        stats,
    })
}
