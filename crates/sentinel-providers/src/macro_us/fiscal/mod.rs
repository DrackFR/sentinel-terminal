//! US Treasury FiscalData API connector (keyless, SPEC-0034 §4.9).
//!
//! Serves four datasets without ever sending a `fields` query parameter (§4.9.1), because
//! excluding columns triggers automatic server-side aggregation on FiscalData.
//!
//! - **Debt to the Penny** (`fiscal:dtp/{total|public|intragov}`)
//! - **Daily Treasury Statement TGA closing balance** (`fiscal:dts/tga_close`):
//!   `Federal Reserve Account` is the pre-2021-10-01 name of the same balance; pre-2008
//!   TT&L balances are not included ([`MetaNote::DtsTtlExcludedBefore2008`]).
//! - **Average Interest Rates** (`fiscal:air/<type>/<desc>`)
//! - **Monthly Treasury Statement Table 1** (`fiscal:mts1/{receipts|outlays|deficit}`):
//!   each report is a frozen publication (`pub_key = report record_date`).

pub mod catalog;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Span, Timestamp};
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, SeriesId,
};
use serde::Deserialize;

use self::catalog::{
    endpoint_spec, frequency_of, label_of, notes_of, programs_of, revision_class_of, unit_of,
};
use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::macro_us::common::attribution::{EvidenceCtx, RevisionClass};
use crate::macro_us::common::capture::{UsCapture, UsFetchOutput, UsRow};
use crate::macro_us::common::fold::{fold_us_capture, observations_from_deltas};
use crate::macro_us::common::ids::{
    format_series_id, parse_fiscal_id, slug, DtpField, FiscalEndpoint, FiscalKey, Mts1Field,
    UsSeriesKey,
};
use crate::macro_us::common::meta::{
    fiscal_attribution, RedistributionClass, Seasonal, UsDiagnostics, UsSeriesMeta,
};
use crate::macro_us::common::period::{month_start, parse_digits_i16, parse_ymd_dashed};
use crate::macro_us::common::release::{collect_releases, ReleaseSource};
use crate::macro_us::common::value::parse_fiscal_value;
use crate::manifest::parse_manifest;
use crate::official::clock::Clock;
use crate::official::common::{provider_id, timestamp_date};

const PROVIDER: &str = "fiscal_data";

/// FiscalData API root (§4.9).
pub const BASE: &str = "https://api.fiscaldata.treasury.gov/services/api/fiscal_service";
/// Page size requested on every call (§4.9).
pub const PAGE_SIZE: u32 = 5000;
/// Maximum total pages accepted before failing closed (§4.9).
pub const MAX_PAGES: u32 = 1000;

/// Embedded `fiscal/provider.toml` manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");

/// Parsed FiscalData page returned by [`parse_page`] (§4.1, §4.9).
#[derive(Debug, Clone)]
pub struct FiscalPage {
    /// Endpoint that produced this page.
    pub endpoint: FiscalEndpoint,
    /// Parsed `(FiscalKey, UsRow)` entries across all series served by this endpoint.
    pub rows: Vec<(FiscalKey, UsRow)>,
    /// Reported `meta.total-pages`.
    pub total_pages: u32,
    /// Reported `meta.total-count`.
    pub total_count: u64,
}

#[derive(Deserialize)]
struct FiscalEnvelope<'a, R> {
    #[serde(default)]
    error: Option<&'a str>,
    #[serde(default = "Vec::new")]
    data: Vec<R>,
    #[serde(default)]
    meta: Option<FiscalMeta>,
}

#[derive(Deserialize)]
struct FiscalMeta {
    #[serde(rename = "total-pages", default)]
    total_pages: u32,
    #[serde(rename = "total-count", default)]
    total_count: u64,
}

#[derive(Deserialize)]
struct DtpRow<'a> {
    record_date: &'a str,
    #[serde(default)]
    tot_pub_debt_out_amt: Option<&'a str>,
    #[serde(default)]
    debt_held_public_amt: Option<&'a str>,
    #[serde(default)]
    intragov_hold_amt: Option<&'a str>,
}

