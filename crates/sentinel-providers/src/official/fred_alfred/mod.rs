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
//! | `realtime_start` (date only) | `known_at`: start of `realtime_start + 1 day` in `America/Chicago` |
//! | `realtime_end` (inclusive; `9999-12-31` = still current) | `realtime_end`: start of `realtime_end + 2 days` in `America/Chicago` (the next vintage's `known_at`; core treats it as exclusive); `None` when open |
//! | `realtime_start` | `vintage_id = alfred-<SERIES>-<YYYYMMDD>` |
//!
//! `realtime_end` of the request is clamped to the request's `as_of_date`, so the
//! vendor never returns revisions published after the knowledge cutoff, and
//! [`DataProvider::transform_data`] keeps only observations visible at `as_of`
//! (`MacroObservation::is_visible_as_of`, SPEC-0028 §4.6.5).
//!
//! **Date mapping (Rule D3, SPEC-0028 §4.6.5).** FRED publishes `realtime_*` as dates
//! without a time of day, and its own timestamps carry US Central offsets, so the
//! source zone is `America/Chicago`. A date-only publication maps to the start of the
//! next day in that zone (DST-aware, `.later()` on ambiguity); midnight UTC of the date
//! would be look-ahead. The API key
//! is a BYOK [`SecretString`] sent as the `api_key` query parameter and never logged.
//! Pages of up to 100,000 observations are fetched until `count` is exhausted.

use std::sync::Arc;

pub mod chunking;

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
use crate::official::common::{date_known_at, provider_id, timestamp_date};

const PROVIDER: &str = "fred_alfred";
/// Observations endpoint.
pub const DEFAULT_URL: &str = "https://api.stlouisfed.org/fred/series/observations";
/// Maximum observations per call.
pub const PAGE_LIMIT: u64 = 100_000;
/// Maximum release dates per `fred/release/dates` call (SPEC-0031 §4.7.4).
pub const RELEASE_DATES_LIMIT: u64 = 10_000;
/// Upper bound on `fred/release/dates` pages per call.
const MAX_RELEASE_DATE_PAGES: usize = 16;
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

/// One scheduled release date returned by `fred/release/dates` (SPEC-0031 §4.7.4).
///
/// Per FRED API docs: *"release dates are published by data sources and do not
/// necessarily represent when data will be available on the FRED or ALFRED websites."*
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FredReleaseDate {
    /// FRED numeric `release_id`.
    pub release_id: u32,
    /// Scheduled release date (date-only; US agencies use `America/New_York`).
    pub date: Date,
}

#[derive(Deserialize)]
struct ReleaseDatesPage<'a> {
    count: u64,
    #[serde(borrow)]
    release_dates: Vec<RawReleaseDate<'a>>,
}

#[derive(Deserialize)]
struct RawReleaseDate<'a> {
    release_id: u32,
    date: &'a str,
}

/// FRED's source time zone (IANA).
pub const FRED_TZ: &str = "America/Chicago";

fn chicago() -> Result<&'static jiff::tz::TimeZone, ProviderError> {
    static TZ: std::sync::OnceLock<Result<jiff::tz::TimeZone, String>> = std::sync::OnceLock::new();
    TZ.get_or_init(|| jiff::tz::TimeZone::get(FRED_TZ).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| ProviderError::Unsupported(format!("{FRED_TZ} timezone unavailable: {e}")))
}

/// `known_at` of an ALFRED `realtime_start` date: the start of the next day in
/// `America/Chicago` (SPEC-0028 §4.6.5).
pub fn realtime_start_known_at(realtime_start: Date) -> Result<Timestamp, ProviderError> {
    date_known_at(realtime_start, chicago()?)
}

/// Exclusive end of an inclusive ALFRED `realtime_end` date E: the start of E + 2
/// days in `America/Chicago`, i.e. the `known_at` of the vintage starting on E + 1.
pub fn realtime_end_exclusive(realtime_end: Date) -> Result<Timestamp, ProviderError> {
    let day_after = realtime_end
        .tomorrow()
        .map_err(|e| ProviderError::parse(PROVIDER, e.to_string()))?;
    date_known_at(day_after, chicago()?)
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
        let known_at = realtime_start_known_at(rt_start)?;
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
                Some(realtime_end_exclusive(rt_end)?)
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

/// Validates a raw FRED series id (`[A-Za-z0-9_]+`).
fn valid_fred_id(fred_id: &str) -> Result<(), ProviderError> {
    if !fred_id.is_empty()
        && fred_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        Ok(())
    } else {
        Err(ProviderError::Unsupported(format!(
            "invalid FRED series id `{fred_id}`"
        )))
    }
}

