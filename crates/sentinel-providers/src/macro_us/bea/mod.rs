//! BEA Data API connector for `NIPA` and `NIUnderlyingDetail` (SPEC-0034 §4.8).
//!
//! Routes every request through [`HttpGateway`] with `Auth::Query { name: "UserID" }`,
//! enforces [`BeaGuard`] locally, and treats raw response bodies as secret-bearing
//! (BEA echoes `USERID` in `BEAAPI.Request.RequestParam`, which is never read or kept).

pub mod catalog;
pub mod guard;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, SeriesId,
};
use serde::Deserialize;

use self::catalog::BEA_PROGRAMS;
pub use self::guard::{BeaGuard, BEA_MAX_BYTES_PER_MIN, BEA_MAX_ERRORS_PER_MIN};
use crate::error::ProviderError;
use crate::global::time::new_york_tz;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::macro_us::common::attribution::{EvidenceCtx, RevisionClass};
use crate::macro_us::common::capture::{UsCapture, UsFetchOutput, UsRow};
use crate::macro_us::common::fold::{fold_us_capture, observations_from_deltas};
use crate::macro_us::common::ids::{
    format_series_id, parse_bea_id, BeaDataset, BeaFrequency, BeaKey, UsSeriesKey,
};
use crate::macro_us::common::meta::{
    bea_attribution, MetaNote, RedistributionClass, Seasonal, UsDiagnostics, UsSeriesMeta,
    BEA_NOTICE,
};
use crate::macro_us::common::period::{
    annual_start, month_start, parse_digits_i16, parse_digits_u8, quarter_start,
};
use crate::macro_us::common::release::{collect_releases, ReleaseSource};
use crate::macro_us::common::value::parse_bea_value;
use crate::manifest::parse_manifest;
use crate::official::clock::Clock;
use crate::official::common::provider_id;
use crate::vintage::values_equal;

const PROVIDER: &str = "bea";
const BEA_HOST: &str = "apps.bea.gov";

/// BEA Data API endpoint (§4.8).
pub const URL: &str = "https://apps.bea.gov/api/data";
/// Maximum years per `GetData` request (`Year=ALL` and `Year=X` are never sent).
pub const YEARS_PER_CALL: usize = 10;

/// Embedded `bea/provider.toml` manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");

// Only `BEAAPI.Error` and `BEAAPI.Results` are deserialized. `BEAAPI.Request` (which
// echoes `USERID`) is never read (Rule S5, §4.6).
#[derive(Deserialize)]
struct BeaRoot<'a> {
    #[serde(rename = "BEAAPI", borrow)]
    beaapi: BeaApi<'a>,
}

