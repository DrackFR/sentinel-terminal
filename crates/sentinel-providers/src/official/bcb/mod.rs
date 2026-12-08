//! BCB SGS (`api.bcb.gov.br`) and Olinda Focus (`olinda.bcb.gov.br`) connector.
//!
//! Canonical series ids: `bcb.sgs.<code>` (e.g. `bcb.sgs.432` Selic target,
//! `bcb.sgs.24363` IBC-Br, `bcb.sgs.1` PTAX USD sell) and `bcb.focus.<INDICATOR>`.
//!
//! # Vendor quirk guard (preliminary months)
//!
//! SGS publishes the **current, unfinished calendar month** of monthly series with
//! partial data. "Current" is evaluated in `America/Sao_Paulo` (jiff bundled tzdb) at
//! the capture instant: every monthly observation whose month is `>=` that month is
//! flagged `is_preliminary = true`; with [`BcbConfig::drop_preliminary`] they are
//! filtered out instead.
//!
//! # Bitemporality (Amendment A3, Rule D3)
//!
//! SGS/Olinda expose no vintage API, so `known_at` is the **first-capture instant** from
//! the injectable [`Clock`] (never the request's `as_of_date`), and
//! `vintage_id = <series>-<capture ts>-<sha256(date|value)>` keeps same-day revisions
//! distinct. Historical point-in-time queries before the first capture therefore return
//! nothing for these sources (accepted consequence).
//!
//! Two paths:
//!
//! * **Ingestion:** [`Bcb::parse_payload`] returns every capture-stamped vintage, to be
//!   persisted as-is.
//! * **Query (`DataProvider` / TET):** `transform_data` answers the request's
//!   mandatory as-of cutoff and keeps only rows visible at it
//!   ([`MacroObservation::is_visible_as_of`]: `known_at <= as_of` and `as_of <
//!   realtime_end`, core's PIT semantics). A cutoff before the first capture is empty.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, MacroObservation, ProviderId,
    ProviderManifest, ProviderOutput, ProviderRequest, SeriesId,
};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::manifest::{parse_manifest, BCB_TOML};
use crate::official::clock::{capture_vintage, system_clock, Clock};
use crate::official::common::{provider_id, timestamp_date};

const PROVIDER: &str = "bcb";
/// SGS REST root.
pub const SGS_BASE_URL: &str = "https://api.bcb.gov.br/dados/serie/bcdata.sgs";
/// Olinda Focus (monthly market expectations) endpoint.
pub const FOCUS_URL: &str =
    "https://olinda.bcb.gov.br/olinda/servico/Expectativas/versao/v1/odata/ExpectativaMercadoMensais";

/// Publication frequency of an SGS series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frequency {
    /// One observation per business day.
    Daily,
    /// One observation per calendar month (current month is preliminary).
    Monthly,
}

/// What to fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BcbSeries {
    /// SGS series by numeric code.
    Sgs {
        /// SGS code.
        code: u32,
        /// Frequency (drives the preliminary guard).
        frequency: Frequency,
    },
    /// Olinda Focus median expectation of an indicator (e.g. `IPCA`).
    Focus {
        /// Indicator name.
        indicator: String,
    },
}

/// Series catalog: `(code, frequency)` of the SGS series we support out of the box.
const SGS_CATALOG: [(u32, Frequency); 5] = [
    (432, Frequency::Daily),     // Selic target
    (11, Frequency::Daily),      // Selic daily
    (1, Frequency::Daily),       // PTAX USD (sell)
    (24363, Frequency::Monthly), // IBC-Br
    (433, Frequency::Monthly),   // IPCA monthly variation
];

impl BcbSeries {
    /// Parses a canonical series id (`bcb.sgs.<code>` / `bcb.focus.<INDICATOR>`).
    pub fn from_series_id(id: &str) -> Result<Self, ProviderError> {
        if let Some(code) = id.strip_prefix("bcb.sgs.") {
            let code: u32 = code
                .parse()
                .map_err(|_| ProviderError::Unsupported(format!("bad SGS code in `{id}`")))?;
            let frequency = SGS_CATALOG
                .iter()
                .find(|(c, _)| *c == code)
                .map(|(_, f)| *f)
                .ok_or_else(|| ProviderError::Unsupported(format!("SGS {code} not in catalog")))?;
            return Ok(Self::Sgs { code, frequency });
        }
        if let Some(ind) = id.strip_prefix("bcb.focus.") {
            if !ind.is_empty() && ind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Ok(Self::Focus {
                    indicator: ind.to_owned(),
                });
            }
        }
        Err(ProviderError::Unsupported(format!(
            "unknown BCB series `{id}`"
        )))
    }
}

