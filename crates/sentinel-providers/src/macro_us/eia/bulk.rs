//! EIA bulk manifest and streaming zip-line parser (keyless, `PET` and `NG` only,
//! SPEC-0034 §4.11.3).
//!
//! Each bulk zip contains one newline-delimited JSON file. Lines are streamed through
//! [`BufRead`] with a hard [`BULK_MAX_LINE`] cap so entries larger than `2 * BULK_MAX_LINE`
//! never decompress fully into memory.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Cursor, Read};

use jiff::civil::Date;
use jiff::Timestamp;
use serde::Deserialize;
use sonic_rs::JsonValueTrait;

use super::catalog::classify_bulk_redistribution;
use crate::error::ProviderError;
use crate::macro_us::common::capture::UsRow;
use crate::macro_us::common::ids::EiaKey;
use crate::macro_us::common::meta::{format_ny_month_year, RedistributionClass, UsDiagnostics};
use crate::macro_us::common::period::{
    iso_week_monday, parse_year_only, parse_ym_compact, parse_ymd_compact, UsFrequency,
};
use crate::macro_us::common::value::{parse_eia_num_value, parse_eia_str_value, record_eia_null};

const PROVIDER: &str = "eia";

/// Base URL for EIA bulk manifest and zip files (§4.11).
pub const BULK_BASE: &str = "https://www.eia.gov/opendata/bulk";
/// Maximum allowed length of one newline-delimited JSON line in a bulk archive (§4.11).
pub const BULK_MAX_LINE: usize = 16 * 1024 * 1024;
/// Maximum total decompressed bytes accepted from a single bulk archive entry (zip-bomb guard).
pub const MAX_BULK_DECOMPRESSED: u64 = 4 * 1024 * 1024 * 1024;
/// The only two bulk datasets supported by SPEC-0034 (§4.11.3).
pub const ALLOWED_BULK_DATASETS: [&str; 2] = ["PET", "NG"];

/// One dataset entry in `manifest.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkManifestEntry {
    /// Dataset key (e.g. `"PET"`, `"NG"`).
    pub identifier: String,
    /// Verified archive URL (`{BULK_BASE}/{identifier}.zip`).
    pub access_url: String,
    /// Source `last_updated` string (provenance and skip check only; never `known_at`).
    pub last_updated: String,
}

/// Parsed EIA bulk `manifest.txt` (`dataset` is a JSON object keyed by identifier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkManifest {
    /// Datasets keyed by identifier.
    pub datasets: BTreeMap<String, BulkManifestEntry>,
}

/// Series-level metadata extracted from a bulk JSON line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkSeriesMeta {
    /// Native series label (`name`).
    pub label: String,
    /// Native unit (`units`).
    pub unit: Option<String>,
    /// Per-series redistribution class.
    pub redistribution: RedistributionClass,
    /// Publication month formatted as `{Mon} {YYYY}` in `America/New_York`, if parseable.
    pub attribution_month: Option<String>,
}

#[derive(Deserialize)]
struct RawManifest {
    dataset: BTreeMap<String, RawManifestDataset>,
}

#[derive(Deserialize)]
struct RawManifestDataset {
    #[serde(default)]
    identifier: Option<String>,
    #[serde(rename = "accessURL", default)]
    access_url: Option<String>,
    #[serde(default)]
    last_updated: Option<String>,
}

#[derive(Deserialize)]
struct LineHeader<'a> {
    #[serde(default)]
    series_id: Option<&'a str>,
}

#[derive(Deserialize)]
struct FullBulkLine<'a> {
    #[allow(dead_code)]
    series_id: &'a str,
    #[serde(default)]
    name: Option<&'a str>,
    #[serde(default)]
    units: Option<&'a str>,
    #[serde(default)]
    f: Option<&'a str>,
    #[serde(default)]
    copyright: Option<&'a str>,
    #[serde(default)]
    last_updated: Option<&'a str>,
    #[serde(default)]
    data: Vec<(String, sonic_rs::Value)>,
}

/// Validates that `dataset` is in [`ALLOWED_BULK_DATASETS`] (`PET` or `NG`).
pub fn validate_bulk_dataset(dataset: &str) -> Result<&'static str, ProviderError> {
    match dataset {
        "PET" => Ok("PET"),
        "NG" => Ok("NG"),
        _ => Err(ProviderError::Unsupported(
            "EIA bulk downloads support PET and NG datasets only".into(),
        )),
    }
}

/// Parses `manifest.txt` (`dataset` JSON object) without validating every unrequested entry's URL.
pub fn parse_bulk_manifest(body: &[u8]) -> Result<BulkManifest, ProviderError> {
    let raw: RawManifest = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid EIA bulk manifest JSON"))?;
    let mut datasets = BTreeMap::new();
    for (key, entry) in raw.dataset {
        let identifier = entry.identifier.unwrap_or_else(|| key.clone());
        let access_url = entry.access_url.unwrap_or_default();
        let last_updated = entry.last_updated.unwrap_or_default();
        datasets.insert(
            key,
            BulkManifestEntry {
                identifier,
                access_url,
                last_updated,
            },
        );
    }
    Ok(BulkManifest { datasets })
}

