//! IBGE SIDRA / Agregados v3 connector (`servicodados.ibge.gov.br`).
//!
//! Canonical series id: `ibge.sidra.<agregado>.<variavel>` (IPCA monthly variation is
//! `ibge.sidra.7060.63`; quarterly GDP is `ibge.sidra.5932.6564`).
//!
//! * `AAAAMM` period codes become `jiff::civil::Date` (first day of the month);
//!   quarterly tables use `AAAATT` (`TT` = 01..04) mapped to the first month of the
//!   quarter.
//! * Requests are chunked by [`plan_chunks`] so that one call never asks for
//!   `>= 100,000` values (IBGE's hard cap is exceeded at 100,000).
//! * `known_at` is the ingestion instant (`as_of_date`): the Agregados API exposes no
//!   release timestamp, so a re-fetch is a new vintage `ibge-<agregado>-<var>-<YYYYMMDD>`.
//! * The IBGE release calendar is not ingested (no canonical calendar type exists in
//!   `sentinel-core` yet); see the handoff `open_risks`.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, MacroObservation, ProviderId,
    ProviderManifest, ProviderOutput, ProviderRequest, SeriesId, VintageId,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::manifest::{parse_manifest, IBGE_TOML};
use crate::official::common::{provider_id, timestamp_date};

const PROVIDER: &str = "ibge";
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
    /// Periodicity of the table.
    pub periodicity: Periodicity,
    /// Inclusive `(first, last)` period code ranges, one per call.
    pub chunks: Vec<(String, String)>,
    /// Ingestion instant.
    pub as_of: Timestamp,
}

/// Raw payload: one body per chunk.
#[derive(Debug, Clone)]
pub struct IbgePayload {
    /// Response bodies.
    pub bodies: Vec<Vec<u8>>,
    /// Originating query.
    pub query: IbgeQuery,
}

/// IBGE provider.
#[derive(Debug, Clone)]
pub struct Ibge {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    base_url: String,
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
            base_url: base.trim_end_matches('/').to_owned(),
        })
    }

    /// Parses every chunk body into canonical observations (pure, offline).
    pub fn parse_payload(&self, raw: &IbgePayload) -> Result<Vec<MacroObservation>, ProviderError> {
        let q = &raw.query;
        let as_of = timestamp_date(q.as_of)?;
        let vintage = VintageId::new(format!(
            "ibge-{}-{}-{:04}{:02}{:02}",
            q.agregado,
            q.variavel,
            as_of.year(),
            as_of.month(),
            as_of.day()
        ))?;
        let mut out = Vec::new();
        for body in &raw.bodies {
            let vars: Vec<Variable> = sonic_rs::from_slice(body)
                .map_err(|e| ProviderError::parse(PROVIDER, format!("agregados json: {e}")))?;
            for var in vars {
                for res in var.resultados {
                    for serie in res.series {
                        for (code, value) in serie.serie {
                            // "-", "..", "...", "X" mark missing / suppressed values.
                            let Ok(value) = value.trim().parse::<f64>() else {
                                continue;
                            };
                            out.push(MacroObservation {
                                series_id: q.series_id.clone(),
                                observation_date: parse_period(&code, q.periodicity)?,
                                known_at: q.as_of,
                                realtime_end: None,
                                vintage_id: vintage.clone(),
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
        Ok(out)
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
        let rest = series_id.as_str().strip_prefix("ibge.sidra.").ok_or_else(bad)?;
        let (agregado, variavel) = rest.split_once('.').ok_or_else(bad)?;
        let agregado: u32 = agregado.parse().map_err(|_| bad())?;
        let variavel: u32 = variavel.parse().map_err(|_| bad())?;
        let periodicity = periodicity_of(agregado);
        let as_of_date = timestamp_date(req.as_of_date)?;
        let end = req.end.unwrap_or(as_of_date);
        let start = req
            .start
            .unwrap_or_else(|| Date::constant(1994, 1, 1));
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
            let request =
                GatewayRequest::new(PROVIDER, &url)?.with_query("localidades", "N1[all]");
            bodies.push(self.gateway.get(&request).await?.body);
        }
        Ok(IbgePayload {
            bodies,
            query: query.clone(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        Ok(ProviderOutput::MacroObservations(self.parse_payload(&raw)?))
    }
}