/// Converts merged [`chunking::AlfredRun`]s into canonical bitemporal observations
/// (pure, offline).
///
/// Maps `known_at`, exclusive `realtime_end` and `alfred-<SERIES>-<YYYYMMDD>` vintage
/// ids identically to [`parse_observations`] (SPEC-0028 §4.6.5). Runs whose `known_at`
/// is after `captured_at` — including any run stamped with today's Chicago date, whose
/// visibility starts tomorrow — are dropped defensively (Rule D3).
pub fn runs_to_observations(
    runs: &[chunking::AlfredRun],
    fred_id: &str,
    captured_at: Timestamp,
) -> Result<Vec<MacroObservation>, ProviderError> {
    valid_fred_id(fred_id)?;
    let series_id = SeriesId::new(format!("fred.{fred_id}"))?;
    let source = provider_id(PROVIDER)?;
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        let known_at = realtime_start_known_at(run.realtime_start)?;
        if known_at > captured_at {
            continue;
        }
        let realtime_end = if run.realtime_end >= chunking::OPEN_END {
            None
        } else {
            Some(realtime_end_exclusive(run.realtime_end)?)
        };
        out.push(MacroObservation {
            series_id: series_id.clone(),
            observation_date: run.observation_date,
            known_at,
            realtime_end,
            vintage_id: VintageId::new(format!(
                "alfred-{fred_id}-{:04}{:02}{:02}",
                run.realtime_start.year(),
                run.realtime_start.month(),
                run.realtime_start.day()
            ))?,
            value: run.value,
            is_preliminary: false,
            source_provider: source.clone(),
            snapshot_sha256: None,
        });
    }
    Ok(out)
}

/// Parses one `fred/release/dates` JSON page into `(count, rows)` (pure, offline).
pub fn parse_release_dates(body: &[u8]) -> Result<(u64, Vec<FredReleaseDate>), ProviderError> {
    let page: ReleaseDatesPage<'_> = sonic_rs::from_slice(body)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("release_dates json: {e}")))?;
    let mut out = Vec::with_capacity(page.release_dates.len());
    for row in page.release_dates {
        out.push(FredReleaseDate {
            release_id: row.release_id,
            date: ymd(row.date)?,
        });
    }
    Ok((page.count, out))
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

    fn page_request(&self, q: &FredQuery, offset: u64) -> Result<GatewayRequest, ProviderError> {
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

/// Parses a latest-vintage `series/observations` page into ascending `(date, value)`
/// pairs (FRED writes a missing value as `.`).
///
/// # Errors
/// [`ProviderError::Parse`] when the body is not an observations page.
pub fn parse_latest(body: &[u8]) -> Result<Vec<(Date, f64)>, ProviderError> {
    #[derive(serde::Deserialize)]
    struct Obs<'a> {
        #[serde(borrow)]
        date: &'a str,
        #[serde(borrow)]
        value: &'a str,
    }
    #[derive(serde::Deserialize)]
    struct Page<'a> {
        #[serde(borrow)]
        observations: Vec<Obs<'a>>,
    }
    let page: Page<'_> = sonic_rs::from_slice(body)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("observations json: {e}")))?;
    let mut out: Vec<(Date, f64)> = page
        .observations
        .iter()
        .filter_map(|o| {
            let d: Date = o.date.parse().ok()?;
            let v: f64 = o.value.trim().parse().ok()?;
            v.is_finite().then_some((d, v))
        })
        .collect();
    out.sort_by_key(|p| p.0);
    out.dedup_by_key(|p| p.0);
    Ok(out)
}

impl FredAlfred {
    /// The latest vintage of `fred_id` from `start` on (display boards; no revision
    /// history). `frequency` (`w`, `m`, …) asks FRED to aggregate (average) first.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn fetch_latest(
        &self,
        fred_id: &str,
        start: Date,
        frequency: Option<&str>,
    ) -> Result<Vec<(Date, f64)>, ProviderError> {
        let mut req = self
            .keyed(&self.url, fred_id)?
            .with_query("observation_start", start.to_string())
            .with_query("limit", "100000");
        if let Some(f) = frequency {
            req = req.with_query("frequency", f);
        }
        parse_latest(&self.gateway.get(&req).await?.body)
    }
}

impl FredAlfred {
    fn vintage_dates_url(&self) -> Result<String, ProviderError> {
        self.url
            .strip_suffix("/observations")
            .map(|root| format!("{root}/vintagedates"))
            .ok_or_else(|| {
                ProviderError::InvalidConfig("FRED url must end with /observations".into())
            })
    }

    fn release_dates_url(&self) -> Result<String, ProviderError> {
        self.url
            .strip_suffix("/series/observations")
            .map(|root| format!("{root}/release/dates"))
            .ok_or_else(|| {
                ProviderError::InvalidConfig("FRED url must end with /series/observations".into())
            })
    }

    fn keyed(&self, url: &str, fred_id: &str) -> Result<GatewayRequest, ProviderError> {
        Ok(GatewayRequest::new(PROVIDER, url)?
            .with_query("series_id", fred_id)
            .with_query("file_type", "json")
            .with_auth(Auth::Query {
                name: "api_key",
                value: self.api_key.clone(),
            }))
    }

