//! Submissions JSON (`/submissions/CIK{cik10}.json`) and filing-index parsing (pure,
//! offline).
//!
//! | EDGAR column | Canonical |
//! |---|---|
//! | `accessionNumber` | `accession_number` (and the archive folder, dashes removed) |
//! | `acceptanceDateTime` | `accepted_at`: strict `YYYY-MM-DDTHH:MM:SS[.frac][Z]` in `America/New_York` (EDGAR appends `.000Z` to ET) or full RFC 3339 with explicit numeric offset (`+HH:MM`/`-HH:MM`, `HH <= 23`, `MM <= 59`, `abs(offset) <= 14:00`), converted to UTC. Implausible instants (`America/New_York` date more than 7 calendar days before `filingDate`) are malformed; an acceptance after `filingDate` (Reg S-T Rule 13(b) filing-date adjustments, backlog acceptances) stays valid |
//! | `filingDate` + `accepted_at` | `known_at` is the later of acceptance and 06:00 New York time on `filingDate`, or the start of `filingDate + 1` in New York when acceptance is absent, malformed or implausible (Rule D3, SPEC-0010 A2) |
//! | `reportDate` | `observation_date` (`None` when blank) |
//! | `primaryDocument` | `filing_url` = `<archives>/<cik>/<accn>/<doc>` |
//!
//! Every filing whose `known_at` is after the request's `as_of` cutoff is dropped from
//! the visible `filings` list (Rule D3). The acceptance map retains every parsed row's
//! `known_at` so CompanyFacts can apply its own `as_of` filter to the same publication
//! timestamp, including when a filing is still hidden.

use std::borrow::Cow;
use std::collections::HashMap;

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use sentinel_core::SecCik;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{ymd, PROVIDER};
use crate::error::ProviderError;
use crate::global::time::{date_known_at_in_tz, new_york_tz, wall_clock_in_tz};

/// Item code of "Results of Operations and Financial Condition" (earnings) on Form 8-K.
pub const ITEM_RESULTS_OF_OPERATIONS: &str = "2.02";

/// Largest absolute explicit UTC offset accepted on `acceptanceDateTime`, in minutes
/// (`14:00`: the real-world range is UTC-12:00..=UTC+14:00). `jiff` alone would accept
/// offsets up to `+/-25:59`, which can shift an acceptance a full day earlier (Rule D3).
const MAX_ACCEPTANCE_OFFSET_MINUTES: u32 = 14 * 60;

/// Most calendar days an `acceptanceDateTime` (`America/New_York` date) may precede
/// `filingDate` before it is treated as implausible (covers after-hours acceptances
/// rolled over weekends and holidays).
const MAX_ACCEPTANCE_LEAD_DAYS: i64 = 7;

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
    /// Knowledge timestamp (Rule D3): the later of a valid acceptance and 06:00
    /// `America/New_York` on `filing_date`. Without a valid acceptance, use the start of
    /// `filing_date + 1` in New York.
    pub known_at: Timestamp,
    /// Period of report (`reportDate`), if any.
    pub observation_date: Option<Date>,
    /// Parsed EDGAR acceptance instant for audit, if valid.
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
    /// be parsed (or was implausible against `filingDate`) and fell back to start of
    /// `filingDate + 1` in `America/New_York`.
    pub malformed_acceptance_count: u64,
    /// SHA-256 of the raw payload bytes (Rule D5 provenance).
    pub payload_sha256: [u8; 32],
    /// Registrant profile fields of the payload (as of the capture).
    pub profile: SecProfile,
    /// `accession_number -> known_at` over **every** parsed row,
    /// including filings not yet visible at `as_of` (see [`Self::acceptance_map`]).
    pub(super) acceptances: HashMap<String, Timestamp>,
}

