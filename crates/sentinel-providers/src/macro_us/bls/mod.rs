//! BLS Public Data API v1 connector (keyless, SPEC-0034 §4.7).
//!
//! Ships the keyless v1 tier only (`KEYLESS`: 25 calls/day, 25 series/call, 10 years/call).
//! Every POST sets `with_idempotent(true)` and sends `{"seriesid","startyear","endyear"}`
//! with `Auth::None`. `/AAVG` ids are accepted by the id grammar but rejected before
//! planning with `Unsupported` until the registered tier lands (P9).

pub mod budget;
pub mod catalog;
pub mod plan;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, SeriesId,
};
use serde::Deserialize;

use self::budget::DailyBudget;
use self::catalog::{program_for, seasonal_for};
pub use self::plan::{bls_plan, BlsCall, BlsLimits, KEYLESS, REGISTERED, V1_URL};
use crate::error::ProviderError;
use crate::global::time::new_york_tz;
use crate::http::{GatewayRequest, HttpGateway, RequestBudget};
use crate::macro_us::common::attribution::{EvidenceCtx, RevisionClass};
use crate::macro_us::common::capture::{UsCapture, UsFetchOutput, UsRow};
use crate::macro_us::common::fold::{fold_us_capture, observations_from_deltas};
use crate::macro_us::common::ids::{format_series_id, parse_bls_id, BlsKey, UsSeriesKey};
use crate::macro_us::common::meta::{
    bls_attribution, RedistributionClass, UsDiagnostics, UsSeriesMeta, BLS_NOTICE,
};
use crate::macro_us::common::period::{
    annual_start, month_start, parse_digits_i16, parse_digits_u8, quarter_start, semiannual_start,
    UsFrequency,
};
use crate::macro_us::common::release::{collect_releases, ReleaseSource};
use crate::macro_us::common::value::parse_bls_value;
use crate::manifest::parse_manifest;
use crate::official::clock::Clock;
use crate::official::common::provider_id;

const PROVIDER: &str = "bls";

/// Embedded `bls/provider.toml` manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");

#[derive(Deserialize)]
struct BlsEnvelope<'a> {
    status: &'a str,
    #[serde(default)]
    message: Vec<sonic_rs::Value>,
    #[serde(rename = "Results", borrow)]
    results: Option<sonic_rs::LazyValue<'a>>,
}

#[derive(Deserialize)]
struct BlsResultsObj<'a> {
    #[serde(borrow)]
    series: Vec<BlsSeriesEntry<'a>>,
}

#[derive(Deserialize)]
struct BlsSeriesEntry<'a> {
    #[serde(rename = "seriesID")]
    series_id: &'a str,
    #[serde(borrow)]
    data: Vec<BlsDataRow<'a>>,
}

#[derive(Deserialize)]
struct BlsDataRow<'a> {
    year: &'a str,
    period: &'a str,
    value: &'a str,
    #[serde(default)]
    footnotes: Vec<BlsFootnote<'a>>,
}

#[derive(Deserialize)]
struct BlsFootnote<'a> {
    #[serde(default)]
    code: Option<&'a str>,
}

enum ParsedPeriod {
    Date(Date),
    AnnualAverage,
}