    /// Every vintage run of `fred_id` in `[since.unwrap_or(REALTIME_EPOCH), cutoff]`,
    /// fetched in real-time windows of at most `max_vintages` vintage dates (SPEC-0028
    /// §4.6.4; pass [`chunking::MAX_VINTAGES`]) and merged across window boundaries.
    ///
    /// Calls: `series/vintagedates` (paged by [`chunking::VD_LIMIT`]), then
    /// `series/observations` with `output_type=1` per window (paged by
    /// [`chunking::OBS_LIMIT`]). Returns empty without network I/O when `since > cutoff`.
    pub async fn fetch_vintage_runs(
        &self,
        fred_id: &str,
        since: Option<Date>,
        cutoff: Date,
        max_vintages: usize,
    ) -> Result<Vec<chunking::AlfredRun>, ProviderError> {
        let rt_start = since.unwrap_or(REALTIME_EPOCH);
        if rt_start > cutoff {
            return Ok(Vec::new());
        }
        let vd_url = self.vintage_dates_url()?;
        let mut dates = Vec::new();
        let mut offset = 0u64;
        loop {
            let req = self
                .keyed(&vd_url, fred_id)?
                .with_query("realtime_start", rt_start.to_string())
                .with_query("realtime_end", cutoff.to_string())
                .with_query("limit", chunking::VD_LIMIT.to_string())
                .with_query("offset", offset.to_string());
            let body = self.gateway.get(&req).await?.body;
            let (count, page) = chunking::parse_vintage_dates(&body)?;
            let got = page.len() as u64;
            dates.extend(page);
            offset = offset.saturating_add(got);
            if got == 0 || offset >= count {
                break;
            }
        }
        let mut runs = Vec::new();
        for (start, end) in chunking::alfred_windows(&dates, max_vintages)? {
            let end = end.min(cutoff);
            let mut offset = 0u64;
            loop {
                let req = self
                    .keyed(&self.url, fred_id)?
                    .with_query("realtime_start", start.to_string())
                    .with_query("realtime_end", end.to_string())
                    .with_query("output_type", "1")
                    .with_query("limit", chunking::OBS_LIMIT.to_string())
                    .with_query("offset", offset.to_string());
                let body = self.gateway.get(&req).await?.body;
                let meta: PageMeta = sonic_rs::from_slice(&body)
                    .map_err(|e| ProviderError::parse(PROVIDER, format!("page meta: {e}")))?;
                runs.extend(chunking::parse_runs(&body)?);
                let next = offset.saturating_add(chunking::OBS_LIMIT);
                if next >= meta.count {
                    break;
                }
                offset = next;
            }
        }
        Ok(chunking::merge_runs(runs))
    }

    /// Scheduled release dates for one FRED `release_id` within `[from, to]` inclusive
    /// (SPEC-0031 §4.7.4 lean surface).
    ///
    /// Per FRED API docs: *"release dates are published by data sources and do not
    /// necessarily represent when data will be available on the FRED or ALFRED websites."*
    ///
    /// Uses `include_release_dates_with_no_data=true` so upcoming dates are returned,
    /// windows the request by `[from, to]` and filters defensively on the client side.
    /// Returns empty without network I/O when `from > to`.
    pub async fn fetch_release_dates(
        &self,
        release_id: u32,
        from: Date,
        to: Date,
    ) -> Result<Vec<Date>, ProviderError> {
        if from > to {
            return Ok(Vec::new());
        }
        let url = self.release_dates_url()?;
        let mut out = Vec::new();
        let mut offset = 0u64;
        for _ in 0..MAX_RELEASE_DATE_PAGES {
            let req = GatewayRequest::new(PROVIDER, &url)?
                .with_query("release_id", release_id.to_string())
                .with_query("file_type", "json")
                .with_query("realtime_start", from.to_string())
                .with_query("realtime_end", to.to_string())
                .with_query("include_release_dates_with_no_data", "true")
                .with_query("sort_order", "asc")
                .with_query("limit", RELEASE_DATES_LIMIT.to_string())
                .with_query("offset", offset.to_string())
                .with_auth(Auth::Query {
                    name: "api_key",
                    value: self.api_key.clone(),
                });
            let body = self.gateway.get(&req).await?.body;
            let (count, page) = parse_release_dates(&body)?;
            let got = page.len() as u64;
            out.extend(
                page.into_iter()
                    .filter(|r| r.release_id == release_id && r.date >= from && r.date <= to)
                    .map(|r| r.date),
            );
            offset = offset.saturating_add(got);
            if got == 0 || offset >= count {
                break;
            }
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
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
        // SPEC-0028 §4.6.5: only vintages visible at the knowledge cutoff.
        all.retain(|o| o.is_visible_as_of(raw.query.as_of));
        Ok(ProviderOutput::MacroObservations(all))
    }
}
