//! IBGE SIDRA / Agregados v3 connector (`servicodados.ibge.gov.br`).
//!
//! Canonical series id: `ibge.sidra.<agregado>.<variavel>` (IPCA monthly variation is
//! `ibge.sidra.7060.63` since 2020 or `ibge.sidra.1737.63` since 1979; quarterly GDP is
//! `ibge.sidra.5932.6564`, requested with its [`DEFAULT_CLASSIFICATIONS`] row).
//!
//! * `AAAAMM` period codes become `jiff::civil::Date` (first day of the month);
//!   quarterly tables use `AAAATT` (`TT` = 01..04) mapped to the first month of the
//!   quarter.
//! * Requests are chunked by [`plan_chunks`] so that one call never asks for
//!   `>= 100,000` values (IBGE's hard cap is exceeded at 100,000).
//! * Bitemporality (Amendment A3, Rule D3): the Agregados API has no vintage API and no
//!   release timestamp, so `known_at` is the **first-capture instant** from the
//!   injectable [`Clock`] (never the request's `as_of_date`) and
//!   `vintage_id = ibge-<agregado>-<variavel>-<capture ts>-<sha256(date|value)>`, which
//!   keeps same-day revisions distinct. Historical point-in-time queries before the first
//!   capture return nothing. The release calendar ([`Ibge::fetch_release_calendar`],
//!   SPEC-0028 §4.5.3) gives the official release instant the vintage fold
//!   (`crate::vintage`) uses for the `Official` basis.
//! * SIDRA missing markers ([`MISSING_MARKERS`]) omit the observation and are counted in
//!   [`ParseStats::missing`]; any other unparseable or non-finite value is a `Parse`
//!   error (SPEC-0028 §4.5.3).
//! * Query path: `transform_data` (the `DataProvider` / TET entrypoint) keeps only rows
//!   visible at the request's mandatory as-of cutoff
//!   ([`MacroObservation::is_visible_as_of`], core's PIT semantics); a cutoff before
//!   the first capture is empty. [`Ibge::parse_payload`] is the ingestion path and
//!   returns every capture-stamped vintage unchanged.
//! * Multi-variable requests are planned with [`plan_chunks`] (`variables x localities`);
//!   the connector currently issues one variable per series id (see [`IbgeQuery::variables`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, MacroObservation, ProviderId,
    ProviderManifest, ProviderOutput, ProviderRequest, SeriesId,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::manifest::{parse_manifest, IBGE_TOML};
use crate::official::clock::{capture_vintage, system_clock, Clock};
use crate::official::common::{provider_id, timestamp_date};

pub mod calendar;

pub use calendar::{
    parse_calendar_page, parse_divulgacao, parse_divulgacao_full, release_known_at, Divulgacao,
    IbgeRelease, CALENDAR_MAX_PAGES, CALENDAR_PAGE_SIZE, CALENDAR_URL, IBGE_RELEASE_PRODUCTS,
};

const PROVIDER: &str = "ibge";
/// SIDRA markers of a missing / suppressed value (not an error).
pub const MISSING_MARKERS: [&str; 7] = ["-", "--", "...", "..", "x", "X", ""];

/// Counters of one parse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParseStats {
    /// Values omitted because they were a [`MISSING_MARKERS`] entry.
    pub missing: usize,
}
/// Agregados v3 root.
pub const DEFAULT_BASE_URL: &str = "https://servicodados.ibge.gov.br/api/v3/agregados";
/// IBGE cap: a single call must return strictly fewer values than this.
pub const VALUE_CAP: usize = 100_000;

/// Period granularity of a SIDRA table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Periodicity {
    /// `AAAAMM`.
    Monthly,
    /// `AAAATT`, `TT` in `01..=04`.
    Quarterly,
}

/// Vendor query: one or more chunked calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IbgeQuery {
    /// Canonical series id.
    pub series_id: SeriesId,
    /// SIDRA table (`agregado`).
    pub agregado: u32,
    /// Variable id.
    pub variavel: u32,
    /// Number of variables requested per call (1 for the catalog series).
    pub variables: usize,
    /// Periodicity of the table.
    pub periodicity: Periodicity,
    /// Inclusive `(first, last)` period code ranges, one per call.
    pub chunks: Vec<(String, String)>,
    /// Knowledge cutoff requested by the caller (window default only; never `known_at`).
    pub as_of: Timestamp,
}

/// Raw payload: one body per chunk.
#[derive(Debug, Clone)]
pub struct IbgePayload {
    /// Response bodies.
    pub bodies: Vec<Vec<u8>>,
    /// Originating query.
    pub query: IbgeQuery,
    /// First-capture instant (injectable clock, taken when the bodies were received).
    pub captured_at: Timestamp,
}

/// IBGE provider.
#[derive(Debug, Clone)]
pub struct Ibge {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    clock: Arc<dyn Clock>,
    base_url: String,
    calendar_url: String,
}

#[derive(Deserialize)]
struct Variable {
    resultados: Vec<Resultado>,
}

#[derive(Deserialize)]
struct Resultado {
    series: Vec<Serie>,
}