#[derive(Deserialize)]
struct DtsRow<'a> {
    record_date: &'a str,
    #[serde(default)]
    account_type: Option<&'a str>,
    #[serde(default)]
    close_today_bal: Option<&'a str>,
    #[serde(default)]
    open_today_bal: Option<&'a str>,
}

#[derive(Deserialize)]
struct AirRow<'a> {
    record_date: &'a str,
    #[serde(default)]
    security_type_desc: Option<&'a str>,
    #[serde(default)]
    security_desc: Option<&'a str>,
    #[serde(default)]
    avg_interest_rate_amt: Option<&'a str>,
}

#[derive(Deserialize)]
struct MtsRow<'a> {
    record_date: &'a str,
    #[serde(default)]
    parent_id: Option<&'a str>,
    #[serde(default)]
    classification_id: Option<&'a str>,
    #[serde(default)]
    classification_desc: Option<&'a str>,
    #[serde(default)]
    record_type_cd: Option<&'a str>,
    #[serde(default)]
    current_month_gross_rcpt_amt: Option<&'a str>,
    #[serde(default)]
    current_month_gross_outly_amt: Option<&'a str>,
    #[serde(default)]
    current_month_dfct_sur_amt: Option<&'a str>,
}

fn check_fiscal_error(err: Option<&str>) -> Result<(), ProviderError> {
    if let Some(raw) = err {
        let safe: String = raw
            .chars()
            .take(64)
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-'))
            .collect();
        let label = if safe.trim().is_empty() {
            "error"
        } else {
            safe.trim()
        };
        return Err(ProviderError::parse(
            PROVIDER,
            format!("fiscal_data {label}"),
        ));
    }
    Ok(())
}

fn parse_fy_header(desc: &str) -> Option<i16> {
    let rest = desc.trim().strip_prefix("FY ")?;
    if rest.len() != 4 {
        return None;
    }
    parse_digits_i16(PROVIDER, rest.as_bytes()).ok()
}

fn parse_english_month(name: &str) -> Option<u8> {
    match name.trim() {
        "January" => Some(1),
        "February" => Some(2),
        "March" => Some(3),
        "April" => Some(4),
        "May" => Some(5),
        "June" => Some(6),
        "July" => Some(7),
        "August" => Some(8),
        "September" => Some(9),
        "October" => Some(10),
        "November" => Some(11),
        "December" => Some(12),
        _ => None,
    }
}

/// Pure FiscalData page parser used by the connector, tests and §5 benchmarks (§4.1, §4.9).
pub fn parse_page(
    body: &[u8],
    endpoint: FiscalEndpoint,
    d: &mut UsDiagnostics,
) -> Result<FiscalPage, ProviderError> {
    match endpoint {
        FiscalEndpoint::DebtToPenny => parse_dtp_page(body, d),
        FiscalEndpoint::DtsOperatingCashBalance => parse_dts_page(body, d),
        FiscalEndpoint::AvgInterestRates => parse_air_page(body, d),
        FiscalEndpoint::MtsTable1 => parse_mts_page(body, d),
    }
}