/// Vendor query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BcbQuery {
    /// Canonical series id requested.
    pub series_id: SeriesId,
    /// Vendor series.
    pub series: BcbSeries,
    /// First observation date.
    pub start: Date,
    /// Last observation date.
    pub end: Date,
    /// Knowledge cutoff of the request (applied by `transform_data`).
    pub as_of: Timestamp,
}

/// Raw payload.
#[derive(Debug, Clone)]
pub struct BcbPayload {
    /// Response body.
    pub body: Vec<u8>,
    /// Originating query.
    pub query: BcbQuery,
    /// First-capture instant (injectable clock, taken when the body was received).
    pub captured_at: Timestamp,
}

/// Connector options.
#[derive(Debug, Clone, Copy, Default)]
pub struct BcbConfig {
    /// Drop (instead of flag) preliminary in-progress monthly observations.
    pub drop_preliminary: bool,
}

/// BCB provider.
#[derive(Debug, Clone)]
pub struct Bcb {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    config: BcbConfig,
    clock: Arc<dyn Clock>,
    sgs_base: String,
    focus_url: String,
}

#[derive(Deserialize)]
struct SgsRow {
    data: String,
    valor: Option<String>,
}

#[derive(Deserialize)]
struct FocusEnvelope {
    value: Vec<FocusRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct FocusRow {
    data: String,
    data_referencia: String,
    mediana: Option<f64>,
}

impl Bcb {
    /// Connector with the bundled manifest and public endpoints.
    pub fn new(gateway: Arc<HttpGateway>, config: BcbConfig) -> Result<Self, ProviderError> {
        Self::with_endpoints(gateway, config, SGS_BASE_URL, FOCUS_URL)
    }

    /// Connector with custom endpoints (tests / mirrors).
    pub fn with_endpoints(
        gateway: Arc<HttpGateway>,
        config: BcbConfig,
        sgs_base: &str,
        focus_url: &str,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            manifest: parse_manifest(BCB_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            config,
            clock: system_clock(),
            sgs_base: sgs_base.to_owned(),
            focus_url: focus_url.to_owned(),
        })
    }

    /// Replaces the clock used for first-capture stamping (tests use a fixed clock).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    fn sgs_date(s: &str) -> Result<Date, ProviderError> {
        let mut it = s.split('/');
        let parsed = (|| {
            let d: i8 = it.next()?.parse().ok()?;
            let m: i8 = it.next()?.parse().ok()?;
            let y: i16 = it.next()?.parse().ok()?;
            if it.next().is_some() {
                return None;
            }
            Date::new(y, m, d).ok()
        })();
        parsed.ok_or_else(|| ProviderError::parse(PROVIDER, format!("bad SGS date `{s}`")))
    }

    /// Parses an SGS/Focus payload into canonical observations (pure, offline).
    pub fn parse_payload(&self, raw: &BcbPayload) -> Result<Vec<MacroObservation>, ProviderError> {
        let q = &raw.query;
        let captured = raw.captured_at;
        let sp_today = captured
            .in_tz("America/Sao_Paulo")
            .map_err(|e| ProviderError::InvalidConfig(format!("tzdb: {e}")))?
            .date();
        let mut out = Vec::new();
        match &q.series {
            BcbSeries::Sgs { code, frequency } => {
                let rows: Vec<SgsRow> = sonic_rs::from_slice(&raw.body)
                    .map_err(|e| ProviderError::parse(PROVIDER, format!("SGS json: {e}")))?;
                let prefix = format!("bcb-sgs-{code}");
                out.reserve(rows.len());
                for row in rows {
                    let Some(valor) = row.valor.as_deref().filter(|v| !v.trim().is_empty()) else {
                        continue;
                    };
                    let value: f64 = valor.trim().parse().map_err(|_| {
                        ProviderError::parse(PROVIDER, format!("bad SGS valor `{valor}`"))
                    })?;
                    let observation_date = Self::sgs_date(&row.data)?;
                    let preliminary = *frequency == Frequency::Monthly
                        && (observation_date.year(), observation_date.month())
                            >= (sp_today.year(), sp_today.month());
                    if preliminary && self.config.drop_preliminary {
                        continue;
                    }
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
                        is_preliminary: preliminary,
                        source_provider: self.id.clone(),
                        snapshot_sha256: None,
                    });
                }
            }
            BcbSeries::Focus { indicator } => {
                let env: FocusEnvelope = sonic_rs::from_slice(&raw.body)
                    .map_err(|e| ProviderError::parse(PROVIDER, format!("Focus json: {e}")))?;
                for row in env.value {
                    let Some(value) = row.mediana else { continue };
                    let survey: Date = row.data.parse().map_err(|_| {
                        ProviderError::parse(PROVIDER, format!("bad Focus Data `{}`", row.data))
                    })?;
                    let observation_date = focus_reference(&row.data_referencia)?;
                    out.push(MacroObservation {
                        series_id: q.series_id.clone(),
                        observation_date,
                        known_at: captured,
                        realtime_end: None,
                        vintage_id: capture_vintage(
                            &format!("bcb-focus-{indicator}"),
                            captured,
                            &format!("{survey}|{observation_date}|{value}"),
                        )?,
                        value,
                        is_preliminary: false,
                        source_provider: self.id.clone(),
                        snapshot_sha256: None,
                    });
                }
            }
        }
        Ok(out)
    }
}