fn parse_bls_period(year_str: &str, period: &str) -> Result<ParsedPeriod, ProviderError> {
    if year_str.len() != 4 {
        return Err(ProviderError::parse(PROVIDER, "invalid BLS year"));
    }
    let year = parse_digits_i16(PROVIDER, year_str.as_bytes())?;
    let pb = period.as_bytes();
    if pb.len() != 3 {
        return Err(ProviderError::parse(PROVIDER, "invalid BLS period"));
    }
    match pb[0] {
        b'M' => {
            let m = parse_digits_u8(PROVIDER, &pb[1..3])?;
            match m {
                1..=12 => Ok(ParsedPeriod::Date(month_start(PROVIDER, year, m)?)),
                13 => Ok(ParsedPeriod::AnnualAverage),
                _ => Err(ProviderError::parse(PROVIDER, "invalid BLS monthly period")),
            }
        }
        b'Q' => {
            let q = parse_digits_u8(PROVIDER, &pb[1..3])?;
            match q {
                1..=4 => Ok(ParsedPeriod::Date(quarter_start(PROVIDER, year, q)?)),
                5 => Ok(ParsedPeriod::AnnualAverage),
                _ => Err(ProviderError::parse(
                    PROVIDER,
                    "invalid BLS quarterly period",
                )),
            }
        }
        b'S' => {
            let s = parse_digits_u8(PROVIDER, &pb[1..3])?;
            match s {
                1 | 2 => Ok(ParsedPeriod::Date(semiannual_start(PROVIDER, year, s)?)),
                3 => Ok(ParsedPeriod::AnnualAverage),
                _ => Err(ProviderError::parse(
                    PROVIDER,
                    "invalid BLS semiannual period",
                )),
            }
        }
        b'A' => {
            let a = parse_digits_u8(PROVIDER, &pb[1..3])?;
            if a == 1 {
                Ok(ParsedPeriod::Date(annual_start(PROVIDER, year)?))
            } else {
                Err(ProviderError::parse(PROVIDER, "invalid BLS annual period"))
            }
        }
        _ => Err(ProviderError::parse(PROVIDER, "unknown BLS period prefix")),
    }
}

/// Pure BLS response parser used by the connector, tests and §5 benchmarks (§4.1, §4.7).
pub fn parse_response(
    body: &[u8],
    requested: &[BlsKey],
    d: &mut UsDiagnostics,
) -> Result<Vec<(BlsKey, UsRow)>, ProviderError> {
    let env: BlsEnvelope<'_> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid BLS JSON payload"))?;

    d.non_fatal_messages = d
        .non_fatal_messages
        .saturating_add(u32::try_from(env.message.len()).unwrap_or(u32::MAX));

    if env.status != "REQUEST_SUCCEEDED" {
        let status_clean = if !env.status.is_empty()
            && env.status.len() <= 64
            && env
                .status
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b == b'_')
        {
            env.status
        } else {
            "UNEXPECTED_STATUS"
        };
        return Err(ProviderError::parse(
            PROVIDER,
            format!("BLS status {status_clean}"),
        ));
    }

    let results_raw = env
        .results
        .ok_or_else(|| ProviderError::parse(PROVIDER, "missing BLS Results field"))?;
    let raw_str = results_raw.as_raw_str().trim_start();
    let blocks: Vec<BlsResultsObj<'_>> = match raw_str.as_bytes().first() {
        Some(b'{') => {
            let obj: BlsResultsObj<'_> = sonic_rs::from_str(raw_str)
                .map_err(|_| ProviderError::parse(PROVIDER, "invalid BLS Results shape"))?;
            vec![obj]
        }
        Some(b'[') => sonic_rs::from_str(raw_str)
            .map_err(|_| ProviderError::parse(PROVIDER, "invalid BLS Results shape"))?,
        _ => {
            return Err(ProviderError::parse(PROVIDER, "invalid BLS Results shape"));
        }
    };

    let req_map: HashMap<&str, &BlsKey> = requested
        .iter()
        .map(|k| (k.series_id.as_str(), k))
        .collect();

    let total_est: usize = blocks
        .iter()
        .flat_map(|b| b.series.iter())
        .map(|s| s.data.len())
        .sum();
    let mut out = Vec::with_capacity(total_est);

    for block in blocks {
        for entry in block.series {
            let Some(&key) = req_map.get(entry.series_id) else {
                return Err(ProviderError::parse(
                    PROVIDER,
                    "BLS response contained an unrequested seriesID",
                ));
            };
            for row in entry.data {
                d.rows_in = d.rows_in.saturating_add(1);
                let obs_date = match parse_bls_period(row.year, row.period)? {
                    ParsedPeriod::Date(dt) => dt,
                    ParsedPeriod::AnnualAverage => {
                        d.non_fatal_messages = d.non_fatal_messages.saturating_add(1);
                        continue;
                    }
                };
                let value = parse_bls_value(row.value, d)?;
                let is_preliminary = row.footnotes.iter().any(|f| f.code == Some("P"));
                let mut period_label = String::with_capacity(row.year.len() + 1 + row.period.len());
                period_label.push_str(row.year);
                period_label.push('|');
                period_label.push_str(row.period);
                out.push((
                    key.clone(),
                    UsRow {
                        observation_date: obs_date,
                        period_label,
                        value,
                        is_preliminary,
                        pub_key: None,
                    },
                ));
            }
        }
    }

    Ok(out)
}

