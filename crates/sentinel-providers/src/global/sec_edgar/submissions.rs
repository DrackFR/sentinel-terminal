//! Submissions JSON (`/submissions/CIK{cik10}.json`) and filing-index parsing (pure,
//! offline).
//!
//! | EDGAR column | Canonical |
//! |---|---|
//! | `accessionNumber` | `accession_number` (and the archive folder, dashes removed) |
//! | `acceptanceDateTime` | `accepted_at`: wall-clock `America/New_York` (EDGAR appends `.000Z` to ET) converted to UTC |
//! | `filingDate` + `accepted_at` | `known_at = max(midnight_utc(filingDate), accepted_at)` when valid; start of `filingDate + 1` in `America/New_York` when absent or unparseable (Rule D3) |
//! | `reportDate` | `observation_date` (`None` when blank) |
//! | `primaryDocument` | `filing_url` = `<archives>/<cik>/<accn>/<doc>` |
//!
//! Every filing whose `known_at` is after the request's `as_of` cutoff is dropped
//! (Rule D3: no intraday look-ahead).

use std::borrow::Cow;
use std::collections::HashMap;

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::SecCik;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{ymd, PROVIDER};
use crate::error::ProviderError;
use crate::global::time::{date_known_at_in_tz, new_york_tz};
use crate::official::common::date_to_timestamp;

/// Item code of "Results of Operations and Financial Condition" (earnings) on Form 8-K.
pub const ITEM_RESULTS_OF_OPERATIONS: &str = "2.02";

/// One filing from the Submissions JSON, bitemporally stamped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecFilingRecord {
    /// Filer (10-digit zero-padded).
    pub cik: SecCik,
    /// `0000320193-24-000123`.
    pub accession_number: String,
    /// Form type (`10-K`, `10-Q`, `8-K`, `20-F`, `8-K/A`, ...).
    pub form: String,
    /// EDGAR filing date.
    pub filing_date: Date,
    /// Knowledge timestamp: `max(midnight_utc(filing_date), accepted_at)` when
    /// `acceptanceDateTime` is valid; start of `filing_date + 1` in `America/New_York`
    /// when absent or unparseable (Rule D3).
    pub known_at: Timestamp,
    /// Period of report (`reportDate`), if any.
    pub observation_date: Option<Date>,
    /// EDGAR acceptance instant, if reported.
    pub accepted_at: Option<Timestamp>,
    /// 8-K item codes (`["2.02", "9.01"]`).
    pub items: Vec<String>,
    /// Primary document file name.
    pub primary_document: String,
    /// Absolute URL of the primary document.
    pub filing_url: String,
    /// Absolute URL of the filing's folder (no trailing slash).
    pub folder_url: String,
    /// Whether the filing carries XBRL.
    pub is_xbrl: bool,
}

impl SecFilingRecord {
    /// Form 8-K (or 8-K/A) reporting Item 2.02, i.e. an earnings release whose press
    /// release is normally furnished as Exhibit 99.1.
    #[must_use]
    pub fn is_earnings_8k(&self) -> bool {
        matches!(self.form.as_str(), "8-K" | "8-K/A")
            && self.items.iter().any(|i| i == ITEM_RESULTS_OF_OPERATIONS)
    }

    /// `<folder>/index.json`: the directory listing of the filing.
    #[must_use]
    pub fn index_url(&self) -> String {
        format!("{}/index.json", self.folder_url)
    }
}

/// An older submissions page listed under `filings.files`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecSubmissionsFile {
    /// File name (`CIK0000320193-submissions-001.json`).
    pub name: String,
    /// Earliest filing date in the page.
    pub filing_from: Option<Date>,
    /// Latest filing date in the page.
    pub filing_to: Option<Date>,
}

/// Parsed Submissions JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecSubmissions {
    /// Normalized filer CIK.
    pub cik: SecCik,
    /// Conformed entity name.
    pub entity_name: String,
    /// Exchange tickers (vendor symbols; resolve to FIGIs at the boundary, Rule D1).
    pub tickers: Vec<String>,
    /// Filings with `known_at <= as_of`, newest first (EDGAR order).
    pub filings: Vec<SecFilingRecord>,
    /// Older pages whose first filing is not after the cutoff.
    pub history_files: Vec<SecSubmissionsFile>,
    /// Count of filings in this payload whose non-empty `acceptanceDateTime` could not
    /// be parsed and fell back to start of `filingDate + 1` in `America/New_York`.
    pub malformed_acceptance_count: u64,
    /// SHA-256 of the raw payload bytes (Rule D5 provenance).
    pub payload_sha256: [u8; 32],
}