/// Validates and returns the entry for `dataset` from `manifest`.
///
/// Fails with `Parse` if the entry is missing or its `accessURL` does not equal
/// `{BULK_BASE}/{identifier}.zip` (§4.11.3).
pub fn verified_manifest_entry<'a>(
    manifest: &'a BulkManifest,
    dataset: &str,
) -> Result<&'a BulkManifestEntry, ProviderError> {
    let entry = manifest.datasets.get(dataset).ok_or_else(|| {
        ProviderError::parse(PROVIDER, "requested dataset absent from EIA bulk manifest")
    })?;
    let expected_url = format!("{BULK_BASE}/{}.zip", entry.identifier);
    if entry.identifier != dataset || entry.access_url != expected_url {
        return Err(ProviderError::parse(
            PROVIDER,
            "EIA bulk manifest accessURL mismatch",
        ));
    }
    Ok(entry)
}

/// Returns `false` when `entry.last_updated` matches `prev_last_updated`, skipping zip download (§4.11.3).
#[must_use]
pub fn bulk_needed(prev_last_updated: Option<&str>, entry: &BulkManifestEntry) -> bool {
    !matches!(prev_last_updated, Some(prev) if !prev.is_empty() && prev == entry.last_updated)
}

fn parse_bulk_period(freq: UsFrequency, raw: &str) -> Result<Date, ProviderError> {
    match freq {
        UsFrequency::D => parse_ymd_compact(PROVIDER, raw),
        UsFrequency::W => iso_week_monday(parse_ymd_compact(PROVIDER, raw)?),
        UsFrequency::M => parse_ym_compact(PROVIDER, raw),
        UsFrequency::A => parse_year_only(PROVIDER, raw),
        UsFrequency::Q | UsFrequency::S => Err(ProviderError::parse(
            PROVIDER,
            "unsupported quarterly or semiannual EIA bulk period",
        )),
    }
}

/// Extracts `{Mon} {YYYY}` in `America/New_York` from an ISO-8601 `last_updated` string, if valid.
pub(crate) fn parse_last_updated_month(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    let ts: Timestamp = s.parse().ok()?;
    Some(format_ny_month_year(ts))
}

struct BoundedDecompressReader<R> {
    inner: R,
    remaining: u64,
    exceeded: bool,
}

impl<R: Read> BoundedDecompressReader<R> {
    fn new(inner: R, max_bytes: u64) -> Self {
        Self {
            inner,
            remaining: max_bytes,
            exceeded: false,
        }
    }
}

impl<R: Read> Read for BoundedDecompressReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            // Probe 1 byte to detect whether the stream actually has more data beyond the cap.
            let mut probe = [0u8; 1];
            let n = self.inner.read(&mut probe)?;
            if n > 0 {
                self.exceeded = true;
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "decompressed size limit exceeded",
                ));
            }
            return Ok(0);
        }
        let max_chunk = (buf.len() as u64).min(self.remaining) as usize;
        let n = self.inner.read(&mut buf[..max_chunk])?;
        self.remaining = self.remaining.saturating_sub(n as u64);
        Ok(n)
    }
}

/// Streams a bounded line from `reader`, rejecting any line longer than `max_len` bytes
/// before unbounded allocation (§4.11.3).
fn read_bounded_line<R: Read>(
    reader: &mut BufReader<BoundedDecompressReader<R>>,
    buf: &mut Vec<u8>,
    max_len: usize,
) -> Result<usize, ProviderError> {
    buf.clear();
    let limit = (max_len as u64).saturating_add(1);
    let n = reader
        .by_ref()
        .take(limit)
        .read_until(b'\n', buf)
        .map_err(|_| {
            if reader.get_ref().exceeded {
                ProviderError::parse(
                    PROVIDER,
                    "EIA bulk archive exceeds maximum decompressed size",
                )
            } else {
                ProviderError::parse(PROVIDER, "failed reading EIA bulk archive stream")
            }
        })?;
    if n == 0 {
        return Ok(0);
    }
    // Strip trailing \r\n for length check.
    let content_len = buf
        .strip_suffix(b"\n")
        .map_or(buf.as_slice(), |b| b.strip_suffix(b"\r").unwrap_or(b))
        .len();
    if content_len > max_len {
        return Err(ProviderError::parse(
            PROVIDER,
            "EIA bulk line exceeds BULK_MAX_LINE",
        ));
    }
    Ok(n)
}