fn infer_frequency(rows: &[UsRow]) -> UsFrequency {
    for r in rows {
        if let Some((_, p)) = r.period_label.split_once('|') {
            match p.as_bytes().first() {
                Some(b'M') => return UsFrequency::M,
                Some(b'Q') => return UsFrequency::Q,
                Some(b'S') => return UsFrequency::S,
                Some(b'A') => return UsFrequency::A,
                _ => {}
            }
        }
    }
    UsFrequency::M
}

/// TET vendor query for BLS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlsQuery {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// Parsed BLS key.
    pub key: BlsKey,
    /// Optional inclusive observation start filter.
    pub start: Option<Date>,
    /// Optional inclusive observation end filter.
    pub end: Option<Date>,
    /// Inclusive start year sent to BLS.
    pub start_year: i16,
    /// Inclusive end year sent to BLS.
    pub end_year: i16,
    /// Mandatory knowledge cutoff.
    pub as_of: Timestamp,
}

/// Raw payload holding BLS response bodies; `Debug` prints sizes only (§4.6).
#[derive(Clone)]
pub struct BlsPayload {
    /// Originating query.
    pub query: BlsQuery,
    /// Raw JSON response bodies (one per planned call).
    pub bodies: Vec<Vec<u8>>,
    /// Completion instant of the last HTTP call.
    pub captured_at: Timestamp,
}

impl fmt::Debug for BlsPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let total_bytes: usize = self.bodies.iter().map(Vec::len).sum();
        f.debug_struct("BlsPayload")
            .field("series_id", &self.query.series_id)
            .field("pages", &self.bodies.len())
            .field("total_bytes", &total_bytes)
            .field("captured_at", &self.captured_at)
            .finish()
    }
}

/// BLS Public Data API v1 connector (keyless, §4.7).
#[derive(Debug, Clone)]
pub struct Bls {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    budget: Arc<DailyBudget>,
    releases: Arc<dyn ReleaseSource>,
    clock: Arc<dyn Clock>,
}