impl SecSubmissions {
    /// Earnings-release 8-K candidates (Item 2.02).
    pub fn earnings_8ks(&self) -> impl Iterator<Item = &SecFilingRecord> {
        self.filings.iter().filter(|f| f.is_earnings_8k())
    }

    /// Map of `accession_number -> known_at` for joining with CompanyFacts (Rule D3).
    #[must_use]
    pub fn acceptance_map(&self) -> HashMap<String, Timestamp> {
        self.filings
            .iter()
            .map(|f| (f.accession_number.clone(), f.known_at))
            .collect()
    }
}

/// Form 8-K Exhibit 99.1 (earnings press release) with audit provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarningsReleaseExhibit {
    /// Filer.
    pub cik: SecCik,
    /// Accession of the parent 8-K.
    pub accession_number: String,
    /// Parent form (`8-K` / `8-K/A`).
    pub form: String,
    /// Knowledge timestamp of the parent filing.
    pub known_at: Timestamp,
    /// Period of report of the parent filing.
    pub observation_date: Option<Date>,
    /// Exhibit file name.
    pub document: String,
    /// Absolute exhibit URL.
    pub url: String,
    /// SHA-256 of the downloaded exhibit bytes (`None` until fetched).
    pub sha256: Option<[u8; 32]>,
}

/// SHA-256 of raw bytes.
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Lower-case hex of a digest.
#[must_use]
pub fn hex(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    out
}

/// CIK as a JSON number (CompanyFacts) or string (Submissions).
#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum CikField<'a> {
    Num(u64),
    #[serde(borrow)]
    Str(Cow<'a, str>),
}

impl CikField<'_> {
    pub(super) fn normalize(&self) -> Result<SecCik, ProviderError> {
        let raw = match self {
            Self::Num(n) => n.to_string(),
            Self::Str(s) => s.trim().to_owned(),
        };
        Ok(SecCik::parse(&raw)?)
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Columns<'a> {
    #[serde(borrow)]
    accession_number: Vec<Cow<'a, str>>,
    #[serde(borrow)]
    filing_date: Vec<Cow<'a, str>>,
    #[serde(borrow)]
    report_date: Vec<Cow<'a, str>>,
    #[serde(borrow)]
    acceptance_date_time: Vec<Cow<'a, str>>,
    #[serde(borrow)]
    form: Vec<Cow<'a, str>>,
    #[serde(borrow)]
    items: Vec<Cow<'a, str>>,
    #[serde(rename = "isXBRL")]
    is_xbrl: Vec<u8>,
    #[serde(borrow)]
    primary_document: Vec<Cow<'a, str>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileRef<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    #[serde(default, borrow)]
    filing_from: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    filing_to: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct Filings<'a> {
    #[serde(borrow)]
    recent: Columns<'a>,
    #[serde(default, borrow)]
    files: Vec<FileRef<'a>>,
}

#[derive(Deserialize)]
struct Submissions<'a> {
    #[serde(borrow)]
    cik: CikField<'a>,
    #[serde(default, borrow)]
    name: Cow<'a, str>,
    #[serde(default)]
    tickers: Vec<String>,
    #[serde(borrow)]
    filings: Filings<'a>,
}

fn opt_date(s: &str) -> Result<Option<Date>, ProviderError> {
    let s = s.trim();
    if s.is_empty() {
        Ok(None)
    } else {
        ymd(s).map(Some)
    }
}