#[derive(Deserialize)]
struct Serie {
    serie: BTreeMap<String, String>,
}

/// `(agregado, variavel, classificacao)`: the SIDRA classification a catalog series must
/// request. Without it, 5932 / 6564 answers only the `..` marker for every quarter (the
/// default category of classification 11255 "Setores e subsetores" is empty); 90707 is
/// "PIB a preços de mercado" (verified against the live API, 2026-12-09).
pub const DEFAULT_CLASSIFICATIONS: &[(u32, u32, &str)] = &[(5932, 6564, "11255[90707]")];

fn classification_of(agregado: u32, variavel: u32) -> Option<&'static str> {
    DEFAULT_CLASSIFICATIONS
        .iter()
        .find(|(a, v, _)| *a == agregado && *v == variavel)
        .map(|(_, _, c)| *c)
}

/// Quarterly SIDRA tables we know of; everything else is monthly.
fn periodicity_of(agregado: u32) -> Periodicity {
    match agregado {
        5932 | 1620 | 1621 => Periodicity::Quarterly,
        _ => Periodicity::Monthly,
    }
}

/// `AAAAMM` (monthly) or `AAAATT` (quarterly) -> first day of the period.
pub fn parse_period(code: &str, periodicity: Periodicity) -> Result<Date, ProviderError> {
    let bad = || ProviderError::parse(PROVIDER, format!("bad period code `{code}`"));
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let year: i16 = code[..4].parse().map_err(|_| bad())?;
    let part: i8 = code[4..].parse().map_err(|_| bad())?;
    let month = match periodicity {
        Periodicity::Monthly => part,
        Periodicity::Quarterly => {
            if !(1..=4).contains(&part) {
                return Err(bad());
            }
            (part - 1) * 3 + 1
        }
    };
    Date::new(year, month, 1).map_err(|_| bad())
}

fn period_code(date: Date, periodicity: Periodicity) -> String {
    match periodicity {
        Periodicity::Monthly => format!("{:04}{:02}", date.year(), date.month()),
        Periodicity::Quarterly => {
            format!("{:04}{:02}", date.year(), (date.month() - 1) / 3 + 1)
        }
    }
}

/// Enumerates period codes from `start` to `end` inclusive.
pub fn periods_between(
    start: Date,
    end: Date,
    periodicity: Periodicity,
) -> Result<Vec<String>, ProviderError> {
    let (mut y, mut m) = (i32::from(start.year()), i32::from(start.month()));
    let step = match periodicity {
        Periodicity::Monthly => 1,
        Periodicity::Quarterly => {
            m = (m - 1) / 3 * 3 + 1;
            3
        }
    };
    let mut out = Vec::new();
    loop {
        let date = Date::new(y as i16, m as i8, 1)
            .map_err(|e| ProviderError::Unsupported(e.to_string()))?;
        if date > end {
            break;
        }
        out.push(period_code(date, periodicity));
        m += step;
        if m > 12 {
            m -= 12;
            y += 1;
        }
    }
    Ok(out)
}

/// Splits `periods` into `(first, last)` ranges so each call returns **strictly fewer**
/// than `cap` values (`periods x variables x localities < cap`).
pub fn plan_chunks(
    periods: &[String],
    variables: usize,
    localities: usize,
    cap: usize,
) -> Result<Vec<(String, String)>, ProviderError> {
    let per_period = variables.saturating_mul(localities).max(1);
    if per_period >= cap {
        return Err(ProviderError::Unsupported(format!(
            "a single period already yields {per_period} values (cap {cap})"
        )));
    }
    let max_periods = (cap - 1) / per_period;
    Ok(periods
        .chunks(max_periods)
        .filter_map(|c| Some((c.first()?.clone(), c.last()?.clone())))
        .collect())
}

impl Ibge {
    /// Connector with the bundled manifest and public endpoint.
    pub fn new(gateway: Arc<HttpGateway>) -> Result<Self, ProviderError> {
        Self::with_base_url(gateway, DEFAULT_BASE_URL)
    }