impl Bls {
    /// Creates a keyless BLS v1 connector (§4.1, §4.7).
    pub fn new(
        gateway: Arc<HttpGateway>,
        releases: Arc<dyn ReleaseSource>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, ProviderError> {
        let budget = Arc::new(DailyBudget::new(KEYLESS.calls_per_day, Arc::clone(&clock)));
        Ok(Self {
            manifest: parse_manifest(PROVIDER_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            budget,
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
            None => end_year - (KEYLESS.years_per_call as i16 - 1),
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

    /// Fetches one or more BLS series in a single planned batch (§4.1, §4.7).
    pub async fn fetch_many(
        &self,
        ids: &[SeriesId],
        start: Option<Date>,
        end: Option<Date>,
        as_of: Timestamp,
    ) -> Result<UsFetchOutput, ProviderError> {
        if ids.is_empty() {
            return Err(ProviderError::Unsupported(
                "BLS fetch_many requires at least one series id".into(),
            ));
        }

        let mut keys = Vec::with_capacity(ids.len());
        let mut native_ids = Vec::with_capacity(ids.len());
        for id in ids {
            let key = parse_bls_id(id)?;
            if key.annual_average {
                return Err(ProviderError::Unsupported(
                    "BLS annual averages need a registered key".into(),
                ));
            }
            native_ids.push(key.series_id.clone());
            keys.push(key);
        }

        let (start_year, end_year) = self.resolve_year_range(start, end)?;
        let plan = bls_plan(&native_ids, start_year, end_year, &KEYLESS);
        self.budget.check_plan(plan.len())?;

        let mut diagnostics = UsDiagnostics::default();
        let mut grouped: BTreeMap<String, Vec<UsRow>> = BTreeMap::new();
        for k in &keys {
            grouped.entry(k.series_id.clone()).or_default();
        }

        let budget_handle: Arc<dyn RequestBudget> = self.budget.clone();
        for call in &plan {
            let body = call.to_json_body()?;
            let req = GatewayRequest::new(PROVIDER, V1_URL)?
                .with_json_body(body)
                .with_idempotent(true)
                .with_budget(Arc::clone(&budget_handle));
            let resp = self.gateway.post(&req).await?;
            let call_keys: Vec<BlsKey> = call
                .series
                .iter()
                .map(|s| BlsKey {
                    series_id: s.clone(),
                    annual_average: false,
                })
                .collect();
            let parsed = parse_response(&resp.body, &call_keys, &mut diagnostics)?;
            for (k, row) in parsed {
                if start.is_some_and(|s| row.observation_date < s)
                    || end.is_some_and(|e| row.observation_date > e)
                {
                    continue;
                }
                grouped.entry(k.series_id).or_default().push(row);
            }
        }

        let captured_at = self.clock.now();
        let mut all_observations = Vec::new();
        let mut all_meta = Vec::with_capacity(keys.len());
        let mut primary_capture: Option<UsCapture> = None;

        for key in &keys {
            let canonical_id = format_series_id(&UsSeriesKey::Bls(key.clone()))?;
            let rows = grouped.remove(&key.series_id).unwrap_or_default();
            let freq = infer_frequency(&rows);
            let prog = program_for(&key.series_id);
            let programs = [prog];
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

            all_meta.push(UsSeriesMeta {
                series_id: canonical_id,
                provider: self.id.clone(),
                label: key.series_id.clone(),
                unit: None,
                unit_mult: None,
                frequency: freq,
                seasonal: seasonal_for(&key.series_id),
                programs: programs.to_vec(),
                revision_class: RevisionClass::Revisable,
                redistribution: RedistributionClass::PublicDomainAttribution,
                attribution: bls_attribution(captured_at),
                notice: Some(BLS_NOTICE),
                derived: false,
                notes: Vec::new(),
                source_endpoint: V1_URL.to_owned(),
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

impl DataProvider for Bls {
    type VendorQuery = BlsQuery;
    type RawPayload = BlsPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(
                ProviderError::Unsupported("bls serves macro:pit:<SERIES> only".into()).into(),
            );
        };
        let key = parse_bls_id(series_id)?;
        if key.annual_average {
            return Err(ProviderError::Unsupported(
                "BLS annual averages need a registered key".into(),
            )
            .into());
        }
        let (start_year, end_year) = self.resolve_year_range(req.start, req.end)?;
        Ok(BlsQuery {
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
        let series = [query.key.series_id.clone()];
        let plan = bls_plan(&series, query.start_year, query.end_year, &KEYLESS);
        self.budget.check_plan(plan.len())?;

        let budget_handle: Arc<dyn RequestBudget> = self.budget.clone();
        let mut bodies = Vec::with_capacity(plan.len());
        for call in &plan {
            let body = call.to_json_body()?;
            let req = GatewayRequest::new(PROVIDER, V1_URL)?
                .with_json_body(body)
                .with_idempotent(true)
                .with_budget(Arc::clone(&budget_handle));
            let resp = self.gateway.post(&req).await?;
            bodies.push(resp.body);
        }
        Ok(BlsPayload {
            query: query.clone(),
            bodies,
            captured_at: self.clock.now(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let mut diagnostics = UsDiagnostics::default();
        let req_keys = [raw.query.key.clone()];
        let mut rows = Vec::new();
        for body in &raw.bodies {
            let parsed = parse_response(body, &req_keys, &mut diagnostics)?;
            for (_, row) in parsed {
                if raw.query.start.is_some_and(|s| row.observation_date < s)
                    || raw.query.end.is_some_and(|e| row.observation_date > e)
                {
                    continue;
                }
                rows.push(row);
            }
        }
        let prog = program_for(&raw.query.key.series_id);
        let programs = [prog];
        let collected = collect_releases(
            self.releases.as_ref(),
            PROVIDER,
            RevisionClass::Revisable,
            &programs,
            raw.captured_at,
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
            series_id: raw.query.series_id,
            captured_at: raw.captured_at,
            rows,
        };
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut diagnostics)?;
        let mut obs = observations_from_deltas(&deltas, &self.id)?;
        obs.retain(|o| o.is_visible_as_of(raw.query.as_of));
        Ok(ProviderOutput::MacroObservations(obs))
    }
}
