//! EIA API v2 (`/v2/seriesid/` + documented data-route paging) and keyless `PET`/`NG`
//! bulk connector (SPEC-0034 §4.11).
//!
//! Secret hygiene (Rule S5, §4.6):
//! - The API key travels exclusively via `Auth::Query { name: "api_key" }`.
//! - `request.params` (which echoes `api_key`) is never read.
//! - Raw response bodies are parsed and dropped immediately.
//! - The EIA demo key is refused at configuration time with `InvalidConfig`.

pub mod bulk;
pub mod catalog;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, MacroObservation, ProviderId,
    ProviderManifest, ProviderOutput, ProviderRequest, SeriesId,
};
use serde::Deserialize;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use self::bulk::{
    bulk_needed, parse_bulk_manifest, parse_bulk_zip, validate_bulk_dataset,
    verified_manifest_entry,
};
pub use self::bulk::{BULK_BASE, BULK_MAX_LINE, MAX_BULK_DECOMPRESSED};
use self::catalog::{classify_api_redistribution, is_valid_route, program_for};
use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::macro_us::common::attribution::{EvidenceCtx, RevisionClass};
use crate::macro_us::common::capture::{UsCapture, UsFetchOutput, UsRow};
use crate::macro_us::common::fold::{fold_us_capture, observations_from_deltas};
use crate::macro_us::common::ids::{format_series_id, parse_eia_id, EiaKey, UsSeriesKey};
use crate::macro_us::common::meta::{
    eia_attribution, format_ny_month_year, format_utc_month_year, MetaNote, Seasonal,
    UsDiagnostics, UsSeriesMeta,
};
use crate::macro_us::common::period::{
    iso_week_monday, parse_year_only, parse_ym_dashed, parse_ymd_dashed, parse_yq_dashed,
    UsFrequency,
};
use crate::macro_us::common::release::{collect_releases, ReleaseSource};
use crate::macro_us::common::value::{parse_eia_num_value, parse_eia_str_value, record_eia_null};
use crate::manifest::parse_manifest;
use crate::official::clock::Clock;
use crate::official::common::provider_id;

const PROVIDER: &str = "eia";
const EIA_HOST: &str = "api.eia.gov";
const REFUSED_EIA_KEY: &str = "DEMO_KEY";

/// EIA API v2 base URL (§4.11).
pub const API_BASE: &str = "https://api.eia.gov/v2";
/// Documented JSON maximum rows per page (§4.11).
pub const PAGE_ROWS: u32 = 5000;

/// Embedded `eia/provider.toml` manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");

/// Connector configuration (§4.11). `allow_bulk` defaults to `false` (Q3).
#[derive(Clone, Default)]
pub struct EiaConfig {
    /// Mandatory BYOK key for the API path (`None` allowed only when using bulk).
    pub api_key: Option<SecretString>,
    /// Opt-in keyless bulk archive downloads (`PET` and `NG` only).
    pub allow_bulk: bool,
}

impl fmt::Debug for EiaConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EiaConfig")
            .field("api_key", &self.api_key)
            .field("allow_bulk", &self.allow_bulk)
            .finish()
    }
}

/// Parsed EIA JSON page returned by [`parse_page`] (§4.1, §4.11.1).
#[derive(Debug, Clone)]
pub struct EiaPage {
    /// Parsed rows of this page.
    pub rows: Vec<UsRow>,
    /// Reported `response.total`.
    pub total: u64,
    /// Raw `response.frequency` string (`daily`, `weekly`, `monthly`, `quarterly`, `annual`).
    pub frequency_raw: String,
    /// Resolved value column name (`"value"` or `<c>`).
    pub value_column: Option<String>,
    /// Native unit extracted from `units` or `<c>-units`.
    pub unit: Option<String>,
    /// Validated `request.route`, or `None` if absent/invalid.
    pub route: Option<String>,
    /// Provenance `request.command`, if present.
    pub command: Option<String>,
    /// Common string value per candidate facet column across all rows of this page.
    /// `Some(v)` = every row had string `v`; `None` = disagreed or non-string on some row.
    pub common_facets: HashMap<String, Option<String>>,
}

// Note: `request.params` (which echoes `api_key`) is intentionally omitted so serde
// ignores it and it never enters memory as a typed field (Rule S5, §4.6).
#[derive(Deserialize)]
struct EiaEnvelope<'a> {
    #[serde(default)]
    error: Option<EiaErrorField<'a>>,
    #[serde(default, borrow)]
    request: Option<EiaRequestInfo<'a>>,
    #[serde(default, borrow)]
    response: Option<EiaResponse<'a>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EiaErrorField<'a> {
    #[serde(borrow)]
    Object(EiaErrorObj<'a>),
    Str(#[allow(dead_code)] &'a str),
}

#[derive(Deserialize)]
struct EiaErrorObj<'a> {
    #[serde(default)]
    code: Option<&'a str>,
}

#[derive(Deserialize)]
struct EiaRequestInfo<'a> {
    #[serde(default)]
    route: Option<&'a str>,
    #[serde(default)]
    command: Option<&'a str>,
}

#[derive(Deserialize)]
struct EiaResponse<'a> {
    #[serde(default, borrow)]
    total: Option<EiaTotal<'a>>,
    #[serde(default)]
    frequency: Option<&'a str>,
    #[serde(default)]
    warning: Option<sonic_rs::Value>,
    #[serde(default, borrow)]
    data: Option<sonic_rs::LazyValue<'a>>,
}

