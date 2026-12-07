//! FRED / ALFRED connector (`api.stlouisfed.org`), the bitemporal macro backbone.
//!
//! Canonical series id: `fred.<SERIES>` (e.g. `fred.CPIAUCSL`).
//!
//! Every request carries the ALFRED real-time parameters (`realtime_start`,
//! `realtime_end`, `output_type=1`) so each revision of each observation comes back
//! with its own validity interval:
//!
//! | ALFRED | Canonical |
//! |---|---|
//! | `date` | `observation_date` |
//! | `realtime_start` (midnight UTC) | `known_at` |
//! | `realtime_end` (inclusive; `9999-12-31` = still current) | `realtime_end`: the **next** UTC midnight (core treats it as exclusive); `None` when open |
//! | `realtime_start` | `vintage_id = alfred-<SERIES>-<YYYYMMDD>` |
//!
//! `realtime_end` of the request is clamped to the request's `as_of_date`, so the
//! vendor never returns revisions published after the knowledge cutoff. The API key
//! is a BYOK [`SecretString`] sent as the `api_key` query parameter and never logged.
//! Pages of up to 100,000 observations are fetched until `count` is exhausted.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, MacroObservation, ProviderId,
    ProviderManifest, ProviderOutput, ProviderRequest, SeriesId, VintageId,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::manifest::{parse_manifest, FRED_ALFRED_TOML};
use crate::official::common::{date_to_timestamp, provider_id, timestamp_date};

const PROVIDER: &str = "fred_alfred";
/// Observations endpoint.
pub const DEFAULT_URL: &str = "https://api.stlouisfed.org/fred/series/observations";
/// Maximum observations per call.
pub const PAGE_LIMIT: u64 = 100_000;
/// ALFRED's "beginning of time" for `realtime_start`.
pub const REALTIME_EPOCH: Date = Date::constant(1776, 7, 4);

/// Vendor query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FredQuery {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// FRED series id (e.g. `CPIAUCSL`).
    pub fred_id: String,
    /// First observation date filter.
    pub observation_start: Option<Date>,
    /// Last observation date filter.
    pub observation_end: Option<Date>,
    /// Real-time window start.
    pub realtime_start: Date,
    /// Real-time window end (the knowledge cutoff).
    pub realtime_end: Date,
    /// Knowledge cutoff.
    pub as_of: Timestamp,
}

/// Raw payload: all pages.
#[derive(Debug, Clone)]
pub struct FredPayload {
    /// Page bodies.
    pub pages: Vec<Vec<u8>>,
    /// Originating query.
    pub query: FredQuery,
}

/// FRED/ALFRED provider.
#[derive(Debug, Clone)]
pub struct FredAlfred {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    api_key: SecretString,
    url: String,
}

#[derive(Deserialize)]
struct PageMeta {
    count: u64,
    offset: u64,
}

#[derive(Deserialize)]
struct Page<'a> {
    #[serde(borrow)]
    observations: Vec<Obs<'a>>,
}

#[derive(Deserialize)]
struct Obs<'a> {
    realtime_start: &'a str,
    realtime_end: &'a str,
    date: &'a str,
    value: &'a str,
}

/// Fast `YYYY-MM-DD` parser.
fn ymd(s: &str) -> Result<Date, ProviderError> {
    let b = s.as_bytes();
    let bad = || ProviderError::parse(PROVIDER, format!("bad date `{s}`"));
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return Err(bad());
    }
    let num = |r: std::ops::Range<usize>| -> Result<i16, ProviderError> {
        let mut n = 0i16;
        for &c in &b[r] {
            if !c.is_ascii_digit() {
                return Err(bad());
            }
            n = n * 10 + i16::from(c - b'0');
        }
        Ok(n)
    };
    Date::new(num(0..4)?, num(5..7)? as i8, num(8..10)? as i8).map_err(|_| bad())
}