fn parse_dtp_page(body: &[u8], d: &mut UsDiagnostics) -> Result<FiscalPage, ProviderError> {
    let env: FiscalEnvelope<'_, DtpRow<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid FiscalData DTP JSON payload"))?;
    check_fiscal_error(env.error)?;
    let meta = env.meta.unwrap_or(FiscalMeta {
        total_pages: 1,
        total_count: env.data.len() as u64,
    });
    let mut rows = Vec::with_capacity(env.data.len() * 3);
    for row in env.data {
        d.rows_in = d.rows_in.saturating_add(1);
        let obs_date = parse_ymd_dashed(PROVIDER, row.record_date)?;
        if let Some(raw) = row.tot_pub_debt_out_amt {
            let value = parse_fiscal_value(raw, false, d)?;
            rows.push((
                FiscalKey::Dtp(DtpField::Total),
                UsRow {
                    observation_date: obs_date,
                    period_label: row.record_date.to_owned(),
                    value,
                    is_preliminary: false,
                    pub_key: None,
                },
            ));
        }
        if let Some(raw) = row.debt_held_public_amt {
            let value = parse_fiscal_value(raw, true, d)?;
            rows.push((
                FiscalKey::Dtp(DtpField::Public),
                UsRow {
                    observation_date: obs_date,
                    period_label: row.record_date.to_owned(),
                    value,
                    is_preliminary: false,
                    pub_key: None,
                },
            ));
        }
        if let Some(raw) = row.intragov_hold_amt {
            let value = parse_fiscal_value(raw, true, d)?;
            rows.push((
                FiscalKey::Dtp(DtpField::Intragov),
                UsRow {
                    observation_date: obs_date,
                    period_label: row.record_date.to_owned(),
                    value,
                    is_preliminary: false,
                    pub_key: None,
                },
            ));
        }
    }
    Ok(FiscalPage {
        endpoint: FiscalEndpoint::DebtToPenny,
        rows,
        total_pages: meta.total_pages,
        total_count: meta.total_count,
    })
}

fn parse_dts_page(body: &[u8], d: &mut UsDiagnostics) -> Result<FiscalPage, ProviderError> {
    let env: FiscalEnvelope<'_, DtsRow<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid FiscalData DTS JSON payload"))?;
    check_fiscal_error(env.error)?;
    let meta = env.meta.unwrap_or(FiscalMeta {
        total_pages: 1,
        total_count: env.data.len() as u64,
    });
    let mut rows = Vec::with_capacity(env.data.len() / 2 + 1);
    let mut seen_dates: HashSet<Date> = HashSet::new();

    for row in env.data {
        d.rows_in = d.rows_in.saturating_add(1);
        let label = row.account_type.unwrap_or("").trim();
        let raw_val = match label {
            "Federal Reserve Account" | "Treasury General Account (TGA)" => row.close_today_bal,
            "Treasury General Account (TGA) Closing Balance" => row.open_today_bal,
            _ => continue,
        };
        let obs_date = parse_ymd_dashed(PROVIDER, row.record_date)?;
        if !seen_dates.insert(obs_date) {
            return Err(ProviderError::parse(
                PROVIDER,
                "multiple TGA closing rows for the same record_date",
            ));
        }
        let raw_str = raw_val.ok_or_else(|| {
            ProviderError::parse(PROVIDER, "missing expected DTS TGA balance column")
        })?;
        let value = parse_fiscal_value(raw_str, false, d)?;
        rows.push((
            FiscalKey::DtsTgaClose,
            UsRow {
                observation_date: obs_date,
                period_label: row.record_date.to_owned(),
                value,
                is_preliminary: false,
                pub_key: None,
            },
        ));
    }

    Ok(FiscalPage {
        endpoint: FiscalEndpoint::DtsOperatingCashBalance,
        rows,
        total_pages: meta.total_pages,
        total_count: meta.total_count,
    })
}