    /// Connector with a custom endpoint (tests / mirrors).
    pub fn with_base_url(gateway: Arc<HttpGateway>, base: &str) -> Result<Self, ProviderError> {
        Ok(Self {
            manifest: parse_manifest(IBGE_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            clock: system_clock(),
            base_url: base.trim_end_matches('/').to_owned(),
            calendar_url: CALENDAR_URL.to_owned(),
        })
    }

    /// Replaces the release-calendar endpoint (tests / mirrors).
    #[must_use]
    pub fn with_calendar_url(mut self, url: &str) -> Self {
        url.clone_into(&mut self.calendar_url);
        self
    }

    /// Release calendar between `from` and `to`: pages from 1 until a page is empty, at
    /// most [`CALENDAR_MAX_PAGES`] pages (an 11th page is never requested).
    pub async fn fetch_release_calendar(
        &self,
        from: Date,
        to: Date,
    ) -> Result<Vec<IbgeRelease>, ProviderError> {
        if from > to {
            return Err(ProviderError::Unsupported("start after end".into()));
        }
        let mdy = |d: Date| format!("{:02}-{:02}-{:04}", d.month(), d.day(), d.year());
        let mut out = Vec::new();
        for page in 1..=CALENDAR_MAX_PAGES {
            let request = GatewayRequest::new(PROVIDER, &self.calendar_url)?
                .with_query("qtd", CALENDAR_PAGE_SIZE.to_string())
                .with_query("page", page.to_string())
                .with_query("de", mdy(from))
                .with_query("ate", mdy(to));
            let body = self.gateway.get(&request).await?.body;
            let (rows, items) = parse_calendar_page(&body)?;
            if items == 0 {
                break;
            }
            out.extend(rows);
        }
        Ok(out)
    }

    /// Replaces the clock used for first-capture stamping (tests use a fixed clock).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Parses every chunk body into canonical observations (pure, offline).
    pub fn parse_payload(&self, raw: &IbgePayload) -> Result<Vec<MacroObservation>, ProviderError> {
        self.parse_payload_with_stats(raw).map(|(obs, _)| obs)
    }

    /// [`Ibge::parse_payload`] plus the count of omitted missing-marker values.
    pub fn parse_payload_with_stats(
        &self,
        raw: &IbgePayload,
    ) -> Result<(Vec<MacroObservation>, ParseStats), ProviderError> {
        let mut stats = ParseStats::default();
        let q = &raw.query;
        let captured = raw.captured_at;
        let prefix = format!("ibge-{}-{}", q.agregado, q.variavel);
        let mut out = Vec::new();
        for body in &raw.bodies {
            let vars: Vec<Variable> = sonic_rs::from_slice(body)
                .map_err(|e| ProviderError::parse(PROVIDER, format!("agregados json: {e}")))?;
            for var in vars {
                for res in var.resultados {
                    for serie in res.series {
                        for (code, value) in serie.serie {
                            let text = value.trim();
                            if MISSING_MARKERS.contains(&text) {
                                stats.missing += 1;
                                continue;
                            }
                            let value = text
                                .parse::<f64>()
                                .ok()
                                .filter(|v| v.is_finite())
                                .ok_or_else(|| {
                                    ProviderError::parse(
                                        PROVIDER,
                                        format!("bad SIDRA value `{text}` for period {code}"),
                                    )
                                })?;
                            let observation_date = parse_period(&code, q.periodicity)?;
                            out.push(MacroObservation {
                                series_id: q.series_id.clone(),
                                observation_date,
                                known_at: captured,
                                realtime_end: None,
                                vintage_id: capture_vintage(
                                    &prefix,
                                    captured,
                                    &format!("{observation_date}|{value}"),
                                )?,
                                value,
                                is_preliminary: false,
                                source_provider: self.id.clone(),
                                snapshot_sha256: None,
                            });
                        }
                    }
                }
            }
        }
        out.sort_by_key(|o| o.observation_date);
        Ok((out, stats))
    }
}

impl DataProvider for Ibge {
    type VendorQuery = IbgeQuery;
    type RawPayload = IbgePayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(
                ProviderError::Unsupported("ibge serves macro:pit:<SERIES> only".into()).into(),
            );
        };
        let bad = || ProviderError::Unsupported(format!("unknown IBGE series `{series_id}`"));
        let rest = series_id
            .as_str()
            .strip_prefix("ibge.sidra.")
            .ok_or_else(bad)?;
        let (agregado, variavel) = rest.split_once('.').ok_or_else(bad)?;
        let agregado: u32 = agregado.parse().map_err(|_| bad())?;
        let variavel: u32 = variavel.parse().map_err(|_| bad())?;
        let periodicity = periodicity_of(agregado);
        let as_of_date = timestamp_date(req.as_of_date)?;
        let end = req.end.unwrap_or(as_of_date);
        let start = req.start.unwrap_or_else(|| Date::constant(1994, 1, 1));
        if start > end {
            return Err(ProviderError::Unsupported("start after end".into()).into());
        }
        let periods = periods_between(start, end, periodicity)?;
        // One variable, one locality (`N1[all]` = Brazil).
        let chunks = plan_chunks(&periods, 1, 1, VALUE_CAP)?;
        Ok(IbgeQuery {
            series_id: series_id.clone(),
            agregado,
            variavel,
            variables: 1,
            periodicity,
            chunks,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let mut bodies = Vec::with_capacity(query.chunks.len());
        for (first, last) in &query.chunks {
            let url = format!(
                "{}/{}/periodos/{first}-{last}/variaveis/{}",
                self.base_url, query.agregado, query.variavel
            );
            let mut request =
                GatewayRequest::new(PROVIDER, &url)?.with_query("localidades", "N1[all]");
            if let Some(classification) = classification_of(query.agregado, query.variavel) {
                request = request.with_query("classificacao", classification);
            }
            bodies.push(self.gateway.get(&request).await?.body);
        }
        Ok(IbgePayload {
            bodies,
            query: query.clone(),
            captured_at: self.clock.now(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let mut obs = self.parse_payload(&raw)?;
        // D3 / A3: the query path never returns a row known after the request cutoff.
        obs.retain(|o| o.is_visible_as_of(raw.query.as_of));
        Ok(ProviderOutput::MacroObservations(obs))
    }
}