#[derive(Deserialize)]
struct BeaApi<'a> {
    #[serde(rename = "Error", default, borrow)]
    error: Option<BeaErrorField<'a>>,
    #[serde(rename = "Results", default, borrow)]
    results: Option<BeaResults<'a>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BeaErrorField<'a> {
    #[serde(borrow)]
    One(BeaErrorObj<'a>),
    #[serde(borrow)]
    Many(Vec<BeaErrorObj<'a>>),
}

#[derive(Deserialize)]
struct BeaErrorObj<'a> {
    #[serde(rename = "APIErrorCode", default, borrow)]
    code: Option<BeaCodeVal<'a>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BeaCodeVal<'a> {
    Str(&'a str),
    Num(i64),
}

#[derive(Deserialize)]
struct BeaResults<'a> {
    #[serde(rename = "Error", default, borrow)]
    error: Option<BeaErrorField<'a>>,
    #[serde(rename = "Data", default, borrow)]
    data: Option<BeaDataField<'a>>,
    #[serde(rename = "Notes", default, borrow)]
    notes: Option<Vec<BeaNoteObj<'a>>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BeaDataField<'a> {
    #[serde(borrow)]
    Many(Vec<BeaDataRow<'a>>),
    #[serde(borrow)]
    One(Box<BeaDataRow<'a>>),
}

#[derive(Deserialize)]
struct BeaDataRow<'a> {
    #[serde(rename = "SeriesCode", default)]
    series_code: &'a str,
    #[serde(rename = "LineDescription", default)]
    line_description: &'a str,
    #[serde(rename = "TimePeriod", default)]
    time_period: &'a str,
    #[serde(rename = "METRIC_NAME", default)]
    metric_name: &'a str,
    #[serde(rename = "CL_UNIT", default)]
    cl_unit: &'a str,
    #[serde(rename = "UNIT_MULT", default)]
    unit_mult: &'a str,
    #[serde(rename = "DataValue", default)]
    data_value: &'a str,
    #[serde(rename = "NoteRef", default)]
    note_ref: &'a str,
}

#[derive(Deserialize)]
struct BeaNoteObj<'a> {
    #[serde(rename = "NoteRef", default)]
    note_ref: &'a str,
    #[serde(rename = "NoteText", default)]
    note_text: &'a str,
}

fn map_bea_error(err_field: &BeaErrorField<'_>) -> ProviderError {
    let first = match err_field {
        BeaErrorField::One(obj) => Some(obj),
        BeaErrorField::Many(list) => list.first(),
    };
    let code_str = first
        .and_then(|o| o.code.as_ref())
        .map(|c| match c {
            BeaCodeVal::Str(s) => s.trim().to_owned(),
            BeaCodeVal::Num(n) => n.to_string(),
        })
        .unwrap_or_default();

    match code_str.as_str() {
        "1" => ProviderError::InvalidConfig("BEA UserID rejected".into()),
        "7" => ProviderError::Throttled {
            host: BEA_HOST.to_owned(),
            retry_after: Duration::from_secs(60),
        },
        other => {
            let safe = if !other.is_empty()
                && other.len() <= 32
                && other
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                other
            } else {
                "unknown"
            };
            ProviderError::parse(PROVIDER, format!("BEA error {safe}"))
        }
    }
}

fn parse_bea_period(tp: &str, expected_freq: BeaFrequency) -> Result<Date, ProviderError> {
    let b = tp.as_bytes();
    let (parsed_freq, obs_date) = if b.len() == 4 {
        let y = parse_digits_i16(PROVIDER, b)?;
        (BeaFrequency::A, annual_start(PROVIDER, y)?)
    } else if b.len() == 6 && b[4] == b'Q' {
        let y = parse_digits_i16(PROVIDER, &b[0..4])?;
        let q = parse_digits_u8(PROVIDER, &b[5..6])?;
        (BeaFrequency::Q, quarter_start(PROVIDER, y, q)?)
    } else if (b.len() == 6 || b.len() == 7) && b[4] == b'M' {
        let y = parse_digits_i16(PROVIDER, &b[0..4])?;
        let m = parse_digits_u8(PROVIDER, &b[5..])?;
        (BeaFrequency::M, month_start(PROVIDER, y, m)?)
    } else {
        return Err(ProviderError::parse(
            PROVIDER,
            "invalid BEA TimePeriod format",
        ));
    };

    if parsed_freq != expected_freq {
        return Err(ProviderError::parse(
            PROVIDER,
            "BEA TimePeriod frequency disagrees with series id",
        ));
    }
    Ok(obs_date)
}

fn same_opt_f64(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => values_equal(x, y),
        _ => false,
    }
}

/// Checks whether a 2xx BEA response body carries an error object without returning
/// any body bytes (used by [`Bea`] to charge [`BeaGuard`] accurately).
fn detect_bea_body_error(body: &[u8]) -> Option<ProviderError> {
    let root: BeaRoot<'_> = sonic_rs::from_slice(body).ok()?;
    if let Some(err) = &root.beaapi.error {
        return Some(map_bea_error(err));
    }
    if let Some(res) = &root.beaapi.results {
        if let Some(err) = &res.error {
            return Some(map_bea_error(err));
        }
    }
    None
}

/// Pure BEA response parser used by the connector, tests and §5 benchmarks (§4.1, §4.8).
pub fn parse_response(
    body: &[u8],
    key: &BeaKey,
    d: &mut UsDiagnostics,
) -> Result<(Vec<UsRow>, UsSeriesMeta), ProviderError> {
    let root: BeaRoot<'_> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid BEA JSON payload"))?;

    if let Some(err) = &root.beaapi.error {
        return Err(map_bea_error(err));
    }
    let results = root
        .beaapi
        .results
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing BEA Results object"))?;
    if let Some(err) = &results.error {
        return Err(map_bea_error(err));
    }

    let raw_rows: Vec<BeaDataRow<'_>> = match results.data {
        Some(BeaDataField::Many(v)) => v,
        Some(BeaDataField::One(one)) => vec![*one],
        None => Vec::new(),
    };

    let mut rows = Vec::new();
    let mut seen: HashMap<Date, Option<f64>> = HashMap::new();
    let mut label: Option<String> = None;
    let mut unit: Option<String> = None;
    let mut unit_mult: Option<i8> = None;
    let mut metric_name: Option<String> = None;
    let mut note_refs: Vec<String> = Vec::new();

    for row in raw_rows {
        if row.series_code != key.series_code {
            continue;
        }
        d.rows_in = d.rows_in.saturating_add(1);
        let obs_date = parse_bea_period(row.time_period, key.frequency)?;
        let value = parse_bea_value(row.data_value, d)?;

        if let Some(&prev_val) = seen.get(&obs_date) {
            if same_opt_f64(prev_val, value) {
                d.duplicates_collapsed = d.duplicates_collapsed.saturating_add(1);
                continue;
            }
            return Err(ProviderError::parse(
                PROVIDER,
                format!(
                    "conflicting duplicate rows for BEA SeriesCode {}",
                    key.series_code
                ),
            ));
        }
        seen.insert(obs_date, value);

        if label.is_none() && !row.line_description.trim().is_empty() {
            label = Some(row.line_description.trim().to_owned());
        }
        if unit.is_none() && !row.cl_unit.trim().is_empty() {
            unit = Some(row.cl_unit.trim().to_owned());
        }
        if unit_mult.is_none() && !row.unit_mult.trim().is_empty() {
            let parsed_mult: i8 = row
                .unit_mult
                .trim()
                .parse()
                .map_err(|_| ProviderError::parse(PROVIDER, "invalid BEA UNIT_MULT"))?;
            unit_mult = Some(parsed_mult);
        }
        if metric_name.is_none() && !row.metric_name.trim().is_empty() {
            metric_name = Some(row.metric_name.trim().to_owned());
        }
        if !row.note_ref.trim().is_empty() {
            let nr = row.note_ref.trim();
            if !note_refs.iter().any(|existing| existing == nr) {
                note_refs.push(nr.to_owned());
            }
        }

        rows.push(UsRow {
            observation_date: obs_date,
            period_label: row.time_period.to_owned(),
            value,
            is_preliminary: false,
            pub_key: None,
        });
    }

    let mut notes = Vec::new();
    if key.dataset == BeaDataset::NiUnderlyingDetail {
        notes.push(MetaNote::UnderlyingDetailLowerQuality);
    }
    if let Some(m) = metric_name {
        notes.push(MetaNote::BeaMetricName(m));
    }
    if let Some(api_notes) = results.notes {
        for nr in &note_refs {
            for n in &api_notes {
                if n.note_ref.trim() == nr && !n.note_text.trim().is_empty() {
                    notes.push(MetaNote::BeaSourceNote(n.note_text.trim().to_owned()));
                }
            }
        }
    }

    let series_id = format_series_id(&UsSeriesKey::Bea(key.clone()))?;
    let meta = UsSeriesMeta {
        series_id,
        provider: provider_id(PROVIDER)?,
        label: label.unwrap_or_else(|| key.series_code.clone()),
        unit,
        unit_mult,
        frequency: key.frequency.to_us_frequency(),
        seasonal: Seasonal::Unknown,
        programs: BEA_PROGRAMS.to_vec(),
        revision_class: RevisionClass::Revisable,
        redistribution: RedistributionClass::PublicDomainAttribution,
        attribution: bea_attribution(),
        notice: Some(BEA_NOTICE),
        derived: false,
        notes,
        source_endpoint: URL.to_owned(),
    };

    Ok((rows, meta))
}