/// Archive folder of an accession under `archives` (`<archives>/<cik int>/<accn no dashes>`).
pub(super) fn folder_url(
    archives: &str,
    cik: &SecCik,
    accession: &str,
) -> Result<String, ProviderError> {
    if accession.len() != 20
        || !accession.bytes().enumerate().all(|(i, b)| {
            if i == 10 || i == 13 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return Err(ProviderError::parse(
            PROVIDER,
            format!("bad accession number `{accession}`"),
        ));
    }
    let cik_int = cik.as_str().trim_start_matches('0');
    let compact: String = accession.chars().filter(|c| *c != '-').collect();
    Ok(format!(
        "{}/{cik_int}/{compact}",
        archives.trim_end_matches('/')
    ))
}

/// Safe single-segment document name (no traversal / query / fragment).
fn is_safe_document(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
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

/// Parses an SEC EDGAR `acceptanceDateTime` string into its true UTC [`Timestamp`].
///
/// EDGAR Submissions JSON formats `acceptanceDateTime` as `YYYY-MM-DDTHH:MM:SS.000Z`
/// where the wall-clock portion is `America/New_York` (Eastern Time) copied from the
/// filing header's `ACCEPTANCE-DATETIME` with a trailing `Z` appended. Stripping the
/// trailing `Z` and interpreting the civil wall-clock in `America/New_York` (taking the
/// conservative `.later()` instant on DST fall-back) prevents a 4–5 hour intraday
/// look-ahead bias. Explicit numeric offsets (e.g. `-04:00`) are parsed directly.
fn parse_edgar_acceptance_datetime(raw: &str, ny_tz: &TimeZone) -> Option<Timestamp> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(wall) = trimmed.strip_suffix('Z').or_else(|| trimmed.strip_suffix('z')) {
        let dt: DateTime = wall.parse().ok()?;
        return ny_tz
            .to_ambiguous_zoned_datetime(dt)
            .later()
            .ok()
            .map(|z| z.timestamp());
    }
    if let Ok(ts) = trimmed.parse::<Timestamp>() {
        return Some(ts);
    }
    let dt: DateTime = trimmed.parse().ok()?;
    ny_tz
        .to_ambiguous_zoned_datetime(dt)
        .later()
        .ok()
        .map(|z| z.timestamp())
}

fn rows(
    cols: &Columns<'_>,
    cik: &SecCik,
    as_of: Timestamp,
    archives: &str,
) -> Result<(Vec<SecFilingRecord>, u64), ProviderError> {
    let n = cols.accession_number.len();
    let required = [
        cols.filing_date.len(),
        cols.form.len(),
        cols.primary_document.len(),
    ];
    if required.iter().any(|&len| len != n) {
        return Err(ProviderError::parse(
            PROVIDER,
            "submissions columns have mismatched lengths",
        ));
    }
    let optional = [
        cols.report_date.len(),
        cols.acceptance_date_time.len(),
        cols.items.len(),
        cols.is_xbrl.len(),
    ];
    if optional.iter().any(|&len| len != 0 && len != n) {
        return Err(ProviderError::parse(
            PROVIDER,
            "submissions optional columns have mismatched lengths",
        ));
    }
    let col = |v: &[Cow<'_, str>], i: usize| v.get(i).map_or("", |s| s.as_ref()).to_owned();
    let ny_tz = new_york_tz()?;
    let mut out = Vec::with_capacity(n);
    let mut malformed_acceptance_count = 0_u64;
    for i in 0..n {
        let filing_date = ymd(cols.filing_date[i].trim())?;
        let accession_number = cols.accession_number[i].trim().to_owned();
        let raw_acc = cols
            .acceptance_date_time
            .get(i)
            .map_or("", |s| s.trim());
        // Rule D3 (no intraday look-ahead): when `acceptanceDateTime` is valid, `known_at`
        // is `max(midnight_utc(filingDate), accepted_at)`. When absent or unparseable,
        // `known_at` falls back conservatively to the start of `filingDate + 1` in
        // `America/New_York`, never midnight UTC of `filingDate`.
        let (accepted_at, known_at) = if raw_acc.is_empty() {
            (None, date_known_at_in_tz(filing_date, ny_tz)?)
        } else if let Some(acc) = parse_edgar_acceptance_datetime(raw_acc, ny_tz) {
            let filing_midnight = date_to_timestamp(filing_date)?;
            (Some(acc), filing_midnight.max(acc))
        } else {
            malformed_acceptance_count += 1;
            tracing::warn!(
                provider = PROVIDER,
                accn = %accession_number,
                "unparseable acceptanceDateTime; falling back to start of next America/New_York day"
            );
            (None, date_known_at_in_tz(filing_date, ny_tz)?)
        };
        if known_at > as_of {
            continue;
        }
        let primary_document = cols.primary_document[i].trim().to_owned();
        let folder_url = folder_url(archives, cik, &accession_number)?;
        let filing_url = if is_safe_document(&primary_document) {
            format!("{folder_url}/{primary_document}")
        } else {
            folder_url.clone()
        };
        let items = cols
            .items
            .get(i)
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        out.push(SecFilingRecord {
            cik: cik.clone(),
            accession_number,
            form: cols.form[i].trim().to_owned(),
            filing_date,
            known_at,
            observation_date: opt_date(&col(&cols.report_date, i))?,
            accepted_at,
            items,
            primary_document,
            filing_url,
            folder_url,
            is_xbrl: cols.is_xbrl.get(i).is_some_and(|&x| x != 0),
        });
    }
    Ok((out, malformed_acceptance_count))
}

/// Parses a Submissions JSON document (pure, offline).
///
/// The payload's CIK must match `expected` once both are zero-padded to 10 digits.
/// Filings with `known_at > as_of` are excluded; older history pages starting after
/// the cutoff are not listed.
pub fn parse_submissions(
    body: &[u8],
    expected: &SecCik,
    as_of: Timestamp,
    archives: &str,
) -> Result<SecSubmissions, ProviderError> {
    let doc: Submissions<'_> =
        sonic_rs::from_slice(body).map_err(|e| json_error("submissions json", &e))?;
    let cik = doc.cik.normalize()?;
    if &cik != expected {
        return Err(ProviderError::parse(
            PROVIDER,
            format!("submissions CIK {cik} does not match requested {expected}"),
        ));
    }
    let (filings, malformed_acceptance_count) = rows(&doc.filings.recent, &cik, as_of, archives)?;
    let mut history_files = Vec::with_capacity(doc.filings.files.len());
    for f in &doc.filings.files {
        let filing_from = f
            .filing_from
            .as_deref()
            .map(opt_date)
            .transpose()?
            .flatten();
        if let Some(from) = filing_from {
            if date_to_timestamp(from)? > as_of {
                continue;
            }
        }
        history_files.push(SecSubmissionsFile {
            name: f.name.trim().to_owned(),
            filing_from,
            filing_to: f.filing_to.as_deref().map(opt_date).transpose()?.flatten(),
        });
    }
    Ok(SecSubmissions {
        cik,
        entity_name: doc.name.into_owned(),
        tickers: doc.tickers,
        filings,
        history_files,
        malformed_acceptance_count,
        payload_sha256: sha256(body),
    })
}

/// Parses an older submissions page (`CIK##########-submissions-NNN.json`): the same
/// columnar arrays as `filings.recent`, at the top level.
pub fn parse_submissions_page(
    body: &[u8],
    cik: &SecCik,
    as_of: Timestamp,
    archives: &str,
) -> Result<Vec<SecFilingRecord>, ProviderError> {
    let cols: Columns<'_> =
        sonic_rs::from_slice(body).map_err(|e| json_error("submissions page json", &e))?;
    rows(&cols, cik, as_of, archives).map(|(filings, _)| filings)
}

#[derive(Deserialize)]
struct IndexItem<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
}

#[derive(Deserialize)]
struct IndexDirectory<'a> {
    #[serde(default, borrow)]
    item: Vec<IndexItem<'a>>,
}