/// Fast zero-DOM row representation for standard `value` + `units` EIA pages.
#[derive(Deserialize)]
struct FastEiaRow<'a> {
    period: &'a str,
    #[serde(borrow)]
    value: FastEiaVal<'a>,
    #[serde(default)]
    units: Option<&'a str>,
    #[serde(rename = "value-units", default)]
    value_units: Option<&'a str>,
}

enum FastEiaVal<'a> {
    Null,
    Num(f64),
    Str(&'a str),
}

impl<'de: 'a, 'a> Deserialize<'de> for FastEiaVal<'a> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Vis;
        impl<'de> serde::de::Visitor<'de> for Vis {
            type Value = FastEiaVal<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null, number, or string")
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(FastEiaVal::Null)
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(FastEiaVal::Null)
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(FastEiaVal::Num(v as f64))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(FastEiaVal::Num(v as f64))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(FastEiaVal::Num(v))
            }
            fn visit_borrowed_str<E: serde::de::Error>(
                self,
                v: &'de str,
            ) -> Result<Self::Value, E> {
                Ok(FastEiaVal::Str(v))
            }
            fn visit_str<E: serde::de::Error>(self, _v: &str) -> Result<Self::Value, E> {
                // Force fallback to DOM path for escaped strings.
                Err(E::custom("escaped string"))
            }
        }
        deserializer.deserialize_any(Vis)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EiaTotal<'a> {
    Num(u64),
    Str(&'a str),
}

#[derive(Deserialize)]
struct EiaMetaEnvelope<'a> {
    #[serde(default)]
    error: Option<EiaErrorField<'a>>,
    #[serde(default, borrow)]
    response: Option<EiaMetaResponse<'a>>,
}

#[derive(Deserialize)]
struct EiaMetaResponse<'a> {
    #[serde(default, borrow)]
    facets: Vec<EiaFacetEntry<'a>>,
}

#[derive(Deserialize)]
struct EiaFacetEntry<'a> {
    id: &'a str,
}

fn map_eia_error(err: &EiaErrorField<'_>) -> ProviderError {
    match err {
        EiaErrorField::Str(_) => ProviderError::parse(PROVIDER, "eia error"),
        EiaErrorField::Object(obj) => match obj.code.unwrap_or("") {
            "OVER_RATE_LIMIT" => ProviderError::Throttled {
                host: EIA_HOST.to_owned(),
                retry_after: Duration::from_secs(3600),
            },
            "API_KEY_INVALID" | "API_KEY_MISSING" | "API_KEY_DISABLED" => {
                ProviderError::InvalidConfig("EIA api_key rejected".into())
            }
            // Spec deviation (SPEC-0034 §4.11.1 item 6 vs §7 `eia_error_codes`): §4.11.1
            // writes `^[A-Z_]{1,40}$`, while §7 requires code `X1` -> `Parse("eia error X1")`.
            // Digits are allowed here (`^[A-Z0-9_]{1,40}$`) so §7 passes while still rejecting
            // arbitrary message text or keys.
            other
                if !other.is_empty()
                    && other.len() <= 40
                    && other
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') =>
            {
                ProviderError::parse(PROVIDER, format!("eia error {other}"))
            }
            _ => ProviderError::parse(PROVIDER, "eia error"),
        },
    }
}

fn parse_eia_frequency(raw: &str) -> Result<UsFrequency, ProviderError> {
    match raw {
        "daily" => Ok(UsFrequency::D),
        "weekly" => Ok(UsFrequency::W),
        "monthly" => Ok(UsFrequency::M),
        "quarterly" => Ok(UsFrequency::Q),
        "annual" => Ok(UsFrequency::A),
        _ => Err(ProviderError::parse(
            PROVIDER,
            "unsupported or missing EIA frequency",
        )),
    }
}

fn parse_eia_api_period(freq: UsFrequency, raw: &str) -> Result<Date, ProviderError> {
    match freq {
        UsFrequency::D => parse_ymd_dashed(PROVIDER, raw),
        UsFrequency::W => iso_week_monday(parse_ymd_dashed(PROVIDER, raw)?),
        UsFrequency::M => parse_ym_dashed(PROVIDER, raw),
        UsFrequency::Q => parse_yq_dashed(PROVIDER, raw),
        UsFrequency::A => parse_year_only(PROVIDER, raw),
        UsFrequency::S => Err(ProviderError::parse(
            PROVIDER,
            "semiannual frequency unsupported by EIA API",
        )),
    }
}