fn parse_air_page(body: &[u8], d: &mut UsDiagnostics) -> Result<FiscalPage, ProviderError> {
    let env: FiscalEnvelope<'_, AirRow<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid FiscalData AIR JSON payload"))?;
    check_fiscal_error(env.error)?;
    let meta = env.meta.unwrap_or(FiscalMeta {
        total_pages: 1,
        total_count: env.data.len() as u64,
    });
    let mut rows = Vec::with_capacity(env.data.len());
    let mut seen_slugs: HashMap<(String, String), String> = HashMap::new();

    for row in env.data {
        d.rows_in = d.rows_in.saturating_add(1);
        let rec_date = parse_ymd_dashed(PROVIDER, row.record_date)?;
        let obs_date = month_start(PROVIDER, rec_date.year(), rec_date.month() as u8)?;
        let ty_raw = row
            .security_type_desc
            .ok_or_else(|| ProviderError::parse(PROVIDER, "missing security_type_desc"))?;
        let desc_raw = row
            .security_desc
            .ok_or_else(|| ProviderError::parse(PROVIDER, "missing security_desc"))?;
        let ty_slug = slug(ty_raw);
        let desc_slug = slug(desc_raw);
        if ty_slug.is_empty() || desc_slug.is_empty() {
            return Err(ProviderError::parse(
                PROVIDER,
                "empty slug in FiscalData AIR security description",
            ));
        }
        let slug_key = (ty_slug.clone(), desc_slug.clone());
        if let Some(prev_desc) = seen_slugs.get(&slug_key) {
            if prev_desc != desc_raw {
                return Err(ProviderError::parse(
                    PROVIDER,
                    format!("FiscalData AIR slug collision on {ty_slug}/{desc_slug}"),
                ));
            }
        } else {
            seen_slugs.insert(slug_key, desc_raw.to_owned());
        }
        let raw_val = row
            .avg_interest_rate_amt
            .ok_or_else(|| ProviderError::parse(PROVIDER, "missing avg_interest_rate_amt"))?;
        let value = parse_fiscal_value(raw_val, false, d)?;
        rows.push((
            FiscalKey::Air {
                security_type: ty_slug,
                security_desc: desc_slug,
            },
            UsRow {
                observation_date: obs_date,
                period_label: row.record_date.to_owned(),
                value,
                is_preliminary: false,
                pub_key: None,
            },
        ));
    }

    Ok(FiscalPage {
        endpoint: FiscalEndpoint::AvgInterestRates,
        rows,
        total_pages: meta.total_pages,
        total_count: meta.total_count,
    })
}

fn parse_mts_page(body: &[u8], d: &mut UsDiagnostics) -> Result<FiscalPage, ProviderError> {
    let env: FiscalEnvelope<'_, MtsRow<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid FiscalData MTS JSON payload"))?;
    check_fiscal_error(env.error)?;
    let meta = env.meta.unwrap_or(FiscalMeta {
        total_pages: 1,
        total_count: env.data.len() as u64,
    });

    // Pass 1: index every FY header by (report_record_date, classification_id).
    let mut fy_headers: HashMap<(&str, &str), i16> = HashMap::new();
    for row in &env.data {
        let is_root = row.parent_id.is_none_or(|p| p == "null");
        if is_root {
            if let (Some(cid), Some(desc)) = (row.classification_id, row.classification_desc) {
                if let Some(fy) = parse_fy_header(desc) {
                    fy_headers.insert((row.record_date, cid), fy);
                }
            }
        }
    }

    // Pass 2: parse MTH rows using only parent_id -> FY header (never record_fiscal_year).
    let mut rows = Vec::with_capacity(env.data.len() * 3);
    for row in &env.data {
        d.rows_in = d.rows_in.saturating_add(1);
        match row.record_type_cd {
            Some("MTH") => {}
            _ => continue,
        }
        let parent = row
            .parent_id
            .filter(|&p| p != "null")
            .ok_or_else(|| ProviderError::parse(PROVIDER, "MTS MTH row has no FY parent_id"))?;
        let &fy = fy_headers.get(&(row.record_date, parent)).ok_or_else(|| {
            ProviderError::parse(PROVIDER, "MTS MTH row parent is not an FY header")
        })?;
        let desc = row.classification_desc.ok_or_else(|| {
            ProviderError::parse(PROVIDER, "MTS MTH row missing classification_desc")
        })?;
        let month = parse_english_month(desc)
            .ok_or_else(|| ProviderError::parse(PROVIDER, "MTS MTH row has unknown month name"))?;
        let cal_year = if month >= 10 { fy - 1 } else { fy };
        let obs_date = month_start(PROVIDER, cal_year, month)?;
        let report_date = parse_ymd_dashed(PROVIDER, row.record_date)?;
        let period_label = format!("FY {fy}|{}", desc.trim());

        if let Some(raw) = row.current_month_gross_rcpt_amt {
            let value = parse_fiscal_value(raw, false, d)?;
            rows.push((
                FiscalKey::Mts1(Mts1Field::Receipts),
                UsRow {
                    observation_date: obs_date,
                    period_label: period_label.clone(),
                    value,
                    is_preliminary: false,
                    pub_key: Some(report_date),
                },
            ));
        }
        if let Some(raw) = row.current_month_gross_outly_amt {
            let value = parse_fiscal_value(raw, false, d)?;
            rows.push((
                FiscalKey::Mts1(Mts1Field::Outlays),
                UsRow {
                    observation_date: obs_date,
                    period_label: period_label.clone(),
                    value,
                    is_preliminary: false,
                    pub_key: Some(report_date),
                },
            ));
        }
        if let Some(raw) = row.current_month_dfct_sur_amt {
            let value = parse_fiscal_value(raw, false, d)?;
            rows.push((
                FiscalKey::Mts1(Mts1Field::Deficit),
                UsRow {
                    observation_date: obs_date,
                    period_label,
                    value,
                    is_preliminary: false,
                    pub_key: Some(report_date),
                },
            ));
        }
    }

    Ok(FiscalPage {
        endpoint: FiscalEndpoint::MtsTable1,
        rows,
        total_pages: meta.total_pages,
        total_count: meta.total_count,
    })
}

