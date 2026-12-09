//! CFTC Commitments of Traders (Public Reporting Environment / Socrata SODA 2.1) connector
//! (keyless, SPEC-0034 §4.10).
//!
//! Fetches only `/resource/<id>.json` data pages (no metadata endpoint calls and no source
//! update stamps, §4.4.2 item 3). Parameters are passed unencoded to [`GatewayRequest`] so
//! `Url::query_pairs_mut` percent-encodes trailing `+` contract codes as `%2B` (§4.10.3).

pub mod catalog;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use jiff::civil::{Date, Weekday};
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, SeriesId,
};
use serde::Deserialize;

use self::catalog::{categories_for, columns_for_measure, dataset_id, CFTC_PROGRAMS};
use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::macro_us::common::attribution::{EvidenceCtx, RevisionClass};
use crate::macro_us::common::capture::{UsCapture, UsFetchOutput, UsRow};
use crate::macro_us::common::fold::{fold_us_capture, observations_from_deltas};
use crate::macro_us::common::ids::{
    format_series_id, parse_cftc_id, CftcCategory, CftcCode, CftcKey, CftcMeasure, CftcReport,
    CftcSide, CftcVariant, UsSeriesKey,
};
use crate::macro_us::common::meta::{
    cftc_attribution, MetaNote, RedistributionClass, Seasonal, UsDiagnostics, UsSeriesMeta,
};
use crate::macro_us::common::period::{iso_week_monday, parse_ymd_dashed, UsFrequency};
use crate::macro_us::common::release::{collect_releases, ReleaseSource};
use crate::macro_us::common::value::parse_cftc_value;
use crate::manifest::parse_manifest;
use crate::official::clock::Clock;
use crate::official::common::provider_id;

const PROVIDER: &str = "cftc_cot";

/// Socrata data resource base URL (§4.10.1).
pub const RESOURCE_BASE: &str = "https://publicreporting.cftc.gov/resource";
/// Page size for `$limit` / `$offset` paging (§4.10.3).
pub const PAGE_LIMIT: usize = 5000;
/// Defensive upper bound on Socrata `$offset` pages per contract fetch.
pub const MAX_PAGES: usize = 1000;

/// Embedded `cftc/provider.toml` manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");

#[derive(Deserialize)]
struct SocrataRow<'a> {
    report_date_as_yyyy_mm_dd: &'a str,
    #[serde(default)]
    market_and_exchange_names: Option<&'a str>,
    #[serde(default)]
    contract_units: Option<&'a str>,
    #[serde(default)]
    open_interest_all: Option<&'a str>,
    // Legacy
    #[serde(default)]
    noncomm_positions_long_all: Option<&'a str>,
    #[serde(default)]
    noncomm_positions_short_all: Option<&'a str>,
    #[serde(default)]
    noncomm_postions_spread_all: Option<&'a str>,
    #[serde(default)]
    comm_positions_long_all: Option<&'a str>,
    #[serde(default)]
    comm_positions_short_all: Option<&'a str>,
    // Disagg
    #[serde(default)]
    prod_merc_positions_long: Option<&'a str>,
    #[serde(default)]
    prod_merc_positions_short: Option<&'a str>,
    #[serde(default)]
    swap_positions_long_all: Option<&'a str>,
    #[serde(default, rename = "swap__positions_short_all")]
    swap_positions_short_all: Option<&'a str>,
    #[serde(default, rename = "swap__positions_spread_all")]
    swap_positions_spread_all: Option<&'a str>,
    #[serde(default)]
    m_money_positions_long_all: Option<&'a str>,
    #[serde(default)]
    m_money_positions_short_all: Option<&'a str>,
    #[serde(default)]
    m_money_positions_spread: Option<&'a str>,
    // TFF
    #[serde(default)]
    dealer_positions_long_all: Option<&'a str>,
    #[serde(default)]
    dealer_positions_short_all: Option<&'a str>,
    #[serde(default)]
    dealer_positions_spread_all: Option<&'a str>,
    #[serde(default)]
    asset_mgr_positions_long: Option<&'a str>,
    #[serde(default)]
    asset_mgr_positions_short: Option<&'a str>,
    #[serde(default)]
    asset_mgr_positions_spread: Option<&'a str>,
    #[serde(default)]
    lev_money_positions_long: Option<&'a str>,
    #[serde(default)]
    lev_money_positions_short: Option<&'a str>,
    #[serde(default)]
    lev_money_positions_spread: Option<&'a str>,
    // Shared
    #[serde(default)]
    other_rept_positions_long: Option<&'a str>,
    #[serde(default)]
    other_rept_positions_short: Option<&'a str>,
    #[serde(default)]
    other_rept_positions_spread: Option<&'a str>,
    #[serde(default)]
    nonrept_positions_long_all: Option<&'a str>,
    #[serde(default)]
    nonrept_positions_short_all: Option<&'a str>,
    #[serde(default)]
    tot_rept_positions_long_all: Option<&'a str>,
    #[serde(default)]
    tot_rept_positions_short: Option<&'a str>,
}