fn detect_value_and_unit_columns(
    rows: &[sonic_rs::Value],
) -> Result<(String, Option<String>), ProviderError> {
    if rows.is_empty() {
        return Ok(("value".to_owned(), None));
    }
    let all_have_value = rows
        .iter()
        .all(|v| v.as_object().is_some_and(|o| o.contains_key(&"value")));
    if all_have_value {
        let first_obj = rows[0]
            .as_object()
            .ok_or_else(|| ProviderError::parse(PROVIDER, "EIA data row must be an object"))?;
        let unit_col = if first_obj.contains_key(&"units") {
            Some("units".to_owned())
        } else if first_obj.contains_key(&"value-units") {
            Some("value-units".to_owned())
        } else {
            None
        };
        return Ok(("value".to_owned(), unit_col));
    }

    // Otherwise: single column `c` for which rows carry a `<c>-units` field (§4.11.1 item 2).
    let first_obj = rows[0]
        .as_object()
        .ok_or_else(|| ProviderError::parse(PROVIDER, "EIA data row must be an object"))?;
    let mut candidates: Vec<&str> = Vec::new();
    for (k, _) in first_obj.iter() {
        if let Some(col) = k.strip_suffix("-units") {
            if !col.is_empty() && first_obj.contains_key(&col) {
                candidates.push(col);
            }
        }
    }
    if candidates.len() != 1 {
        return Err(ProviderError::parse(
            PROVIDER,
            "cannot uniquely identify EIA value column",
        ));
    }
    let col = candidates[0];
    let unit_key = format!("{col}-units");
    let all_carry = rows.iter().all(|v| {
        v.as_object()
            .is_some_and(|o| o.contains_key(&col) && o.contains_key(&unit_key.as_str()))
    });
    if !all_carry {
        return Err(ProviderError::parse(
            PROVIDER,
            "EIA value column absent on some rows",
        ));
    }
    Ok((col.to_owned(), Some(unit_key)))
}