/// `MM/YYYY` -> first of month; `YYYY` -> January 1st.
fn focus_reference(s: &str) -> Result<Date, ProviderError> {
    let bad = || ProviderError::parse(PROVIDER, format!("bad Focus DataReferencia `{s}`"));
    match s.split_once('/') {
        Some((m, y)) => Date::new(
            y.parse().map_err(|_| bad())?,
            m.parse().map_err(|_| bad())?,
            1,
        )
        .map_err(|_| bad()),
        None => Date::new(s.parse().map_err(|_| bad())?, 1, 1).map_err(|_| bad()),
    }
}

fn dmy(d: Date) -> String {
    format!("{:02}/{:02}/{:04}", d.day(), d.month(), d.year())
}

impl DataProvider for Bcb {
    type VendorQuery = BcbQuery;
    type RawPayload = BcbPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(
                ProviderError::Unsupported("bcb serves macro:pit:<SERIES> only".into()).into(),
            );
        };
        let series = BcbSeries::from_series_id(series_id.as_str())?;
        let as_of_date = timestamp_date(req.as_of_date)?;
        let end = req.end.unwrap_or(as_of_date);
        let start = match req.start {
            Some(s) => s,
            None => end
                .checked_sub(1.year())
                .map_err(|e| ProviderError::Unsupported(e.to_string()))?,
        };
        if start > end {
            return Err(ProviderError::Unsupported("start after end".into()).into());
        }
        Ok(BcbQuery {
            series_id: series_id.clone(),
            series,
            start,
            end,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let request = match &query.series {
            BcbSeries::Sgs { code, .. } => {
                GatewayRequest::new(PROVIDER, &format!("{}.{code}/dados", self.sgs_base))?
                    .with_query("formato", "json")
                    .with_query("dataInicial", dmy(query.start))
                    .with_query("dataFinal", dmy(query.end))
            }
            BcbSeries::Focus { indicator } => GatewayRequest::new(PROVIDER, &self.focus_url)?
                .with_query(
                    "$filter",
                    format!(
                        "Indicador eq '{indicator}' and Data ge '{}' and Data le '{}'",
                        query.start, query.end
                    ),
                )
                .with_query("$format", "json")
                .with_query("$select", "Indicador,Data,DataReferencia,Mediana"),
        };
        let resp = self.gateway.get(&request).await?;
        Ok(BcbPayload {
            body: resp.body,
            query: query.clone(),
            captured_at: self.clock.now(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        // Macro series carry canonical `SeriesId`s, so there is no vendor ticker to resolve.
        let mut obs = self.parse_payload(&raw)?;
        // D3 / A3: the query path never returns a row known after the request cutoff.
        obs.retain(|o| o.is_visible_as_of(raw.query.as_of));
        Ok(ProviderOutput::MacroObservations(obs))
    }
}