#[derive(Deserialize)]
struct FilingIndex<'a> {
    #[serde(borrow)]
    directory: IndexDirectory<'a>,
}

/// Ranks a filing-folder document name for Form 8-K Item 2.02 earnings-release
/// exhibit fallback:
///
/// - `Some(1)`: `EX-99.01` / `EX-99.1` (highest priority)
/// - `Some(2)`: bare `EX-99` (e.g. `ex99.htm`, `exhibit99.htm`)
/// - `Some(3)`: other `EX-99.x` (e.g. `ex99-2.htm`, `ex9902.htm`, `ex99-10.htm`)
/// - `None`: not an Exhibit 99 document or unsafe filename
#[must_use]
pub fn exhibit_99_priority(name: &str) -> Option<u8> {
    let lower = name.to_ascii_lowercase();
    let (stem, ext) = lower.rsplit_once('.')?;
    if !matches!(ext, "htm" | "html" | "txt" | "pdf") || !is_safe_document(name) {
        return None;
    }
    let squashed: Vec<u8> = stem.bytes().filter(u8::is_ascii_alphanumeric).collect();

    // Helper: finds pattern occurrences not immediately preceded by `nd` (rejects `index99...`).
    let find_not_index = |pat: &[u8], reject_trailing_digit: bool| -> bool {
        let mut from = 0;
        while let Some(pos) = squashed[from..].windows(pat.len()).position(|w| w == pat) {
            let at = from + pos;
            let end = at + pat.len();
            let in_index = at >= 2 && &squashed[at - 2..at] == b"nd";
            let trailing_digit = squashed.get(end).is_some_and(u8::is_ascii_digit);
            if !in_index && (!reject_trailing_digit || !trailing_digit) {
                return true;
            }
            from = at + 1;
        }
        false
    };

    // Tier 1: EX-99.01 / EX-99.1 (not followed by another digit, so EX-99.10 stays Tier 3).
    for pat in [&b"exhibit9901"[..], b"exhibit991", b"ex9901", b"ex991"] {
        if find_not_index(pat, true) {
            return Some(1);
        }
    }
    // Tier 2: bare EX-99 (not followed by any digit).
    for pat in [&b"exhibit99"[..], b"ex99"] {
        if find_not_index(pat, true) {
            return Some(2);
        }
    }
    // Tier 3: any other EX-99.x (followed by a digit, e.g. ex992, ex9902, ex9910).
    for pat in [&b"exhibit99"[..], b"ex99"] {
        let mut from = 0;
        while let Some(pos) = squashed[from..].windows(pat.len()).position(|w| w == pat) {
            let at = from + pos;
            let end = at + pat.len();
            let in_index = at >= 2 && &squashed[at - 2..at] == b"nd";
            let trailing_digit = squashed.get(end).is_some_and(u8::is_ascii_digit);
            if !in_index && trailing_digit {
                return Some(3);
            }
            from = at + 1;
        }
    }
    None
}