fn is_valid_facet_id(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Validates `request.command` before retaining it in metadata provenance notes:
/// must start with `/v2/`, be at most 256 bytes, and contain no `?`, `=`, `&`, whitespace
/// or control characters (preventing query/secret smuggling into persisted notes).
fn is_valid_command(cmd: &str) -> bool {
    cmd.starts_with("/v2/")
        && cmd.len() <= 256
        && !cmd.bytes().any(|b| {
            matches!(b, b'?' | b'=' | b'&') || b.is_ascii_whitespace() || b.is_ascii_control()
        })
}

/// Pure EIA API page parser used by the connector, tests and §5 benchmarks (§4.1, §4.11.1).
pub fn parse_page(
    body: &[u8],
    key: &EiaKey,
    d: &mut UsDiagnostics,
) -> Result<EiaPage, ProviderError> {
    let env: EiaEnvelope<'_> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid EIA JSON payload"))?;

    if let Some(err) = &env.error {
        return Err(map_eia_error(err));
    }

    let response = env
        .response
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing EIA response object"))?;

    if let Some(w) = &response.warning {
        let non_empty = match w.as_str() {
            Some(s) => !s.trim().is_empty(),
            None => !w.is_null(),
        };
        if non_empty {
            d.non_fatal_messages = d.non_fatal_messages.saturating_add(1);
        }
    }

    let total = match response.total {
        Some(EiaTotal::Num(n)) => n,
        Some(EiaTotal::Str(s)) => s
            .trim()
            .parse::<u64>()
            .map_err(|_| ProviderError::parse(PROVIDER, "invalid EIA response.total"))?,
        None => {
            return Err(ProviderError::parse(PROVIDER, "missing EIA response.total"));
        }
    };

    let freq_raw = response
        .frequency
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing EIA response.frequency"))?;
    let freq = parse_eia_frequency(freq_raw)?;
    if freq != key.frequency {
        return Err(ProviderError::parse(
            PROVIDER,
            "EIA response.frequency disagrees with series id suffix",
        ));
    }

    let route = env
        .request
        .as_ref()
        .and_then(|r| r.route)
        .filter(|r| is_valid_route(r))
        .map(str::to_owned);
    let command = env
        .request
        .as_ref()
        .and_then(|r| r.command)
        .filter(|c| is_valid_command(c))
        .map(str::to_owned);

    let data_raw = match &response.data {
        Some(lazy) => lazy.as_raw_str(),
        None => "[]",
    };

    // Fast path: standard `value` + `units` pages with no facet tracking needed.
    if let Ok(fast_rows) = sonic_rs::from_str::<Vec<FastEiaRow<'_>>>(data_raw) {
        if fast_rows.is_empty() || (fast_rows.len() as u64) >= total {
            let mut rows: Vec<UsRow> = Vec::with_capacity(fast_rows.len());
            let mut prev_date: Option<Date> = None;
            let mut monotonic: Option<bool> = None; // Some(true)=asc, Some(false)=desc
            let mut seen_fallback: Option<HashSet<Date>> = None;
            let mut unit: Option<String> = None;

            for item in &fast_rows {
                d.rows_in = d.rows_in.saturating_add(1);
                let obs_date = parse_eia_api_period(freq, item.period)?;
                if let Some(ref mut set) = seen_fallback {
                    if !set.insert(obs_date) {
                        return Err(ProviderError::parse(
                            PROVIDER,
                            "duplicate EIA observation date in page",
                        ));
                    }
                } else if let Some(prev) = prev_date {
                    if obs_date == prev {
                        return Err(ProviderError::parse(
                            PROVIDER,
                            "duplicate EIA observation date in page",
                        ));
                    }
                    let is_asc = obs_date > prev;
                    match monotonic {
                        None => monotonic = Some(is_asc),
                        Some(dir) if dir == is_asc => {}
                        Some(_) => {
                            let mut set: HashSet<Date> = HashSet::with_capacity(fast_rows.len());
                            for r in &rows {
                                set.insert(r.observation_date);
                            }
                            if !set.insert(obs_date) {
                                return Err(ProviderError::parse(
                                    PROVIDER,
                                    "duplicate EIA observation date in page",
                                ));
                            }
                            seen_fallback = Some(set);
                        }
                    }
                }
                prev_date = Some(obs_date);

                let value = match item.value {
                    FastEiaVal::Null => {
                        record_eia_null(d);
                        None
                    }
                    FastEiaVal::Num(f) => parse_eia_num_value(f)?,
                    FastEiaVal::Str(s) => parse_eia_str_value(s, d)?,
                };
                if unit.is_none() {
                    if let Some(u) = item.units.or(item.value_units) {
                        let trimmed = u.trim();
                        if !trimmed.is_empty() {
                            unit = Some(trimmed.to_owned());
                        }
                    }
                }
                rows.push(UsRow {
                    observation_date: obs_date,
                    period_label: item.period.to_owned(),
                    value,
                    is_preliminary: false,
                    pub_key: None,
                });
            }

            return Ok(EiaPage {
                rows,
                total,
                frequency_raw: freq_raw.to_owned(),
                value_column: if fast_rows.is_empty() {
                    None
                } else {
                    Some("value".to_owned())
                },
                unit,
                route,
                command,
                common_facets: HashMap::new(),
            });
        }
    }

    let data_vals: Vec<sonic_rs::Value> = sonic_rs::from_str(data_raw)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid EIA response.data array"))?;

    let (val_col, unit_col) = detect_value_and_unit_columns(&data_vals)?;
    let mut rows = Vec::with_capacity(data_vals.len());
    let mut seen_dates: HashSet<Date> = HashSet::with_capacity(data_vals.len());
    let mut unit: Option<String> = None;

    // Track common string values for potential facet columns only if paging might be needed.
    let track_facets = (data_vals.len() as u64) < total && !data_vals.is_empty();
    let mut common_facets: HashMap<String, Option<String>> = HashMap::new();
    let mut first_row_facets_seeded = false;

    for item in &data_vals {
        let obj = item
            .as_object()
            .ok_or_else(|| ProviderError::parse(PROVIDER, "EIA data row must be an object"))?;
        d.rows_in = d.rows_in.saturating_add(1);

        let period_str = obj
            .get(&"period")
            .and_then(JsonValueTrait::as_str)
            .ok_or_else(|| ProviderError::parse(PROVIDER, "missing EIA row period"))?;
        let obs_date = parse_eia_api_period(freq, period_str)?;
        if !seen_dates.insert(obs_date) {
            return Err(ProviderError::parse(
                PROVIDER,
                "duplicate EIA observation date in page",
            ));
        }

        let val_json = obj
            .get(&val_col.as_str())
            .ok_or_else(|| ProviderError::parse(PROVIDER, "missing EIA row value column"))?;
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
                "unexpected EIA value JSON type",
            ));
        };

        if unit.is_none() {
            if let Some(uc) = unit_col.as_deref() {
                if let Some(u_str) = obj.get(&uc).and_then(JsonValueTrait::as_str) {
                    if !u_str.trim().is_empty() {
                        unit = Some(u_str.trim().to_owned());
                    }
                }
            }
        }

        if track_facets {
            if !first_row_facets_seeded {
                for (k, v) in obj.iter() {
                    if k != "period" && k != val_col.as_str() && unit_col.as_deref() != Some(k) {
                        common_facets.insert(k.to_owned(), v.as_str().map(str::to_owned));
                    }
                }
                first_row_facets_seeded = true;
            } else {
                for (k, cur) in &mut common_facets {
                    if let Some(expected) = cur.as_deref() {
                        let actual = obj.get(&k.as_str()).and_then(JsonValueTrait::as_str);
                        if actual != Some(expected) {
                            *cur = None;
                        }
                    }
                }
            }
        }

        rows.push(UsRow {
            observation_date: obs_date,
            period_label: period_str.to_owned(),
            value,
            is_preliminary: false,
            pub_key: None,
        });
    }

    Ok(EiaPage {
        rows,
        total,
        frequency_raw: freq_raw.to_owned(),
        value_column: if data_vals.is_empty() {
            None
        } else {
            Some(val_col)
        },
        unit,
        route,
        command,
        common_facets,
    })
}

fn parse_route_facets(body: &[u8]) -> Result<Vec<String>, ProviderError> {
    let env: EiaMetaEnvelope<'_> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid EIA route metadata JSON"))?;
    if let Some(err) = &env.error {
        return Err(map_eia_error(err));
    }
    let resp = env
        .response
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing EIA metadata response"))?;
    if resp.facets.is_empty() {
        return Err(ProviderError::parse(
            PROVIDER,
            "EIA route metadata returned no facets",
        ));
    }
    let mut ids = Vec::with_capacity(resp.facets.len());
    for f in resp.facets {
        if !is_valid_facet_id(f.id) {
            return Err(ProviderError::parse(PROVIDER, "invalid EIA facet id"));
        }
        ids.push(f.id.to_owned());
    }
    Ok(ids)
}