impl<'a> SocrataRow<'a> {
    fn category_raw(
        &self,
        report: CftcReport,
        cat: CftcCategory,
    ) -> (Option<&'a str>, Option<&'a str>, Option<&'a str>) {
        match (report, cat) {
            (CftcReport::Legacy, CftcCategory::Noncomm) => (
                self.noncomm_positions_long_all,
                self.noncomm_positions_short_all,
                self.noncomm_postions_spread_all,
            ),
            (CftcReport::Legacy, CftcCategory::Comm) => (
                self.comm_positions_long_all,
                self.comm_positions_short_all,
                None,
            ),
            (CftcReport::Disagg, CftcCategory::ProdMerc) => (
                self.prod_merc_positions_long,
                self.prod_merc_positions_short,
                None,
            ),
            (CftcReport::Disagg, CftcCategory::Swap) => (
                self.swap_positions_long_all,
                self.swap_positions_short_all,
                self.swap_positions_spread_all,
            ),
            (CftcReport::Disagg, CftcCategory::MMoney) => (
                self.m_money_positions_long_all,
                self.m_money_positions_short_all,
                self.m_money_positions_spread,
            ),
            (CftcReport::Disagg | CftcReport::Tff, CftcCategory::OtherRept) => (
                self.other_rept_positions_long,
                self.other_rept_positions_short,
                self.other_rept_positions_spread,
            ),
            (CftcReport::Tff, CftcCategory::Dealer) => (
                self.dealer_positions_long_all,
                self.dealer_positions_short_all,
                self.dealer_positions_spread_all,
            ),
            (CftcReport::Tff, CftcCategory::AssetMgr) => (
                self.asset_mgr_positions_long,
                self.asset_mgr_positions_short,
                self.asset_mgr_positions_spread,
            ),
            (CftcReport::Tff, CftcCategory::LevMoney) => (
                self.lev_money_positions_long,
                self.lev_money_positions_short,
                self.lev_money_positions_spread,
            ),
            (_, CftcCategory::Nonrept) => (
                self.nonrept_positions_long_all,
                self.nonrept_positions_short_all,
                None,
            ),
            (_, CftcCategory::TotRept) => (
                self.tot_rept_positions_long_all,
                self.tot_rept_positions_short,
                None,
            ),
            _ => (None, None, None),
        }
    }
}

fn parse_cftc_as_of(raw: &str) -> Result<Date, ProviderError> {
    if raw.len() == 10 {
        return parse_ymd_dashed(PROVIDER, raw);
    }
    if raw.len() >= 19 && raw.as_bytes()[10] == b'T' {
        let date_part = &raw[..10];
        let time_part = &raw[11..];
        if time_part == "00:00:00.000" || time_part == "00:00:00" {
            return parse_ymd_dashed(PROVIDER, date_part);
        }
    }
    Err(ProviderError::parse(
        PROVIDER,
        "invalid CFTC report_date_as_yyyy_mm_dd format",
    ))
}

#[derive(Debug, Default)]
struct ContractMetaAcc {
    label: Option<String>,
    unit: Option<String>,
    name_history: Vec<(Date, String)>,
    non_tuesday_dates: Vec<Date>,
}