/// Registrant profile fields of a Submissions payload. They describe the registrant
/// **as of the capture** (EDGAR keeps no history of them), so a caller stamps them with
/// its capture time, never with a filing's `known_at`. Blank strings are `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecProfile {
    /// Standard Industrial Classification code (`3571`).
    pub sic: Option<String>,
    /// SIC description (`Electronic Computers`).
    pub sic_description: Option<String>,
    /// Fiscal year end as `MMDD` (`0927`).
    pub fiscal_year_end: Option<String>,
    /// Registrant website, when EDGAR has one.
    pub website: Option<String>,
    /// SEC exchange labels of the registrant's listings (`Nasdaq`, `NYSE`, ...).
    pub exchanges: Vec<String>,
    /// Business address on one line (`street1, street2, city, ST zip`).
    pub business_address: Option<String>,
}

impl SecProfile {
    /// The fiscal year-end month (`1..=12`), from `fiscal_year_end`.
    #[must_use]
    pub fn fiscal_year_end_month(&self) -> Option<u8> {
        let text = self.fiscal_year_end.as_deref()?;
        if text.len() != 4 || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let month: u8 = text.get(..2)?.parse().ok()?;
        (1..=12).contains(&month).then_some(month)
    }
}

/// Parsed older submissions page (`CIK##########-submissions-NNN.json`) with
/// malformed-timestamp diagnostics (Rule D3 / SPEC-0010 A1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecSubmissionsPage {
    /// Filings with `known_at <= as_of`, newest first (EDGAR order).
    pub filings: Vec<SecFilingRecord>,
    /// Count of filings in this page whose non-empty `acceptanceDateTime` could not be
    /// parsed (or was implausible against `filingDate`) and fell back to start of
    /// `filingDate + 1` in `America/New_York`.
    pub malformed_acceptance_count: u64,
    /// `accession_number -> known_at` over **every** parsed row,
    /// including filings not yet visible at `as_of` (see [`Self::acceptance_map`]).
    pub(super) acceptances: HashMap<String, Timestamp>,
}

impl SecSubmissionsPage {
    /// Map of `accession_number -> known_at` for joining with
    /// CompanyFacts (Rule D3). On duplicate accessions, retains the later timestamp.
    ///
    /// Built from every parsed row, regardless of `as_of`. CompanyFacts filters
    /// the joined `known_at` against its own `as_of`.
    #[must_use]
    pub fn acceptance_map(&self) -> HashMap<String, Timestamp> {
        self.acceptances.clone()
    }

    /// Folds `other` into `self` (history aggregation): appends its visible filings,
    /// sums the malformed counters and merges acceptance maps keeping the later
    /// timestamp on duplicate accessions.
    pub(super) fn absorb(&mut self, other: Self) {
        self.filings.extend(other.filings);
        self.malformed_acceptance_count += other.malformed_acceptance_count;
        for (accn, ts) in other.acceptances {
            insert_later(&mut self.acceptances, accn, ts);
        }
    }
}

/// Inserts `accn -> ts`, keeping the later (more conservative) timestamp on duplicates.
fn insert_later(map: &mut HashMap<String, Timestamp>, accn: String, ts: Timestamp) {
    map.entry(accn)
        .and_modify(|existing| {
            if ts > *existing {
                *existing = ts;
            }
        })
        .or_insert(ts);
}

impl SecSubmissions {
    /// Earnings-release 8-K candidates (Item 2.02).
    pub fn earnings_8ks(&self) -> impl Iterator<Item = &SecFilingRecord> {
        self.filings.iter().filter(|f| f.is_earnings_8k())
    }