/// Computes the EIA attribution month on the API path (§4.5.4).
fn api_attribution_month(
    observations: &[MacroObservation],
    accessed_at: Timestamp,
) -> (String, bool) {
    let newest_official = observations
        .iter()
        .filter(|o| {
            o.vintage_id
                .as_str()
                .split_once('-')
                .is_some_and(|(tag, _)| tag.ends_with(".l") || tag.ends_with(".f"))
        })
        .map(|o| o.known_at)
        .max();
    match newest_official {
        Some(ts) => (format_ny_month_year(ts), false),
        None => (format_utc_month_year(accessed_at), true),
    }
}

/// TET vendor query for EIA (contains no secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EiaQuery {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// Parsed EIA key.
    pub key: EiaKey,
    /// Optional inclusive observation start filter.
    pub start: Option<Date>,
    /// Optional inclusive observation end filter.
    pub end: Option<Date>,
    /// Mandatory knowledge cutoff.
    pub as_of: Timestamp,
}

/// Parsed EIA payload for the TET path. Raw bodies are dropped immediately during
/// `extract_raw` so echoed `api_key` parameters are never retained (Rule S5, §4.6).
#[derive(Clone)]
pub struct EiaPayload {
    /// Originating query.
    pub query: EiaQuery,
    /// Parsed rows sorted ascending and filtered to `[start, end]`.
    pub rows: Vec<UsRow>,
    /// Diagnostics collected during parsing.
    pub diagnostics: UsDiagnostics,
    /// Completion instant of the last HTTP call.
    pub captured_at: Timestamp,
}

impl fmt::Debug for EiaPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EiaPayload")
            .field("series_id", &self.query.series_id)
            .field("rows", &self.rows.len())
            .field("captured_at", &self.captured_at)
            .finish()
    }
}

#[derive(Debug, Default)]
struct BulkDatasetCache {
    last_updated: String,
    series: HashMap<String, Option<(Vec<UsRow>, bulk::BulkSeriesMeta)>>,
}

/// EIA API v2 and keyless bulk connector (§4.11).
#[derive(Clone)]
pub struct Eia {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    config: EiaConfig,
    releases: Arc<dyn ReleaseSource>,
    clock: Arc<dyn Clock>,
    bulk_cache: Arc<Mutex<HashMap<String, BulkDatasetCache>>>,
}