struct ParsedCftcPage {
    rows: Vec<(CftcKey, UsRow)>,
    row_count: usize,
    meta: ContractMetaAcc,
}

fn parse_page_internal<const COLLECT_META: bool>(
    body: &[u8],
    report: CftcReport,
    variant: CftcVariant,
    code: CftcCode,
    focus_measure: Option<CftcMeasure>,
    d: &mut UsDiagnostics,
) -> Result<ParsedCftcPage, ProviderError> {
    let raw_rows: Vec<SocrataRow<'_>> = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "invalid CFTC Socrata JSON payload"))?;
    let row_count = raw_rows.len();
    let cats = categories_for(report);
    let max_per_row: usize = 1 + cats
        .iter()
        .map(|c| if c.spread.is_some() { 5 } else { 4 })
        .sum::<usize>();
    let mut out: Vec<(CftcKey, UsRow)> = Vec::with_capacity(row_count.saturating_mul(max_per_row));
    let mut prev_week: Option<Date> = None;
    let mut seen_weeks_fallback: Option<HashSet<Date>> = None;
    let mut meta_acc = ContractMetaAcc::default();
    let mut latest_label: Option<&str> = None;
    let mut latest_unit: Option<&str> = None;

    let focus_cat = match focus_measure {
        Some(CftcMeasure::Category { category, .. }) => Some(category),
        _ => None,
    };

    for row in &raw_rows {
        d.rows_in = d.rows_in.saturating_add(1);
        let as_of = parse_cftc_as_of(row.report_date_as_yyyy_mm_dd)?;
        let obs_date = iso_week_monday(as_of)?;
        if let Some(ref mut set) = seen_weeks_fallback {
            if !set.insert(obs_date) {
                return Err(ProviderError::parse(
                    PROVIDER,
                    "two CFTC rows fall in the same ISO week",
                ));
            }
        } else if let Some(prev) = prev_week {
            if obs_date == prev {
                return Err(ProviderError::parse(
                    PROVIDER,
                    "two CFTC rows fall in the same ISO week",
                ));
            }
            if obs_date < prev {
                let mut set: HashSet<Date> = HashSet::with_capacity(row_count);
                for (k, r) in &out {
                    if k.measure == CftcMeasure::Oi {
                        set.insert(r.observation_date);
                    }
                }
                if !set.insert(obs_date) {
                    return Err(ProviderError::parse(
                        PROVIDER,
                        "two CFTC rows fall in the same ISO week",
                    ));
                }
                seen_weeks_fallback = Some(set);
            }
        }
        prev_week = Some(obs_date);
        if as_of.weekday() != Weekday::Tuesday {
            d.non_fatal_messages = d.non_fatal_messages.saturating_add(1);
            if COLLECT_META {
                meta_acc.non_tuesday_dates.push(as_of);
            }
        }
        if COLLECT_META {
            if let Some(name) = row
                .market_and_exchange_names
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if latest_label != Some(name) {
                    meta_acc.name_history.push((as_of, name.to_owned()));
                    latest_label = Some(name);
                }
            }
            if let Some(unit) = row.contract_units.map(str::trim).filter(|s| !s.is_empty()) {
                latest_unit = Some(unit);
            }
        }

        let period_label = row.report_date_as_yyyy_mm_dd;
        let oi_val = parse_cftc_value(row.open_interest_all, d)?;
        out.push((
            CftcKey {
                report,
                variant,
                code,
                measure: CftcMeasure::Oi,
            },
            UsRow {
                observation_date: obs_date,
                period_label: period_label.to_owned(),
                value: oi_val,
                is_preliminary: false,
                pub_key: Some(as_of),
            },
        ));

        for cat_spec in cats {
            let (raw_l, raw_s, raw_sp) = row.category_raw(report, cat_spec.category);
            let is_focus = focus_cat == Some(cat_spec.category);
            let any_present = raw_l.is_some() || raw_s.is_some() || raw_sp.is_some();
            if !is_focus && !any_present {
                continue;
            }

            let long_val = parse_cftc_value(raw_l, d)?;
            let short_val = parse_cftc_value(raw_s, d)?;

            let mk = |side: CftcSide, value: Option<f64>| {
                (
                    CftcKey {
                        report,
                        variant,
                        code,
                        measure: CftcMeasure::Category {
                            category: cat_spec.category,
                            side,
                        },
                    },
                    UsRow {
                        observation_date: obs_date,
                        period_label: period_label.to_owned(),
                        value,
                        is_preliminary: false,
                        pub_key: Some(as_of),
                    },
                )
            };

            out.push(mk(CftcSide::Long, long_val));
            out.push(mk(CftcSide::Short, short_val));

            if cat_spec.spread.is_some()
                && (raw_sp.is_some()
                    || matches!(focus_measure, Some(CftcMeasure::Category { category, side: CftcSide::Spread }) if category == cat_spec.category))
            {
                let sp_val = parse_cftc_value(raw_sp, d)?;
                out.push(mk(CftcSide::Spread, sp_val));
            }

            let net_val = match (long_val, short_val) {
                (Some(l), Some(s)) => {
                    let net = l - s;
                    if net.is_finite() {
                        Some(net)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            let net_pct_oi = match (net_val, oi_val) {
                (Some(net), Some(oi)) if oi != 0.0 => {
                    let pct = 100.0 * net / oi;
                    if pct.is_finite() {
                        Some(pct)
                    } else {
                        None
                    }
                }
                _ => None,
            };

            out.push(mk(CftcSide::Net, net_val));
            out.push(mk(CftcSide::NetPctOi, net_pct_oi));
        }
    }

    if COLLECT_META {
        meta_acc.label = latest_label.map(str::to_owned);
        meta_acc.unit = latest_unit.map(str::to_owned);
    }

    Ok(ParsedCftcPage {
        rows: out,
        row_count,
        meta: meta_acc,
    })
}

/// Pure CFTC Socrata parser and measure deriver used by the connector, tests and §5
/// benchmarks (§4.1, §4.10).
pub fn parse_and_derive(
    body: &[u8],
    key: &CftcKey,
    d: &mut UsDiagnostics,
) -> Result<Vec<(CftcKey, UsRow)>, ProviderError> {
    let parsed = parse_page_internal::<false>(
        body,
        key.report,
        key.variant,
        key.code,
        Some(key.measure),
        d,
    )?;
    Ok(parsed.rows)
}

fn build_select(report: CftcReport, measures: &[CftcMeasure]) -> String {
    let mut cols: Vec<&'static str> = vec![
        "report_date_as_yyyy_mm_dd",
        "market_and_exchange_names",
        "contract_units",
        "open_interest_all",
    ];
    for &m in measures {
        for c in columns_for_measure(report, m) {
            if !cols.contains(&c) {
                cols.push(c);
            }
        }
    }
    cols.join(",")
}

fn build_where(code: &str, start: Option<Date>, end: Option<Date>) -> String {
    let mut clause = format!("cftc_contract_market_code='{code}'");
    if let Some(s) = start {
        use std::fmt::Write as _;
        let _ = write!(
            clause,
            " AND report_date_as_yyyy_mm_dd >= '{s}T00:00:00.000'"
        );
    }
    if let Some(e) = end {
        use std::fmt::Write as _;
        let _ = write!(
            clause,
            " AND report_date_as_yyyy_mm_dd <= '{e}T00:00:00.000'"
        );
    }
    clause
}

/// TET vendor query for CFTC COT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CftcQuery {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// Parsed CFTC key.
    pub key: CftcKey,
    /// Optional inclusive start filter.
    pub start: Option<Date>,
    /// Optional inclusive end filter.
    pub end: Option<Date>,
    /// Mandatory knowledge cutoff.
    pub as_of: Timestamp,
}