/// Splits `[start_year, end_year]` into ascending comma-separated chunks of [`YEARS_PER_CALL`].
pub(crate) fn year_chunks(start_year: i16, end_year: i16) -> Vec<String> {
    if start_year > end_year {
        return Vec::new();
    }
    let years: Vec<i16> = (start_year..=end_year).collect();
    years
        .chunks(YEARS_PER_CALL)
        .map(|chunk| {
            let mut s = String::with_capacity(chunk.len() * 5);
            for (i, y) in chunk.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                use std::fmt::Write as _;
                let _ = write!(s, "{y}");
            }
            s
        })
        .collect()
}

/// TET vendor query for BEA (contains no secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeaQuery {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// Parsed BEA key.
    pub key: BeaKey,
    /// Optional inclusive observation start filter.
    pub start: Option<Date>,
    /// Optional inclusive observation end filter.
    pub end: Option<Date>,
    /// Inclusive start year.
    pub start_year: i16,
    /// Inclusive end year.
    pub end_year: i16,
    /// Mandatory knowledge cutoff.
    pub as_of: Timestamp,
}

/// Parsed BEA payload for the TET path. Raw response bodies are parsed and dropped
/// during `extract_raw` so echoed `USERID` bytes are never retained (Rule S5, §4.6).
#[derive(Clone)]
pub struct BeaPayload {
    /// Originating query.
    pub query: BeaQuery,
    /// Parsed rows across all year chunks.
    pub rows: Vec<UsRow>,
    /// Series metadata extracted during parsing.
    pub meta: UsSeriesMeta,
    /// Diagnostics collected during parsing.
    pub diagnostics: UsDiagnostics,
    /// Completion instant of the last HTTP call.
    pub captured_at: Timestamp,
}