/// TET vendor query for FiscalData.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiscalQuery {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// Parsed key.
    pub key: FiscalKey,
    /// Inclusive filter start date.
    pub start: Date,
    /// Inclusive filter end date.
    pub end: Date,
    /// Mandatory knowledge cutoff.
    pub as_of: Timestamp,
}

/// Raw payload holding FiscalData response pages; `Debug` prints sizes only (§4.6).
#[derive(Clone)]
pub struct FiscalPayload {
    /// Originating query.
    pub query: FiscalQuery,
    /// Raw JSON page bodies.
    pub pages: Vec<Vec<u8>>,
    /// Completion instant of the last HTTP call.
    pub captured_at: Timestamp,
}

impl fmt::Debug for FiscalPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let total_bytes: usize = self.pages.iter().map(Vec::len).sum();
        f.debug_struct("FiscalPayload")
            .field("series_id", &self.query.series_id)
            .field("pages", &self.pages.len())
            .field("total_bytes", &total_bytes)
            .field("captured_at", &self.captured_at)
            .finish()
    }
}

/// US Treasury FiscalData API connector (§4.9).
#[derive(Debug, Clone)]
pub struct FiscalData {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    releases: Arc<dyn ReleaseSource>,
    clock: Arc<dyn Clock>,
}

impl FiscalData {
    /// Creates a keyless FiscalData connector (§4.1, §4.9).
    pub fn new(
        gateway: Arc<HttpGateway>,
        releases: Arc<dyn ReleaseSource>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            manifest: parse_manifest(PROVIDER_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            releases,
            clock,
        })
    }

    fn resolve_dates(
        &self,
        start: Option<Date>,
        end: Option<Date>,
    ) -> Result<(Date, Date), ProviderError> {
        let today = timestamp_date(self.clock.now())?;
        let end_d = end.unwrap_or(today);
        let start_d = match start {
            Some(s) => s,
            None => end_d
                .checked_sub(Span::new().days(365))
                .map_err(|_| ProviderError::Unsupported("date range underflow".into()))?,
        };
        if start_d > end_d {
            return Err(ProviderError::Unsupported("start after end".into()));
        }
        Ok((start_d, end_d))
    }

    fn build_request(
        endpoint: FiscalEndpoint,
        start: Date,
        end: Date,
        page_num: u32,
    ) -> Result<GatewayRequest, ProviderError> {
        let spec = endpoint_spec(endpoint);
        let url = format!("{BASE}/{}", spec.path);
        let filter = format!("record_date:gte:{start},record_date:lte:{end}");
        // Never send `fields` (§4.9.1).
        Ok(GatewayRequest::new(PROVIDER, &url)?
            .with_query("filter", filter)
            .with_query("sort", spec.sort)
            .with_query("format", "json")
            .with_query("page[number]", page_num.to_string())
            .with_query("page[size]", PAGE_SIZE.to_string()))
    }

    async fn fetch_endpoint_pages(
        &self,
        endpoint: FiscalEndpoint,
        start: Date,
        end: Date,
        diagnostics: &mut UsDiagnostics,
    ) -> Result<Vec<(FiscalKey, UsRow)>, ProviderError> {
        let mut all_rows = Vec::new();
        let mut page_num: u32 = 1;
        let mut dts_seen_dates: HashSet<Date> = HashSet::new();

        loop {
            let req = Self::build_request(endpoint, start, end, page_num)?;
            let resp = self.gateway.get(&req).await?;
            let page = parse_page(&resp.body, endpoint, diagnostics)?;
            if page.total_pages > MAX_PAGES {
                return Err(ProviderError::parse(
                    PROVIDER,
                    format!(
                        "FiscalData total-pages {} exceeds MAX_PAGES ({MAX_PAGES})",
                        page.total_pages
                    ),
                ));
            }
            if endpoint == FiscalEndpoint::DtsOperatingCashBalance {
                for (_, row) in &page.rows {
                    if !dts_seen_dates.insert(row.observation_date) {
                        return Err(ProviderError::parse(
                            PROVIDER,
                            "multiple TGA closing rows for the same record_date across pages",
                        ));
                    }
                }
            }
            all_rows.extend(page.rows);
            if page_num >= page.total_pages || page.total_pages == 0 {
                break;
            }
            page_num = page_num.saturating_add(1);
        }

        Ok(all_rows)
    }

    /// Fetches one or more FiscalData series, coalescing calls that share an endpoint (§4.1, §4.9).
    ///
    /// For `FrozenPerPublication` series (MTS Table 1), a caller-supplied `end < today` truncates
    /// `record_date:lte:<end>` before the latest report. `observations` still reflects the
    /// requested range, but `capture.rows` is withheld (empty) so an incremental host fold under
    /// `NoReleases` cannot close an already-open segment from a newer report.
    pub async fn fetch_many(
        &self,
        ids: &[SeriesId],
        start: Option<Date>,
        end: Option<Date>,
        as_of: Timestamp,
    ) -> Result<UsFetchOutput, ProviderError> {
        if ids.is_empty() {
            return Err(ProviderError::Unsupported(
                "FiscalData fetch_many requires at least one series id".into(),
            ));
        }
        let mut keys = Vec::with_capacity(ids.len());
        for id in ids {
            keys.push(parse_fiscal_id(id)?);
        }
        let (start_d, end_d) = self.resolve_dates(start, end)?;

        let mut endpoints: BTreeMap<u8, FiscalEndpoint> = BTreeMap::new();
        for k in &keys {
            let ep = k.endpoint();
            let ord = match ep {
                FiscalEndpoint::DebtToPenny => 0,
                FiscalEndpoint::DtsOperatingCashBalance => 1,
                FiscalEndpoint::AvgInterestRates => 2,
                FiscalEndpoint::MtsTable1 => 3,
            };
            endpoints.insert(ord, ep);
        }

        let mut diagnostics = UsDiagnostics::default();
        let mut by_key: HashMap<FiscalKey, Vec<UsRow>> = HashMap::new();
        for ep in endpoints.values().copied() {
            let rows = self
                .fetch_endpoint_pages(ep, start_d, end_d, &mut diagnostics)
                .await?;
            for (k, r) in rows {
                by_key.entry(k).or_default().push(r);
            }
        }

        let captured_at = self.clock.now();
        let today = timestamp_date(captured_at)?;
        let range_limited_end = end.is_some_and(|e| e < today);
        let mut all_observations = Vec::new();
        let mut all_meta = Vec::with_capacity(keys.len());
        let mut primary_capture: Option<UsCapture> = None;

        for key in &keys {
            let canonical_id = format_series_id(&UsSeriesKey::Fiscal(key.clone()))?;
            let rows = by_key.remove(key).unwrap_or_default();
            let class = revision_class_of(key);
            let programs = programs_of(key);
            let earliest_pub_key = if class == RevisionClass::FrozenPerPublication {
                rows.iter().filter_map(|r| r.pub_key).min()
            } else {
                None
            };
            let collected = collect_releases(
                self.releases.as_ref(),
                PROVIDER,
                class,
                &programs,
                captured_at,
                earliest_pub_key,
                &mut diagnostics,
            );
            let ctx = EvidenceCtx {
                provider_id: PROVIDER,
                class,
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

            let spec = endpoint_spec(key.endpoint());
            all_meta.push(UsSeriesMeta {
                series_id: canonical_id,
                provider: self.id.clone(),
                label: label_of(key),
                unit: Some(unit_of(key).to_owned()),
                unit_mult: None,
                frequency: frequency_of(key),
                seasonal: Seasonal::Unknown,
                programs,
                revision_class: class,
                redistribution: RedistributionClass::Allowed,
                attribution: fiscal_attribution(spec.dataset_title),
                notice: None,
                derived: false,
                notes: notes_of(key),
                source_endpoint: format!("{BASE}/{}", spec.path),
            });

            if primary_capture.is_none() {
                let exposed_capture =
                    if class == RevisionClass::FrozenPerPublication && range_limited_end {
                        UsCapture {
                            series_id: cap.series_id,
                            captured_at: cap.captured_at,
                            rows: Vec::new(),
                        }
                    } else {
                        cap
                    };
                primary_capture = Some(exposed_capture);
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

impl DataProvider for FiscalData {
    type VendorQuery = FiscalQuery;
    type RawPayload = FiscalPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(ProviderError::Unsupported(
                "fiscal_data serves macro:pit:<SERIES> only".into(),
            )
            .into());
        };
        let key = parse_fiscal_id(series_id)?;
        let (start, end) = self.resolve_dates(req.start, req.end)?;
        Ok(FiscalQuery {
            series_id: series_id.clone(),
            key,
            start,
            end,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let ep = query.key.endpoint();
        let mut pages = Vec::new();
        let mut page_num: u32 = 1;
        let mut diag = UsDiagnostics::default();

        loop {
            let req = Self::build_request(ep, query.start, query.end, page_num)?;
            let resp = self.gateway.get(&req).await?;
            let parsed = parse_page(&resp.body, ep, &mut diag)?;
            if parsed.total_pages > MAX_PAGES {
                return Err(ProviderError::parse(
                    PROVIDER,
                    format!(
                        "FiscalData total-pages {} exceeds MAX_PAGES ({MAX_PAGES})",
                        parsed.total_pages
                    ),
                )
                .into());
            }
            pages.push(resp.body);
            if page_num >= parsed.total_pages || parsed.total_pages == 0 {
                break;
            }
            page_num = page_num.saturating_add(1);
        }

        Ok(FiscalPayload {
            query: query.clone(),
            pages,
            captured_at: self.clock.now(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let ep = raw.query.key.endpoint();
        let mut diagnostics = UsDiagnostics::default();
        let mut rows = Vec::new();
        let mut dts_seen_dates: HashSet<Date> = HashSet::new();

        for body in &raw.pages {
            let page = parse_page(body, ep, &mut diagnostics)?;
            for (k, r) in page.rows {
                if k == raw.query.key {
                    if ep == FiscalEndpoint::DtsOperatingCashBalance
                        && !dts_seen_dates.insert(r.observation_date)
                    {
                        return Err(ProviderError::parse(
                            PROVIDER,
                            "multiple TGA closing rows for the same record_date across pages",
                        )
                        .into());
                    }
                    rows.push(r);
                }
            }
        }

        let class = revision_class_of(&raw.query.key);
        let programs = programs_of(&raw.query.key);
        let earliest_pub_key = if class == RevisionClass::FrozenPerPublication {
            rows.iter().filter_map(|r| r.pub_key).min()
        } else {
            None
        };
        let collected = collect_releases(
            self.releases.as_ref(),
            PROVIDER,
            class,
            &programs,
            raw.captured_at,
            earliest_pub_key,
            &mut diagnostics,
        );
        let ctx = EvidenceCtx {
            provider_id: PROVIDER,
            class,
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