impl fmt::Debug for Eia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Eia")
            .field("id", &self.id)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl Eia {
    /// Creates an EIA connector (§4.1, §4.11). Refuses the demo key with `InvalidConfig`.
    pub fn new(
        gateway: Arc<HttpGateway>,
        config: EiaConfig,
        releases: Arc<dyn ReleaseSource>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, ProviderError> {
        if let Some(key) = &config.api_key {
            let trimmed = key.expose().trim();
            if trimmed.eq_ignore_ascii_case(REFUSED_EIA_KEY) {
                return Err(ProviderError::InvalidConfig(
                    "EIA demo key is not supported".into(),
                ));
            }
            if trimmed.is_empty() {
                return Err(ProviderError::InvalidConfig(
                    "EIA api_key must not be empty".into(),
                ));
            }
        }
        Ok(Self {
            manifest: parse_manifest(PROVIDER_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            config,
            releases,
            clock,
            bulk_cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    fn api_auth(&self) -> Result<Auth, ProviderError> {
        let key = self.config.api_key.as_ref().ok_or_else(|| {
            ProviderError::Unsupported("EIA API requests require a configured api_key".into())
        })?;
        Ok(Auth::Query {
            name: "api_key",
            value: key.clone(),
        })
    }

    pub(crate) fn discovery_request(&self, key: &EiaKey) -> Result<GatewayRequest, ProviderError> {
        let auth = self.api_auth()?;
        let discovery_url = format!("{API_BASE}/seriesid/{}", key.series_id);
        Ok(GatewayRequest::new(PROVIDER, &discovery_url)?.with_auth(auth))
    }

    async fn fetch_series_api(
        &self,
        key: &EiaKey,
        start: Option<Date>,
        end: Option<Date>,
        diagnostics: &mut UsDiagnostics,
    ) -> Result<
        (
            Vec<UsRow>,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
        ),
        ProviderError,
    > {
        let auth = self.api_auth()?;
        let discovery_url = format!("{API_BASE}/seriesid/{}", key.series_id);
        let req1 = self.discovery_request(key)?;
        let resp1 = self.gateway.get(&req1).await?;
        let page1 = parse_page(&resp1.body, key, diagnostics)?;
        drop(resp1);

        let route = page1.route.clone();
        let command = page1.command.clone();
        let mut unit = page1.unit.clone();
        let source_endpoint = match &route {
            Some(r) => format!("{API_BASE}/{r}/data/"),
            None => discovery_url,
        };

        let mut rows = if (page1.rows.len() as u64) >= page1.total {
            page1.rows
        } else {
            // Paged path (§4.11.1 step 4): discard call-1 rows, resolve facets via metadata route.
            let Some(ref valid_route) = route else {
                return Err(ProviderError::parse(
                    PROVIDER,
                    "eia: series exceeds one page and the route is unknown",
                ));
            };
            let val_col = page1.value_column.ok_or_else(|| {
                ProviderError::parse(PROVIDER, "EIA discovery page returned no rows for paging")
            })?;

            // Call 2: route metadata (key only).
            let meta_url = format!("{API_BASE}/{valid_route}/");
            let req2 = GatewayRequest::new(PROVIDER, &meta_url)?.with_auth(auth.clone());
            let resp2 = self.gateway.get(&req2).await?;
            let facet_ids = parse_route_facets(&resp2.body)?;
            drop(resp2);

            let mut facet_pairs: Vec<(String, String)> = Vec::with_capacity(facet_ids.len());
            for f in facet_ids {
                let common_val = page1
                    .common_facets
                    .get(&f)
                    .and_then(|opt| opt.as_ref())
                    .ok_or_else(|| {
                        ProviderError::parse(
                            PROVIDER,
                            format!("eia: facet {f} does not identify one series"),
                        )
                    })?;
                facet_pairs.push((f, common_val.clone()));
            }

            // Calls 3...: documented data route with exact query parameter order.
            let data_url = format!("{API_BASE}/{valid_route}/data/");
            // Cap initial pre-allocation at PAGE_ROWS instead of trusting server-supplied `total`.
            let mut all_rows = Vec::with_capacity(page1.total.min(u64::from(PAGE_ROWS)) as usize);
            let mut seen_dates: HashSet<Date> = HashSet::new();
            let mut offset: u64 = 0;

            while (all_rows.len() as u64) < page1.total {
                let mut req = GatewayRequest::new(PROVIDER, &data_url)?
                    .with_query("frequency", &page1.frequency_raw)
                    .with_query("data[0]", &val_col);
                for (f, v) in &facet_pairs {
                    req = req.with_query(&format!("facets[{f}][]"), v);
                }
                req = req
                    .with_query("sort[0][column]", "period")
                    .with_query("sort[0][direction]", "asc")
                    .with_query("offset", offset.to_string())
                    .with_query("length", PAGE_ROWS.to_string())
                    .with_auth(auth.clone());

                let resp = self.gateway.get(&req).await?;
                let page = parse_page(&resp.body, key, diagnostics)?;
                drop(resp);

                if page.total != page1.total {
                    return Err(ProviderError::parse(
                        PROVIDER,
                        "eia: facet resolution mismatch",
                    ));
                }
                if page.rows.is_empty() {
                    return Err(ProviderError::parse(
                        PROVIDER,
                        "EIA data route returned empty page before total reached",
                    ));
                }
                if unit.is_none() {
                    unit = page.unit;
                }
                let page_len = page.rows.len() as u64;
                for r in page.rows {
                    if !seen_dates.insert(r.observation_date) {
                        return Err(ProviderError::parse(
                            PROVIDER,
                            "duplicate EIA observation date across pages",
                        ));
                    }
                    all_rows.push(r);
                }
                offset = offset.saturating_add(page_len);
            }
            all_rows
        };

        rows.sort_by_key(|r| r.observation_date);
        rows.retain(|r| {
            start.is_none_or(|s| r.observation_date >= s)
                && end.is_none_or(|e| r.observation_date <= e)
        });

        Ok((rows, unit, route, command, source_endpoint))
    }

    async fn fetch_many_bulk(
        &self,
        keys: &[EiaKey],
        start: Option<Date>,
        end: Option<Date>,
        as_of: Timestamp,
    ) -> Result<UsFetchOutput, ProviderError> {
        if !self.config.allow_bulk {
            return Err(ProviderError::Unsupported(
                "EIA bulk path is disabled (allow_bulk = false)".into(),
            ));
        }

        // Validate every key's dataset prefix before any transport call (§4.11.3).
        let mut by_dataset: HashMap<&'static str, Vec<&EiaKey>> = HashMap::new();
        for k in keys {
            let prefix = k.series_id.split('.').next().unwrap_or("");
            let ds = validate_bulk_dataset(prefix)?;
            by_dataset.entry(ds).or_default().push(k);
        }

        let manifest_url = format!("{BULK_BASE}/manifest.txt");
        let manifest_req = GatewayRequest::new(PROVIDER, &manifest_url)?;
        let manifest_resp = self.gateway.get(&manifest_req).await?;
        let manifest = parse_bulk_manifest(&manifest_resp.body)?;
        drop(manifest_resp);

        let mut diagnostics = UsDiagnostics::default();
        let mut per_series: HashMap<String, (Vec<UsRow>, bulk::BulkSeriesMeta)> = HashMap::new();

        for (ds, ds_keys) in by_dataset {
            let entry = verified_manifest_entry(&manifest, ds)?;

            // Only skip the zip download when `last_updated` is unchanged AND every
            // requested series for this dataset is already present in the dataset cache.
            let mut cached_hits: Option<HashMap<String, (Vec<UsRow>, bulk::BulkSeriesMeta)>> = None;
            {
                let guard = self
                    .bulk_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(ds_cache) = guard.get(ds) {
                    if !bulk_needed(Some(ds_cache.last_updated.as_str()), entry)
                        && ds_keys
                            .iter()
                            .all(|k| ds_cache.series.contains_key(&k.series_id))
                    {
                        let mut hits = HashMap::with_capacity(ds_keys.len());
                        for k in &ds_keys {
                            if let Some(Some((rows, meta))) = ds_cache.series.get(&k.series_id) {
                                hits.insert(k.series_id.clone(), (rows.clone(), meta.clone()));
                            }
                        }
                        cached_hits = Some(hits);
                    }
                }
            }

            if let Some(hits) = cached_hits {
                per_series.extend(hits);
                continue;
            }

            let zip_req = GatewayRequest::new(PROVIDER, &entry.access_url)?;
            let zip_resp = self.gateway.get(&zip_req).await?;
            let zip_body = zip_resp.body;
            let owned_keys: Vec<EiaKey> = ds_keys.iter().map(|k| (*k).clone()).collect();
            let last_updated_owned = entry.last_updated.clone();
            let (parsed, task_diag) = tokio::task::spawn_blocking(move || {
                let mut local_diag = UsDiagnostics::default();
                let res = parse_bulk_zip(
                    &zip_body,
                    &owned_keys,
                    Some(last_updated_owned.as_str()),
                    &mut local_diag,
                )?;
                Ok::<_, ProviderError>((res, local_diag))
            })
            .await
            .map_err(|_| ProviderError::parse(PROVIDER, "EIA bulk parse worker failed"))??;

            // Merge task diagnostics into caller diagnostics.
            diagnostics.rows_in = diagnostics.rows_in.saturating_add(task_diag.rows_in);
            for (marker, count) in task_diag.missing {
                *diagnostics.missing.entry(marker).or_insert(0) += count;
            }

            {
                let mut guard = self
                    .bulk_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let ds_cache = guard.entry(ds.to_owned()).or_default();
                if ds_cache.last_updated != entry.last_updated {
                    ds_cache.last_updated = entry.last_updated.clone();
                    ds_cache.series.clear();
                }
                for k in &ds_keys {
                    let entry_val = parsed.get(&k.series_id).cloned();
                    ds_cache.series.insert(k.series_id.clone(), entry_val);
                }
            }
            per_series.extend(parsed);
        }

        let captured_at = self.clock.now();
        let mut all_observations = Vec::new();
        let mut all_meta = Vec::with_capacity(keys.len());
        let mut primary_capture: Option<UsCapture> = None;

        for key in keys {
            let canonical_id = format_series_id(&UsSeriesKey::Eia(key.clone()))?;
            let (mut rows, bmeta) = per_series.remove(&key.series_id).unwrap_or_else(|| {
                (
                    Vec::new(),
                    bulk::BulkSeriesMeta {
                        label: key.series_id.clone(),
                        unit: None,
                        redistribution: catalog::classify_bulk_redistribution(&key.series_id, None),
                        attribution_month: None,
                    },
                )
            });
            rows.retain(|r| {
                start.is_none_or(|s| r.observation_date >= s)
                    && end.is_none_or(|e| r.observation_date <= e)
            });

            let programs: Vec<_> = program_for(&key.series_id).into_iter().collect();
            let collected = collect_releases(
                self.releases.as_ref(),
                PROVIDER,
                RevisionClass::Revisable,
                &programs,
                captured_at,
                None,
                &mut diagnostics,
            );
            let ctx = EvidenceCtx {
                provider_id: PROVIDER,
                class: RevisionClass::Revisable,
                programs: &programs,
                releases: &collected.events,
                pending: &collected.pending,
                max_gap: collected.max_gap,
            };
            let cap = UsCapture {
                series_id: canonical_id.clone(),
                captured_at,
                rows,
            };
            let deltas = fold_us_capture(&[], &cap, &ctx, &mut diagnostics)?;
            let mut obs = observations_from_deltas(&deltas, &self.id)?;
            obs.retain(|o| o.is_visible_as_of(as_of));
            all_observations.extend(obs);

            let mut notes = Vec::new();
            let month_str = match bmeta.attribution_month {
                Some(m) => m,
                None => {
                    notes.push(MetaNote::AttributionMonthIsAccessMonth);
                    format_utc_month_year(captured_at)
                }
            };
            let ds_prefix = key.series_id.split('.').next().unwrap_or("PET");
            all_meta.push(UsSeriesMeta {
                series_id: canonical_id,
                provider: self.id.clone(),
                label: bmeta.label,
                unit: bmeta.unit,
                unit_mult: None,
                frequency: key.frequency,
                seasonal: Seasonal::Unknown,
                programs,
                revision_class: RevisionClass::Revisable,
                redistribution: bmeta.redistribution,
                attribution: eia_attribution(&month_str),
                notice: None,
                derived: false,
                notes,
                source_endpoint: format!("{BULK_BASE}/{ds_prefix}.zip"),
            });

            if primary_capture.is_none() {
                primary_capture = Some(cap);
            }
        }

        let capture = primary_capture.unwrap_or_else(|| UsCapture {
            series_id: format_series_id(&UsSeriesKey::Eia(keys[0].clone())).unwrap_or_else(|_| {
                SeriesId::new("eia:EMPTY.A").unwrap_or_else(|_| unreachable!())
            }),
            captured_at,
            rows: Vec::new(),
        });

        Ok(UsFetchOutput {
            observations: all_observations,
            capture,
            meta: all_meta,
            diagnostics,
            accessed_at: captured_at,
        })
    }

    /// Fetches one or more EIA series (API v2 when `api_key` is set; bulk when keyless and `allow_bulk`).
    pub async fn fetch_many(
        &self,
        ids: &[SeriesId],
        start: Option<Date>,
        end: Option<Date>,
        as_of: Timestamp,
    ) -> Result<UsFetchOutput, ProviderError> {
        if ids.is_empty() {
            return Err(ProviderError::Unsupported(
                "EIA fetch_many requires at least one series id".into(),
            ));
        }
        if let (Some(s), Some(e)) = (start, end) {
            if s > e {
                return Err(ProviderError::Unsupported("start after end".into()));
            }
        }
        let mut keys = Vec::with_capacity(ids.len());
        for id in ids {
            keys.push(parse_eia_id(id)?);
        }

        if self.config.api_key.is_none() {
            return self.fetch_many_bulk(&keys, start, end, as_of).await;
        }

        let mut diagnostics = UsDiagnostics::default();
        let mut fetched = Vec::with_capacity(keys.len());
        for key in &keys {
            let res = self
                .fetch_series_api(key, start, end, &mut diagnostics)
                .await?;
            fetched.push(res);
        }

        let captured_at = self.clock.now();
        let mut all_observations = Vec::new();
        let mut all_meta = Vec::with_capacity(keys.len());
        let mut primary_capture: Option<UsCapture> = None;

        for (key, (rows, unit, route, command, source_endpoint)) in keys.iter().zip(fetched) {
            let canonical_id = format_series_id(&UsSeriesKey::Eia(key.clone()))?;
            let programs: Vec<_> = program_for(&key.series_id).into_iter().collect();
            let collected = collect_releases(
                self.releases.as_ref(),
                PROVIDER,
                RevisionClass::Revisable,
                &programs,
                captured_at,
                None,
                &mut diagnostics,
            );
            let ctx = EvidenceCtx {
                provider_id: PROVIDER,
                class: RevisionClass::Revisable,
                programs: &programs,
                releases: &collected.events,
                pending: &collected.pending,
                max_gap: collected.max_gap,
            };
            let cap = UsCapture {
                series_id: canonical_id.clone(),
                captured_at,
                rows,
            };
            let deltas = fold_us_capture(&[], &cap, &ctx, &mut diagnostics)?;
            let mut obs = observations_from_deltas(&deltas, &self.id)?;
            obs.retain(|o| o.is_visible_as_of(as_of));

            let (month_str, is_fallback) = api_attribution_month(&obs, captured_at);
            let mut notes = Vec::new();
            if is_fallback {
                notes.push(MetaNote::AttributionMonthIsAccessMonth);
            }
            if let Some(r) = &route {
                notes.push(MetaNote::EiaRoute(r.clone()));
            }
            if let Some(c) = &command {
                notes.push(MetaNote::EiaCommand(c.clone()));
            }

            let redistribution = classify_api_redistribution(&key.series_id, route.as_deref());
            all_observations.extend(obs);
            all_meta.push(UsSeriesMeta {
                series_id: canonical_id,
                provider: self.id.clone(),
                label: key.series_id.clone(),
                unit,
                unit_mult: None,
                frequency: key.frequency,
                seasonal: Seasonal::Unknown,
                programs,
                revision_class: RevisionClass::Revisable,
                redistribution,
                attribution: eia_attribution(&month_str),
                notice: None,
                derived: false,
                notes,
                source_endpoint,
            });

            if primary_capture.is_none() {
                primary_capture = Some(cap);
            }
        }

        let capture = primary_capture.unwrap_or_else(|| UsCapture {
            series_id: ids[0].clone(),
            captured_at,
            rows: Vec::new(),
        });

        Ok(UsFetchOutput {
            observations: all_observations,
            capture,
            meta: all_meta,
            diagnostics,
            accessed_at: captured_at,
        })
    }
}

impl DataProvider for Eia {
    type VendorQuery = EiaQuery;
    type RawPayload = EiaPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(
                ProviderError::Unsupported("eia serves macro:pit:<SERIES> only".into()).into(),
            );
        };
        let key = parse_eia_id(series_id)?;
        if let (Some(s), Some(e)) = (req.start, req.end) {
            if s > e {
                return Err(ProviderError::Unsupported("start after end".into()).into());
            }
        }
        Ok(EiaQuery {
            series_id: series_id.clone(),
            key,
            start: req.start,
            end: req.end,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let out = self
            .fetch_many(
                std::slice::from_ref(&query.series_id),
                query.start,
                query.end,
                query.as_of,
            )
            .await?;
        Ok(EiaPayload {
            query: query.clone(),
            rows: out.capture.rows,
            diagnostics: out.diagnostics,
            captured_at: out.accessed_at,
        })
    }

    fn transform_data(
        &self,
        mut raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let programs: Vec<_> = program_for(&raw.query.key.series_id).into_iter().collect();
        let collected = collect_releases(
            self.releases.as_ref(),
            PROVIDER,
            RevisionClass::Revisable,
            &programs,
            raw.captured_at,
            None,
            &mut raw.diagnostics,
        );
        let ctx = EvidenceCtx {
            provider_id: PROVIDER,
            class: RevisionClass::Revisable,
            programs: &programs,
            releases: &collected.events,
            pending: &collected.pending,
            max_gap: collected.max_gap,
        };
        let cap = UsCapture {
            series_id: raw.query.series_id,
            captured_at: raw.captured_at,
            rows: raw.rows,
        };
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut raw.diagnostics)?;
        let mut obs = observations_from_deltas(&deltas, &self.id)?;
        obs.retain(|o| o.is_visible_as_of(raw.query.as_of));
        Ok(ProviderOutput::MacroObservations(obs))
    }
}