/// Raw payload holding CFTC Socrata JSON pages; `Debug` prints sizes only (§4.6).
#[derive(Clone)]
pub struct CftcPayload {
    /// Originating query.
    pub query: CftcQuery,
    /// Raw JSON page bodies.
    pub pages: Vec<Vec<u8>>,
    /// Completion instant of the last data page.
    pub captured_at: Timestamp,
}

impl fmt::Debug for CftcPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let total_bytes: usize = self.pages.iter().map(Vec::len).sum();
        f.debug_struct("CftcPayload")
            .field("series_id", &self.query.series_id)
            .field("pages", &self.pages.len())
            .field("total_bytes", &total_bytes)
            .field("captured_at", &self.captured_at)
            .finish()
    }
}

/// CFTC Commitments of Traders connector (§4.10).
#[derive(Debug, Clone)]
pub struct CftcCot {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    releases: Arc<dyn ReleaseSource>,
    clock: Arc<dyn Clock>,
    pub(crate) max_pages: usize,
}

struct ContractRequest<'a> {
    report: CftcReport,
    variant: CftcVariant,
    code: CftcCode,
    measures: &'a [CftcMeasure],
    start: Option<Date>,
    end: Option<Date>,
}

impl CftcCot {
    /// Creates a keyless CFTC COT connector (§4.1, §4.10).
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
            max_pages: MAX_PAGES,
        })
    }

    fn page_request(
        spec: &ContractRequest<'_>,
        offset: usize,
    ) -> Result<GatewayRequest, ProviderError> {
        let ds_id = dataset_id(spec.report, spec.variant);
        let url = format!("{RESOURCE_BASE}/{ds_id}.json");
        let select = build_select(spec.report, spec.measures);
        let where_clause = build_where(spec.code.as_str(), spec.start, spec.end);
        // Pass parameters unencoded; GatewayRequest::resolved_url encodes '+' as '%2B' (§4.10.3).
        Ok(GatewayRequest::new(PROVIDER, &url)?
            .with_query("$select", select)
            .with_query("$where", where_clause)
            .with_query("$order", "report_date_as_yyyy_mm_dd ASC")
            .with_query("$limit", PAGE_LIMIT.to_string())
            .with_query("$offset", offset.to_string()))
    }

    /// Private contract-level paged fetcher shared by `fetch_many` (§4.1, §4.10.3).
    async fn fetch_contract(
        &self,
        spec: &ContractRequest<'_>,
        diagnostics: &mut UsDiagnostics,
    ) -> Result<(HashMap<CftcMeasure, Vec<UsRow>>, ContractMetaAcc), ProviderError> {
        let mut by_measure: HashMap<CftcMeasure, Vec<UsRow>> = HashMap::new();
        let mut combined_meta = ContractMetaAcc::default();
        let mut seen_weeks: HashSet<Date> = HashSet::new();
        let mut offset: usize = 0;
        let mut pages_fetched: usize = 0;

        let focus = if spec.measures.len() == 1 {
            Some(spec.measures[0])
        } else {
            None
        };

        loop {
            if pages_fetched >= self.max_pages {
                return Err(ProviderError::parse(
                    PROVIDER,
                    format!("CFTC paging exceeded MAX_PAGES ({})", self.max_pages),
                ));
            }
            let req = Self::page_request(spec, offset)?;
            let resp = self.gateway.get(&req).await?;
            pages_fetched = pages_fetched.saturating_add(1);
            let parsed = parse_page_internal::<true>(
                &resp.body,
                spec.report,
                spec.variant,
                spec.code,
                focus,
                diagnostics,
            )?;

            // Check ISO week uniqueness across pages using OI rows (1 per Socrata row).
            for (k, r) in &parsed.rows {
                if k.measure == CftcMeasure::Oi && !seen_weeks.insert(r.observation_date) {
                    return Err(ProviderError::parse(
                        PROVIDER,
                        "two CFTC rows fall in the same ISO week across pages",
                    ));
                }
            }

            for (k, r) in parsed.rows {
                by_measure.entry(k.measure).or_default().push(r);
            }
            for (as_of, name) in parsed.meta.name_history {
                let changed = combined_meta
                    .name_history
                    .last()
                    .is_none_or(|(_, prev)| prev != &name);
                if changed {
                    combined_meta.name_history.push((as_of, name));
                }
            }
            if parsed.meta.label.is_some() {
                combined_meta.label = parsed.meta.label;
            }
            if parsed.meta.unit.is_some() {
                combined_meta.unit = parsed.meta.unit;
            }
            combined_meta
                .non_tuesday_dates
                .extend(parsed.meta.non_tuesday_dates);

            if parsed.row_count < PAGE_LIMIT {
                break;
            }
            offset = offset.saturating_add(PAGE_LIMIT);
        }

        Ok((by_measure, combined_meta))
    }

    /// Fetches one or more CFTC COT series, coalescing measures of the same contract (§4.1, §4.10).
    pub async fn fetch_many(
        &self,
        ids: &[SeriesId],
        start: Option<Date>,
        end: Option<Date>,
        as_of: Timestamp,
    ) -> Result<UsFetchOutput, ProviderError> {
        if ids.is_empty() {
            return Err(ProviderError::Unsupported(
                "CFTC fetch_many requires at least one series id".into(),
            ));
        }
        if let (Some(s), Some(e)) = (start, end) {
            if s > e {
                return Err(ProviderError::Unsupported("start after end".into()));
            }
        }

        let mut keys = Vec::with_capacity(ids.len());
        for id in ids {
            keys.push(parse_cftc_id(id)?);
        }

        // Group requested series by (report, variant, code) so sibling measures share one paged fetch.
        let mut groups: BTreeMap<(u8, u8, CftcCode), Vec<usize>> = BTreeMap::new();
        for (idx, k) in keys.iter().enumerate() {
            let r_ord = match k.report {
                CftcReport::Legacy => 0,
                CftcReport::Disagg => 1,
                CftcReport::Tff => 2,
            };
            let v_ord = match k.variant {
                CftcVariant::Fo => 0,
                CftcVariant::Fc => 1,
            };
            groups.entry((r_ord, v_ord, k.code)).or_default().push(idx);
        }

        let mut diagnostics = UsDiagnostics::default();
        let mut per_idx_rows: Vec<Vec<UsRow>> = vec![Vec::new(); keys.len()];
        let mut per_idx_meta_acc: Vec<Option<ContractMetaAcc>> =
            (0..keys.len()).map(|_| None).collect();

        for (_, member_indices) in groups {
            let first = &keys[member_indices[0]];
            let measures: Vec<CftcMeasure> =
                member_indices.iter().map(|&i| keys[i].measure).collect();
            let spec = ContractRequest {
                report: first.report,
                variant: first.variant,
                code: first.code,
                measures: &measures,
                start,
                end,
            };
            let (mut by_measure, meta_acc) = self.fetch_contract(&spec, &mut diagnostics).await?;

            for &idx in &member_indices {
                let m = keys[idx].measure;
                per_idx_rows[idx] = by_measure.remove(&m).unwrap_or_default();
                per_idx_meta_acc[idx] = Some(ContractMetaAcc {
                    label: meta_acc.label.clone(),
                    unit: meta_acc.unit.clone(),
                    name_history: meta_acc.name_history.clone(),
                    non_tuesday_dates: meta_acc.non_tuesday_dates.clone(),
                });
            }
        }

        let captured_at = self.clock.now();
        let mut all_observations = Vec::new();
        let mut all_meta = Vec::with_capacity(keys.len());
        let mut primary_capture: Option<UsCapture> = None;

        for (idx, key) in keys.iter().enumerate() {
            let canonical_id = format_series_id(&UsSeriesKey::Cftc(*key))?;
            let rows = std::mem::take(&mut per_idx_rows[idx]);
            let earliest_pub_key = rows.iter().filter_map(|r| r.pub_key).min();
            let collected = collect_releases(
                self.releases.as_ref(),
                PROVIDER,
                RevisionClass::FrozenPerPublication,
                &CFTC_PROGRAMS,
                captured_at,
                earliest_pub_key,
                &mut diagnostics,
            );
            let ctx = EvidenceCtx {
                provider_id: PROVIDER,
                class: RevisionClass::FrozenPerPublication,
                programs: &CFTC_PROGRAMS,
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

            let meta_acc = per_idx_meta_acc[idx].take().unwrap_or_default();
            let mut notes = Vec::new();
            if key.variant == CftcVariant::Fc {
                notes.push(MetaNote::OptionsDeltaAdjusted);
            }
            for (first_as_of, name) in meta_acc.name_history {
                notes.push(MetaNote::CftcContractName { first_as_of, name });
            }
            for dt in meta_acc.non_tuesday_dates {
                notes.push(MetaNote::CftcNonTuesdayAsOf(dt));
            }
            let derived = key.measure.is_derived();
            let ds_id = dataset_id(key.report, key.variant);
            all_meta.push(UsSeriesMeta {
                series_id: canonical_id,
                provider: self.id.clone(),
                label: meta_acc
                    .label
                    .unwrap_or_else(|| key.code.as_str().to_owned()),
                unit: meta_acc.unit,
                unit_mult: None,
                frequency: UsFrequency::W,
                seasonal: Seasonal::NotAdjusted,
                programs: CFTC_PROGRAMS.to_vec(),
                revision_class: RevisionClass::FrozenPerPublication,
                redistribution: RedistributionClass::PublicDomainAttribution,
                attribution: cftc_attribution(key.report, key.variant, derived),
                notice: None,
                derived,
                notes,
                source_endpoint: format!("{RESOURCE_BASE}/{ds_id}.json"),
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

impl DataProvider for CftcCot {
    type VendorQuery = CftcQuery;
    type RawPayload = CftcPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(ProviderError::Unsupported(
                "cftc_cot serves macro:pit:<SERIES> only".into(),
            )
            .into());
        };
        let key = parse_cftc_id(series_id)?;
        if let (Some(s), Some(e)) = (req.start, req.end) {
            if s > e {
                return Err(ProviderError::Unsupported("start after end".into()).into());
            }
        }
        Ok(CftcQuery {
            series_id: series_id.clone(),
            key,
            start: req.start,
            end: req.end,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let measures = [query.key.measure];
        let mut pages = Vec::new();
        let mut offset: usize = 0;
        let mut pages_fetched: usize = 0;

        let spec = ContractRequest {
            report: query.key.report,
            variant: query.key.variant,
            code: query.key.code,
            measures: &measures,
            start: query.start,
            end: query.end,
        };
        loop {
            if pages_fetched >= self.max_pages {
                return Err(ProviderError::parse(
                    PROVIDER,
                    format!("CFTC paging exceeded MAX_PAGES ({})", self.max_pages),
                )
                .into());
            }
            let req = Self::page_request(&spec, offset)?;
            let resp = self.gateway.get(&req).await?;
            pages_fetched = pages_fetched.saturating_add(1);
            let raw_rows: Vec<SocrataRow<'_>> = sonic_rs::from_slice(&resp.body)
                .map_err(|_| ProviderError::parse(PROVIDER, "invalid CFTC Socrata JSON payload"))?;
            let count = raw_rows.len();
            pages.push(resp.body);
            if count < PAGE_LIMIT {
                break;
            }
            offset = offset.saturating_add(PAGE_LIMIT);
        }

        Ok(CftcPayload {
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
        let mut diagnostics = UsDiagnostics::default();
        let mut rows = Vec::new();
        let mut seen_weeks: HashSet<Date> = HashSet::new();

        for body in &raw.pages {
            let parsed = parse_and_derive(body, &raw.query.key, &mut diagnostics)?;
            for (k, r) in parsed {
                if k == raw.query.key {
                    if !seen_weeks.insert(r.observation_date) {
                        return Err(ProviderError::parse(
                            PROVIDER,
                            "two CFTC rows fall in the same ISO week across pages",
                        )
                        .into());
                    }
                    rows.push(r);
                }
            }
        }

        let earliest_pub_key = rows.iter().filter_map(|r| r.pub_key).min();
        let collected = collect_releases(
            self.releases.as_ref(),
            PROVIDER,
            RevisionClass::FrozenPerPublication,
            &CFTC_PROGRAMS,
            raw.captured_at,
            earliest_pub_key,
            &mut diagnostics,
        );
        let ctx = EvidenceCtx {
            provider_id: PROVIDER,
            class: RevisionClass::FrozenPerPublication,
            programs: &CFTC_PROGRAMS,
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