/// Whether a filing-folder document name designates Exhibit 99.1 (Tier 1).
#[must_use]
pub fn is_exhibit_99_1(name: &str) -> bool {
    exhibit_99_priority(name) == Some(1)
}

/// Locates the best earnings-release exhibit in a filing's `index.json` directory
/// listing using deterministic fallback order: `EX-99.01` / `EX-99.1` > `EX-99` > `EX-99.x`.
pub fn parse_filing_index(
    body: &[u8],
    filing: &SecFilingRecord,
) -> Result<Option<EarningsReleaseExhibit>, ProviderError> {
    let index: FilingIndex<'_> =
        sonic_rs::from_slice(body).map_err(|e| json_error("filing index json", &e))?;
    let found = index
        .directory
        .item
        .iter()
        .map(|i| i.name.trim())
        .filter_map(|name| exhibit_99_priority(name).map(|prio| (prio, name)))
        .min_by(|(p_a, n_a), (p_b, n_b)| {
            p_a.cmp(p_b)
                .then_with(|| n_a.to_ascii_lowercase().cmp(&n_b.to_ascii_lowercase()))
        })
        .map(|(_, name)| name);
    Ok(found.map(|document| EarningsReleaseExhibit {
        cik: filing.cik.clone(),
        accession_number: filing.accession_number.clone(),
        form: filing.form.clone(),
        known_at: filing.known_at,
        observation_date: filing.observation_date,
        document: document.to_owned(),
        url: format!("{}/{document}", filing.folder_url),
        sha256: None,
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn exhibit_99_1_naming_variants() {
        for yes in [
            "ex99-1.htm",
            "a8-kex991q4fy24.htm",
            "dex991.htm",
            "Exhibit99_1.htm",
            "ex9901.htm",
            "EX-99.1.pdf",
            "aapl-20241031xex991.htm",
        ] {
            assert!(is_exhibit_99_1(yes), "{yes}");
        }
        for no in [
            "ex99-10.htm",
            "ex9911.htm",
            "ex99-2.htm",
            "ex991.jpg",
            "form8-k.htm",
            "index991.htm",
            "../ex991.htm",
            "ex991",
        ] {
            assert!(!is_exhibit_99_1(no), "{no}");
        }
    }

    #[test]
    fn folder_url_uses_unpadded_cik_and_compact_accession() {
        let cik = SecCik::parse("320193").unwrap();
        assert_eq!(
            folder_url(
                "https://www.sec.gov/Archives/edgar/data/",
                &cik,
                "0000320193-24-000120"
            )
            .unwrap(),
            "https://www.sec.gov/Archives/edgar/data/320193/000032019324000120"
        );
        assert!(folder_url("x", &cik, "0000320193-24-00012").is_err());
        assert!(folder_url("x", &cik, "0000320193/24/000120").is_err());
    }

    #[test]
    fn sha256_hex_matches_known_digest() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