/// Streams the single entry of an EIA bulk zip line by line via [`BufReader`] and extracts
/// only the requested `EiaKey`s (§4.11.3, §5).
pub fn parse_bulk_zip(
    zip_bytes: &[u8],
    requested: &[EiaKey],
    manifest_last_updated: Option<&str>,
    d: &mut UsDiagnostics,
) -> Result<HashMap<String, (Vec<UsRow>, BulkSeriesMeta)>, ProviderError> {
    parse_bulk_zip_with_limit(
        zip_bytes,
        requested,
        manifest_last_updated,
        MAX_BULK_DECOMPRESSED,
        d,
    )
}

/// [`parse_bulk_zip`] with an explicit decompressed-byte ceiling (used by zip-bomb tests).
pub(crate) fn parse_bulk_zip_with_limit(
    zip_bytes: &[u8],
    requested: &[EiaKey],
    manifest_last_updated: Option<&str>,
    max_decompressed: u64,
    d: &mut UsDiagnostics,
) -> Result<HashMap<String, (Vec<UsRow>, BulkSeriesMeta)>, ProviderError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid EIA bulk zip archive"))?;
    if archive.len() != 1 {
        return Err(ProviderError::parse(
            PROVIDER,
            "EIA bulk zip archive must contain exactly one entry",
        ));
    }
    let entry = archive
        .by_index(0)
        .map_err(|_| ProviderError::parse(PROVIDER, "cannot open EIA bulk zip entry"))?;
    let mut reader = BufReader::new(BoundedDecompressReader::new(entry, max_decompressed));

    let req_map: HashMap<&str, &EiaKey> = requested
        .iter()
        .map(|k| (k.series_id.as_str(), k))
        .collect();
    let mut out: HashMap<String, (Vec<UsRow>, BulkSeriesMeta)> =
        HashMap::with_capacity(requested.len());
    let mut line_buf: Vec<u8> = Vec::with_capacity(4096);

    loop {
        let n = read_bounded_line(&mut reader, &mut line_buf, BULK_MAX_LINE)?;
        if n == 0 {
            break;
        }
        let trimmed = trim_ascii_whitespace(&line_buf);
        if trimmed.is_empty() {
            continue;
        }
        let header: LineHeader<'_> = sonic_rs::from_slice(trimmed).map_err(|_| {
            ProviderError::parse(PROVIDER, "malformed JSON line in EIA bulk archive")
        })?;
        let Some(series_id) = header.series_id else {
            // Category line (no series_id): skip without parsing further.
            continue;
        };
        let Some(&key) = req_map.get(series_id) else {
            // Unrequested series (including .4 four-week average lines): skip.
            continue;
        };

        let line: FullBulkLine<'_> = sonic_rs::from_slice(trimmed).map_err(|_| {
            ProviderError::parse(PROVIDER, "malformed series line in EIA bulk archive")
        })?;
        if line.f != Some(key.frequency.as_str()) {
            return Err(ProviderError::parse(
                PROVIDER,
                "EIA bulk line frequency disagrees with series id suffix",
            ));
        }

        let mut rows = Vec::with_capacity(line.data.len());
        let mut seen_dates: HashSet<Date> = HashSet::with_capacity(line.data.len());
        // Bulk data pairs arrive newest-first; iterate in reverse to produce ascending order.
        for (period_str, val_json) in line.data.into_iter().rev() {
            d.rows_in = d.rows_in.saturating_add(1);
            let obs_date = parse_bulk_period(key.frequency, &period_str)?;
            if !seen_dates.insert(obs_date) {
                return Err(ProviderError::parse(
                    PROVIDER,
                    "duplicate observation date in EIA bulk series",
                ));
            }
            let value = if val_json.is_null() {
                record_eia_null(d);
                None
            } else if let Some(f) = val_json.as_f64() {
                parse_eia_num_value(f)?
            } else if let Some(s) = val_json.as_str() {
                parse_eia_str_value(s, d)?
            } else {
                return Err(ProviderError::parse(
                    PROVIDER,
                    "unexpected value JSON type in EIA bulk series",
                ));
            };
            rows.push(UsRow {
                observation_date: obs_date,
                period_label: period_str,
                value,
                is_preliminary: false,
                pub_key: None,
            });
        }
        rows.sort_by_key(|r| r.observation_date);

        let attribution_month = parse_last_updated_month(line.last_updated)
            .or_else(|| parse_last_updated_month(manifest_last_updated));
        let meta = BulkSeriesMeta {
            label: line
                .name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&key.series_id)
                .to_owned(),
            unit: line
                .units
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned),
            redistribution: classify_bulk_redistribution(&key.series_id, line.copyright),
            attribution_month,
        };
        if out.contains_key(&key.series_id) {
            return Err(ProviderError::parse(
                PROVIDER,
                "duplicate series line in EIA bulk archive",
            ));
        }
        out.insert(key.series_id.clone(), (rows, meta));
    }

    Ok(out)
}

fn trim_ascii_whitespace(mut bytes: &[u8]) -> &[u8] {
    while let Some(&first) = bytes.first() {
        if first.is_ascii_whitespace() {
            bytes = &bytes[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = bytes.last() {
        if last.is_ascii_whitespace() {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}