    /// Map of `accession_number -> known_at` for joining with CompanyFacts (Rule D3).
    /// On duplicate accessions, retains the later timestamp.
    ///
    /// The map covers **every** parsed row of the payload, including filings whose
    /// `known_at` is after the parse's `as_of` (absent from [`Self::filings`]).
    /// This lets CompanyFacts apply its own `as_of` filter to the joined value even
    /// when `filed + 1` in New York would precede a backlog acceptance.
    #[must_use]
    pub fn acceptance_map(&self) -> HashMap<String, Timestamp> {
        self.acceptances.clone()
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

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct RawAddress<'a> {
    #[serde(borrow)]
    street1: Option<Cow<'a, str>>,
    #[serde(borrow)]
    street2: Option<Cow<'a, str>>,
    #[serde(borrow)]
    city: Option<Cow<'a, str>>,
    #[serde(borrow)]
    state_or_country: Option<Cow<'a, str>>,
    #[serde(borrow)]
    zip_code: Option<Cow<'a, str>>,
}

impl RawAddress<'_> {
    /// `street1, street2, city, ST zip`, skipping blank parts.
    fn one_line(&self) -> Option<String> {
        let part = |p: &Option<Cow<'_, str>>| {
            p.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let region = [part(&self.state_or_country), part(&self.zip_code)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        let parts: Vec<String> = [part(&self.street1), part(&self.street2), part(&self.city)]
            .into_iter()
            .flatten()
            .chain((!region.is_empty()).then_some(region))
            .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawAddresses<'a> {
    #[serde(borrow)]
    business: Option<RawAddress<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Submissions<'a> {
    #[serde(borrow)]
    cik: CikField<'a>,
    #[serde(default, borrow)]
    name: Cow<'a, str>,
    #[serde(default)]
    tickers: Vec<Option<String>>,
    #[serde(default, borrow)]
    sic: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    sic_description: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    fiscal_year_end: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    website: Option<Cow<'a, str>>,
    #[serde(default)]
    exchanges: Vec<Option<String>>,
    #[serde(default, borrow)]
    addresses: Option<RawAddresses<'a>>,
    #[serde(borrow)]
    filings: Filings<'a>,
}

fn non_blank(value: Option<&Cow<'_, str>>) -> Option<String> {
    value
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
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

/// Strict check for a civil wall-clock timestamp `YYYY-MM-DDTHH:MM:SS` with optional
/// fractional seconds (`.digits`, 1..=9 digits).
///
/// Rejects date-only strings (`2024-10-31`), partial times (`2024-10-31T16`,
/// `2024-10-31T16:30`), space separators, and trailing offsets/suffixes so `jiff` never
/// zero-fills missing time components into an intraday look-ahead timestamp (Rule D3).
fn is_strict_wall_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 19 {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    let core_ok = digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b'T'
        && digits(11..13)
        && b[13] == b':'
        && digits(14..16)
        && b[16] == b':'
        && digits(17..19);
    if !core_ok {
        return false;
    }
    if b.len() == 19 {
        return true;
    }
    let frac = &b[19..];
    frac[0] == b'.' && (2..=10).contains(&frac.len()) && frac[1..].iter().all(u8::is_ascii_digit)
}

/// Checks whether `s` ends with an explicit RFC 3339 numeric offset shape (`+HH:MM` or
/// `-HH:MM`, any digits). Range validity is checked by [`is_valid_numeric_offset`].
fn has_explicit_numeric_offset(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 6 {
        return false;
    }
    let off = &b[b.len() - 6..];
    matches!(off[0], b'+' | b'-')
        && off[1].is_ascii_digit()
        && off[2].is_ascii_digit()
        && off[3] == b':'
        && off[4].is_ascii_digit()
        && off[5].is_ascii_digit()
}

/// Validates the trailing `[+-]HH:MM` of `s` (shape already checked by
/// [`has_explicit_numeric_offset`]): `HH` in `00..=23`, `MM` in `00..=59` and
/// `abs(offset) <= 14:00` ([`MAX_ACCEPTANCE_OFFSET_MINUTES`]). Rejects `+24:00`,
/// `+25:00`, `-25:59` and `+14:01`, which `jiff` would otherwise accept (Rule D3).
fn is_valid_numeric_offset(s: &str) -> bool {
    if !has_explicit_numeric_offset(s) {
        return false;
    }
    let b = s.as_bytes();
    let Some(&[_, h1, h2, _, m1, m2]) = b.len().checked_sub(6).and_then(|start| b.get(start..))
    else {
        return false;
    };
    let two =
        |hi: u8, lo: u8| u32::from(hi.wrapping_sub(b'0')) * 10 + u32::from(lo.wrapping_sub(b'0'));
    let hours = two(h1, h2);
    let minutes = two(m1, m2);
    hours <= 23 && minutes <= 59 && hours * 60 + minutes <= MAX_ACCEPTANCE_OFFSET_MINUTES
}

/// Whether `accepted_at` is plausible for `filing_date`: its `America/New_York` calendar
/// date is not more than [`MAX_ACCEPTANCE_LEAD_DAYS`] calendar days before it (Rule D3 /
/// SPEC-0010 A1).
///
/// There is deliberately no upper bound: an acceptance whose New York date is after
/// `filingDate` is a legitimate EDGAR state (Reg S-T Rule 13(b) filing-date adjustments
/// move `filingDate` earlier without touching the acceptance time; backlog or outage
/// acceptances land after the assigned filing date). Acceptance then wins over the
/// filing-date floor. The `filingDate + 1` fallback could precede that acceptance.
fn is_plausible_acceptance(accepted_at: Timestamp, filing_date: Date, ny_tz: &TimeZone) -> bool {
    let accepted_date = ny_tz.to_datetime(accepted_at).date();
    filing_date
        .checked_sub(Span::new().days(MAX_ACCEPTANCE_LEAD_DAYS))
        .map_or(true, |earliest| accepted_date >= earliest)
}

/// Earliest dissemination time on the filing date assigned by EDGAR (SPEC-0010 A2).
fn edgar_floor(filing_date: Date) -> Result<Timestamp, ProviderError> {
    wall_clock_in_tz(filing_date.at(6, 0, 0, 0), new_york_tz()?)
}

/// Parses an SEC EDGAR `acceptanceDateTime` string into its true UTC [`Timestamp`].
///
/// Accepted forms (Rule D3):
/// 1. EDGAR wall-clock with trailing `Z`/`z`: `YYYY-MM-DDTHH:MM:SS[.frac]Z`, interpreted
///    in `America/New_York` (taking `.later()` on DST fall-back) because EDGAR appends
///    `.000Z` to Eastern Time from `ACCEPTANCE-DATETIME`.
/// 2. Full RFC 3339 with explicit numeric offset: `YYYY-MM-DDTHH:MM:SS[.frac][+-]HH:MM`
///    (including `+00:00` as true UTC), parsed directly. The offset must have `HH <= 23`,
///    `MM <= 59` and `abs(offset) <= 14:00`; anything else (e.g. `+25:00`) is malformed.
/// 3. Bare wall-clock `YYYY-MM-DDTHH:MM:SS[.frac]`, interpreted in `America/New_York`.
///
/// Date-only strings (`2024-10-31`, `2024-10-31Z`), partial times (`2024-10-31T16`,
/// `2024-10-31T16Z`), and contradictory suffixes (`...-05:00Z`) return `None` so callers
/// route them through the conservative malformed fallback (`filingDate + 1` NY + warn).
fn parse_edgar_acceptance_datetime(raw: &str, ny_tz: &TimeZone) -> Option<Timestamp> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(wall) = trimmed
        .strip_suffix('Z')
        .or_else(|| trimmed.strip_suffix('z'))
    {
        if !is_strict_wall_datetime(wall) {
            return None;
        }
        let dt: DateTime = wall.parse().ok()?;
        return ny_tz
            .to_ambiguous_zoned_datetime(dt)
            .later()
            .ok()
            .map(|z| z.timestamp());
    }
    if has_explicit_numeric_offset(trimmed) {
        let wall = &trimmed[..trimmed.len() - 6];
        if !is_valid_numeric_offset(trimmed) || !is_strict_wall_datetime(wall) {
            return None;
        }
        return trimmed.parse::<Timestamp>().ok();
    }
    if !is_strict_wall_datetime(trimmed) {
        return None;
    }
    let dt: DateTime = trimmed.parse().ok()?;
    ny_tz
        .to_ambiguous_zoned_datetime(dt)
        .later()
        .ok()
        .map(|z| z.timestamp())
}

/// Output of [`rows`]: as-of-visible filings plus the unfiltered acceptance map.
struct ParsedRows {
    filings: Vec<SecFilingRecord>,
    acceptances: HashMap<String, Timestamp>,
    malformed_acceptance_count: u64,
}

fn rows(
    cols: &Columns<'_>,
    cik: &SecCik,
    as_of: Timestamp,
    archives: &str,
) -> Result<ParsedRows, ProviderError> {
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
    let mut acceptances: HashMap<String, Timestamp> = HashMap::with_capacity(n);
    let mut malformed_acceptance_count = 0_u64;
    for i in 0..n {
        let filing_date = ymd(cols.filing_date[i].trim())?;
        let accession_number = cols.accession_number[i].trim().to_owned();
        let raw_acc = cols.acceptance_date_time.get(i).map_or("", |s| s.trim());
        let accepted_at = parse_edgar_acceptance_datetime(raw_acc, ny_tz)
            .filter(|acc| is_plausible_acceptance(*acc, filing_date, ny_tz));
        let known_at = if let Some(acc) = accepted_at {
            acc.max(edgar_floor(filing_date)?)
        } else {
            if !raw_acc.is_empty() {
                malformed_acceptance_count += 1;
                tracing::warn!(
                    provider = PROVIDER,
                    accn = %accession_number,
                    "unparseable or implausible acceptanceDateTime; falling back to start of next America/New_York day"
                );
            }
            date_known_at_in_tz(filing_date, ny_tz)?
        };
        // The acceptance map records publication instants for every row, before the
        // as-of visibility filter: CompanyFacts re-applies `known_at <= as_of` to the
        // joined value, and omitting a not-yet-visible accession would let its facts fall
        // back to the earlier `filed + 1` New York stamp (look-ahead).
        insert_later(&mut acceptances, accession_number.clone(), known_at);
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
    Ok(ParsedRows {
        filings: out,
        acceptances,
        malformed_acceptance_count,
    })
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
    let ParsedRows {
        filings,
        acceptances,
        malformed_acceptance_count,
    } = rows(&doc.filings.recent, &cik, as_of, archives)?;
    let mut history_files = Vec::with_capacity(doc.filings.files.len());
    for f in &doc.filings.files {
        let filing_from = f
            .filing_from
            .as_deref()
            .map(opt_date)
            .transpose()?
            .flatten();
        if let Some(from) = filing_from {
            if edgar_floor(from)? > as_of {
                continue;
            }
        }
        history_files.push(SecSubmissionsFile {
            name: f.name.trim().to_owned(),
            filing_from,
            filing_to: f.filing_to.as_deref().map(opt_date).transpose()?.flatten(),
        });
    }
    let profile = SecProfile {
        sic: non_blank(doc.sic.as_ref()),
        sic_description: non_blank(doc.sic_description.as_ref()),
        fiscal_year_end: non_blank(doc.fiscal_year_end.as_ref()),
        website: non_blank(doc.website.as_ref()),
        exchanges: doc
            .exchanges
            .into_iter()
            .flatten()
            .filter(|e| !e.trim().is_empty())
            .collect(),
        business_address: doc
            .addresses
            .as_ref()
            .and_then(|a| a.business.as_ref())
            .and_then(RawAddress::one_line),
    };
    Ok(SecSubmissions {
        cik,
        entity_name: doc.name.into_owned(),
        tickers: doc
            .tickers
            .into_iter()
            .flatten()
            .filter(|t| !t.trim().is_empty())
            .collect(),
        filings,
        history_files,
        malformed_acceptance_count,
        payload_sha256: sha256(body),
        profile,
        acceptances,
    })
}

/// Parses an older submissions page (`CIK##########-submissions-NNN.json`): the same
/// columnar arrays as `filings.recent`, at the top level, propagating
/// `malformed_acceptance_count` for diagnostics (Rule D3 / SPEC-0010 A1).
pub fn parse_submissions_page(
    body: &[u8],
    cik: &SecCik,
    as_of: Timestamp,
    archives: &str,
) -> Result<SecSubmissionsPage, ProviderError> {
    let cols: Columns<'_> =
        sonic_rs::from_slice(body).map_err(|e| json_error("submissions page json", &e))?;
    let ParsedRows {
        filings,
        acceptances,
        malformed_acceptance_count,
    } = rows(&cols, cik, as_of, archives)?;
    Ok(SecSubmissionsPage {
        filings,
        malformed_acceptance_count,
        acceptances,
    })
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