impl fmt::Debug for BeaPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BeaPayload")
            .field("series_id", &self.query.series_id)
            .field("rows", &self.rows.len())
            .field("captured_at", &self.captured_at)
            .finish()
    }
}

/// BEA Data API connector (`NIPA` and `NIUnderlyingDetail`, §4.8).
#[derive(Clone)]
pub struct Bea {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    key: SecretString,
    guard: Arc<BeaGuard>,
    releases: Arc<dyn ReleaseSource>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for Bea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bea")
            .field("id", &self.id)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl Bea {
    /// Creates a BEA connector with a mandatory BYOK `UserID` (§4.1, §4.8).
    pub fn new(
        gateway: Arc<HttpGateway>,
        key: SecretString,
        releases: Arc<dyn ReleaseSource>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, ProviderError> {
        if key.expose().trim().is_empty() {
            return Err(ProviderError::InvalidConfig(
                "BEA UserID must not be empty".into(),
            ));
        }
        let guard = Arc::new(BeaGuard::new(Arc::clone(&clock)));
        Ok(Self {
            manifest: parse_manifest(PROVIDER_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            key,
            guard,
            releases,
            clock,
        })
    }

    fn resolve_year_range(
        &self,
        start: Option<Date>,
        end: Option<Date>,
    ) -> Result<(i16, i16), ProviderError> {
        let ny_year = new_york_tz()?.to_datetime(self.clock.now()).year();
        let end_year = end.map_or(ny_year, Date::year);
        let start_year = match start {
            Some(s) => s.year(),
            None => end_year - (YEARS_PER_CALL as i16 - 1),
        };
        if let (Some(s), Some(e)) = (start, end) {
            if s > e {
                return Err(ProviderError::Unsupported("start after end".into()));
            }
        }
        if start_year > end_year {
            return Err(ProviderError::Unsupported(
                "start year after end year".into(),
            ));
        }
        Ok((start_year, end_year))
    }

    pub(crate) fn build_request(
        &self,
        dataset: BeaDataset,
        table_name: &str,
        frequency: BeaFrequency,
        year_list: &str,
    ) -> Result<GatewayRequest, ProviderError> {
        Ok(GatewayRequest::new(PROVIDER, URL)?
            .with_query("method", "GetData")
            .with_query("DataSetName", dataset.as_str())
            .with_query("TableName", table_name)
            .with_query("Frequency", frequency.as_str())
            .with_query("Year", year_list)
            .with_query("ResultFormat", "JSON")
            .with_auth(Auth::Query {
                name: "UserID",
                value: self.key.clone(),
            }))
    }

    async fn fetch_chunk(&self, req: &GatewayRequest) -> Result<Vec<u8>, ProviderError> {
        self.guard.check()?;
        let resp = match self.gateway.get(req).await {
            Ok(r) => r,
            Err(err) => {
                if matches!(
                    err,
                    ProviderError::Status { .. } | ProviderError::Throttled { .. }
                ) {
                    self.guard.record_error();
                }
                return Err(err);
            }
        };
        self.guard.record_bytes(resp.body.len() as u64);
        if let Some(body_err) = detect_bea_body_error(&resp.body) {
            self.guard.record_error();
            return Err(body_err);
        }
        Ok(resp.body)
    }

    /// Fetches one or more BEA series, coalescing calls that share `(dataset, table, frequency)`.
    pub async fn fetch_many(
        &self,
        ids: &[SeriesId],
        start: Option<Date>,
        end: Option<Date>,
        as_of: Timestamp,
    ) -> Result<UsFetchOutput, ProviderError> {
        if ids.is_empty() {
            return Err(ProviderError::Unsupported(
                "BEA fetch_many requires at least one series id".into(),
            ));
        }
        let mut keys = Vec::with_capacity(ids.len());
        for id in ids {
            keys.push(parse_bea_id(id)?);
        }

        let (start_year, end_year) = self.resolve_year_range(start, end)?;
        let chunks = year_chunks(start_year, end_year);

        // Group series indices by (dataset, table_name, frequency) to share table fetches.
        let mut groups: BTreeMap<(u8, String, u8), Vec<usize>> = BTreeMap::new();
        for (idx, k) in keys.iter().enumerate() {
            let ds_ord = match k.dataset {
                BeaDataset::Nipa => 0,
                BeaDataset::NiUnderlyingDetail => 1,
            };
            let f_ord = match k.frequency {
                BeaFrequency::A => 0,
                BeaFrequency::Q => 1,
                BeaFrequency::M => 2,
            };
            groups
                .entry((ds_ord, k.table_name.clone(), f_ord))
                .or_default()
                .push(idx);
        }

        let mut diagnostics = UsDiagnostics::default();
        let mut per_series_rows: Vec<Vec<UsRow>> = vec![Vec::new(); keys.len()];
        let mut per_series_meta: Vec<Option<UsSeriesMeta>> = vec![None; keys.len()];

        for (_, member_indices) in groups {
            let first = &keys[member_indices[0]];
            for year_list in &chunks {
                let req = self.build_request(
                    first.dataset,
                    &first.table_name,
                    first.frequency,
                    year_list,
                )?;
                let body = self.fetch_chunk(&req).await?;
                for &idx in &member_indices {
                    let (rows, meta) = parse_response(&body, &keys[idx], &mut diagnostics)?;
                    for row in rows {
                        if start.is_some_and(|s| row.observation_date < s)
                            || end.is_some_and(|e| row.observation_date > e)
                        {
                            continue;
                        }
                        per_series_rows[idx].push(row);
                    }
                    if per_series_meta[idx].is_none()
                        || per_series_meta[idx]
                            .as_ref()
                            .is_some_and(|m| m.unit.is_none() && meta.unit.is_some())
                    {
                        per_series_meta[idx] = Some(meta);
                    }
                }
                // Drop secret-bearing raw body immediately after parsing (Rule S5).
                drop(body);
            }
        }

        let captured_at = self.clock.now();
        let mut all_observations = Vec::new();
        let mut all_meta = Vec::with_capacity(keys.len());
        let mut primary_capture: Option<UsCapture> = None;

        for (idx, key) in keys.iter().enumerate() {
            let canonical_id = format_series_id(&UsSeriesKey::Bea(key.clone()))?;
            let rows = std::mem::take(&mut per_series_rows[idx]);
            let collected = collect_releases(
                self.releases.as_ref(),
                PROVIDER,
                RevisionClass::Revisable,
                &BEA_PROGRAMS,
                captured_at,
                None,
                &mut diagnostics,
            );
            let ctx = EvidenceCtx {
                provider_id: PROVIDER,
                class: RevisionClass::Revisable,
                programs: &BEA_PROGRAMS,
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

            let meta = per_series_meta[idx].take().unwrap_or_else(|| UsSeriesMeta {
                series_id: canonical_id,
                provider: self.id.clone(),
                label: key.series_code.clone(),
                unit: None,
                unit_mult: None,
                frequency: key.frequency.to_us_frequency(),
                seasonal: Seasonal::Unknown,
                programs: BEA_PROGRAMS.to_vec(),
                revision_class: RevisionClass::Revisable,
                redistribution: RedistributionClass::PublicDomainAttribution,
                attribution: bea_attribution(),
                notice: Some(BEA_NOTICE),
                derived: false,
                notes: if key.dataset == BeaDataset::NiUnderlyingDetail {
                    vec![MetaNote::UnderlyingDetailLowerQuality]
                } else {
                    Vec::new()
                },
                source_endpoint: URL.to_owned(),
            });
            all_meta.push(meta);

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

impl DataProvider for Bea {
    type VendorQuery = BeaQuery;
    type RawPayload = BeaPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(
                ProviderError::Unsupported("bea serves macro:pit:<SERIES> only".into()).into(),
            );
        };
        let key = parse_bea_id(series_id)?;
        let (start_year, end_year) = self.resolve_year_range(req.start, req.end)?;
        Ok(BeaQuery {
            series_id: series_id.clone(),
            key,
            start: req.start,
            end: req.end,
            start_year,
            end_year,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let chunks = year_chunks(query.start_year, query.end_year);
        let mut diagnostics = UsDiagnostics::default();
        let mut rows = Vec::new();
        let mut meta_opt: Option<UsSeriesMeta> = None;

        for year_list in &chunks {
            let req = self.build_request(
                query.key.dataset,
                &query.key.table_name,
                query.key.frequency,
                year_list,
            )?;
            let body = self.fetch_chunk(&req).await?;
            let (parsed_rows, meta) = parse_response(&body, &query.key, &mut diagnostics)?;
            drop(body);
            for row in parsed_rows {
                if query.start.is_some_and(|s| row.observation_date < s)
                    || query.end.is_some_and(|e| row.observation_date > e)
                {
                    continue;
                }
                rows.push(row);
            }
            if meta_opt.is_none()
                || meta_opt
                    .as_ref()
                    .is_some_and(|m| m.unit.is_none() && meta.unit.is_some())
            {
                meta_opt = Some(meta);
            }
        }

        let captured_at = self.clock.now();
        let meta = meta_opt.unwrap_or_else(|| UsSeriesMeta {
            series_id: query.series_id.clone(),
            provider: self.id.clone(),
            label: query.key.series_code.clone(),
            unit: None,
            unit_mult: None,
            frequency: query.key.frequency.to_us_frequency(),
            seasonal: Seasonal::Unknown,
            programs: BEA_PROGRAMS.to_vec(),
            revision_class: RevisionClass::Revisable,
            redistribution: RedistributionClass::PublicDomainAttribution,
            attribution: bea_attribution(),
            notice: Some(BEA_NOTICE),
            derived: false,
            notes: Vec::new(),
            source_endpoint: URL.to_owned(),
        });

        Ok(BeaPayload {
            query: query.clone(),
            rows,
            meta,
            diagnostics,
            captured_at,
        })
    }

    fn transform_data(
        &self,
        mut raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let collected = collect_releases(
            self.releases.as_ref(),
            PROVIDER,
            RevisionClass::Revisable,
            &BEA_PROGRAMS,
            raw.captured_at,
            None,
            &mut raw.diagnostics,
        );
        let ctx = EvidenceCtx {
            provider_id: PROVIDER,
            class: RevisionClass::Revisable,
            programs: &BEA_PROGRAMS,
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