/// Parses one ALFRED page into canonical bitemporal observations (pure, offline).
///
/// Missing values (`"."`) are skipped; rows whose `realtime_start` is after
/// `query.as_of` are dropped defensively (no look-ahead).
pub fn parse_observations(
    body: &[u8],
    query: &FredQuery,
    source: &ProviderId,
) -> Result<Vec<MacroObservation>, ProviderError> {
    let page: Page<'_> = sonic_rs::from_slice(body)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("observations json: {e}")))?;
    let mut out = Vec::with_capacity(page.observations.len());
    let open_end = Date::constant(9999, 12, 31);
    for obs in page.observations {
        if obs.value == "." {
            continue;
        }
        let value: f64 = obs
            .value
            .parse()
            .map_err(|_| ProviderError::parse(PROVIDER, format!("bad value `{}`", obs.value)))?;
        let rt_start = ymd(obs.realtime_start)?;
        let known_at = date_to_timestamp(rt_start)?;
        if known_at > query.as_of {
            continue;
        }
        let rt_end = ymd(obs.realtime_end)?;
        out.push(MacroObservation {
            series_id: query.series_id.clone(),
            observation_date: ymd(obs.date)?,
            known_at,
            // ALFRED's `realtime_end` is an inclusive date; core's is exclusive.
            realtime_end: if rt_end >= open_end {
                None
            } else {
                let next_day = rt_end
                    .checked_add(jiff::Span::new().days(1))
                    .map_err(|e| ProviderError::parse(PROVIDER, e.to_string()))?;
                Some(date_to_timestamp(next_day)?)
            },
            vintage_id: VintageId::new(format!(
                "alfred-{}-{:04}{:02}{:02}",
                query.fred_id,
                rt_start.year(),
                rt_start.month(),
                rt_start.day()
            ))?,
            value,
            is_preliminary: false,
            source_provider: source.clone(),
            snapshot_sha256: None,
        });
    }
    Ok(out)
}

impl FredAlfred {
    /// Connector with the bundled manifest, public endpoint and a BYOK key.
    pub fn new(gateway: Arc<HttpGateway>, api_key: SecretString) -> Result<Self, ProviderError> {
        Self::with_url(gateway, api_key, DEFAULT_URL)
    }

    /// Connector with a custom endpoint (tests / mirrors).
    pub fn with_url(
        gateway: Arc<HttpGateway>,
        api_key: SecretString,
        url: &str,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            manifest: parse_manifest(FRED_ALFRED_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            api_key,
            url: url.to_owned(),
        })
    }

    fn page_request(
        &self,
        q: &FredQuery,
        offset: u64,
    ) -> Result<GatewayRequest, ProviderError> {
        let mut req = GatewayRequest::new(PROVIDER, &self.url)?
            .with_query("series_id", q.fred_id.as_str())
            .with_query("file_type", "json")
            .with_query("realtime_start", q.realtime_start.to_string())
            .with_query("realtime_end", q.realtime_end.to_string())
            .with_query("output_type", "1")
            .with_query("limit", PAGE_LIMIT.to_string())
            .with_query("offset", offset.to_string())
            .with_auth(Auth::Query {
                name: "api_key",
                value: self.api_key.clone(),
            });
        if let Some(s) = q.observation_start {
            req = req.with_query("observation_start", s.to_string());
        }
        if let Some(e) = q.observation_end {
            req = req.with_query("observation_end", e.to_string());
        }
        Ok(req)
    }
}

impl DataProvider for FredAlfred {
    type VendorQuery = FredQuery;
    type RawPayload = FredPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(ProviderError::Unsupported(
                "fred_alfred serves macro:pit:<SERIES> only".into(),
            )
            .into());
        };
        let fred_id = series_id
            .as_str()
            .strip_prefix("fred.")
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .ok_or_else(|| {
                ProviderError::Unsupported(format!("unknown FRED series `{series_id}`"))
            })?;
        let cutoff = timestamp_date(req.as_of_date)?;
        Ok(FredQuery {
            series_id: series_id.clone(),
            fred_id: fred_id.to_owned(),
            observation_start: req.start,
            observation_end: req.end,
            realtime_start: REALTIME_EPOCH,
            realtime_end: cutoff,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let mut pages = Vec::new();
        let mut offset = 0u64;
        loop {
            let resp = self.gateway.get(&self.page_request(query, offset)?).await?;
            let meta: PageMeta = sonic_rs::from_slice(&resp.body)
                .map_err(|e| ProviderError::parse(PROVIDER, format!("page meta: {e}")))?;
            pages.push(resp.body);
            let next = meta.offset + PAGE_LIMIT;
            if next >= meta.count {
                break;
            }
            offset = next;
        }
        Ok(FredPayload {
            pages,
            query: query.clone(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let mut all = Vec::new();
        for page in &raw.pages {
            all.extend(parse_observations(page, &raw.query, &self.id)?);
        }
        Ok(ProviderOutput::MacroObservations(all))
    }
}
