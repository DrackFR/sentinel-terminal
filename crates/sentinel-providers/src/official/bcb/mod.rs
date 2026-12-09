//! BCB SGS (`api.bcb.gov.br`) and Olinda Focus (`olinda.bcb.gov.br`) connector.
//!
//! Canonical series ids: `bcb.sgs.<code>` for the 35 curated codes of
//! [`SGS_CATALOG`] (e.g. `bcb.sgs.432` Selic target, `bcb.sgs.24363` IBC-Br, `bcb.sgs.1`
//! PTAX USD sell) and `bcb.focus.<INDICATOR>` / `bcb.focus.anuais.<INDICATOR>` /
//! `bcb.focus.selic.<YYYY>r<N>`, optionally suffixed `:b1` (see [`FocusSeries::parse`]),
//! plus the reference-pinned annual ids `bcb.focus.anuais.<TOKEN>.<YYYY>` of the macro
//! catalog, whose observation date is the survey date (`TOKEN` from the closed alias map
//! [`focus_indicator_name`]: `PIB_Total` → `PIB Total`, `Cambio` → `Câmbio`, `IGP_M` →
//! `IGP-M`).
//!
//! # Vendor quirks (SPEC-0028 §4.5)
//!
//! * **Preliminary rows.** SGS publishes the **current, unfinished period** of monthly
//!   (quarterly, annual) series with partial data, and forward-fills 432 and 4389 up to
//!   the next Copom decision. "Current" is evaluated in `America/Sao_Paulo` (jiff bundled
//!   tzdb) at the capture instant ([`PreliminaryRule`]); with
//!   [`BcbConfig::drop_preliminary`] those rows are filtered out instead of flagged.
//! * **Empty windows.** SGS answers HTTP 404 (`Value(s) not found`) for a window without
//!   any observation; [`Bcb::extract_raw`] reads it as an empty window.
//! * **Windows.** Daily series are requested in 10-year windows ([`sgs_windows`]);
//!   incremental refreshes start 100 days before the last stored date
//!   ([`refresh_start`]). SGS dates are `DD/MM/YYYY`.
//! * **Focus** requests always carry `baseCalculo eq 0` (or `1` with the `:b1` suffix);
//!   a row whose `baseCalculo` differs is a `Parse` error. The query is `%20`-encoded
//!   ([`odata_url`]): Olinda answers HTTP 400 to a form-encoded `+`. Its `known_at` basis is
//!   `Fetch`: the Monday release time is not published as data.
//! * **PTAX** ([`Bcb::fetch_ptax`], [`parse_ptax`]) stamps each bulletin with its own
//!   Brasília instant (`known_at` basis `Official`); **Selic auctions**
//!   ([`Bcb::fetch_selic_auctions`]) bind all 8 OData aliases.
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

pub mod olinda;
pub mod sgs;

pub use olinda::{
    focus_indicator_name, focus_indicator_token, odata_url, parse_ptax, parse_selic_auctions,
    ptax_url, selic_auction_url, Currency, FocusEntity, FocusSeries, OfferKind, PtaxBulletin,
    PtaxQuote, PublicBond, SelicAuctionRow, OLINDA_BASE_URL, SELIC_AUCTION_ALIASES,
};
pub use sgs::{
    is_preliminary, refresh_start, sgs_entry, sgs_windows, Frequency, PreliminaryRule, SgsEntry,
    SGS_CATALOG,
};

const PROVIDER: &str = "bcb";
/// SGS REST root.
pub const SGS_BASE_URL: &str = "https://api.bcb.gov.br/dados/serie/bcdata.sgs";
/// Olinda Focus (monthly market expectations) endpoint.
pub const FOCUS_URL: &str =
    "https://olinda.bcb.gov.br/olinda/servico/Expectativas/versao/v1/odata/ExpectativaMercadoMensais";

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
    /// Olinda Focus median expectation.
    Focus(FocusSeries),
}

impl BcbSeries {
    /// Parses a canonical series id (`bcb.sgs.<code>` / `bcb.focus.<INDICATOR>`).
    pub fn from_series_id(id: &str) -> Result<Self, ProviderError> {
        if let Some(code) = id.strip_prefix("bcb.sgs.") {
            let code: u32 = code
                .parse()
                .map_err(|_| ProviderError::Unsupported(format!("bad SGS code in `{id}`")))?;
            let frequency = sgs_entry(code)
                .map(|e| e.frequency)
                .ok_or_else(|| ProviderError::Unsupported(format!("SGS {code} not in catalog")))?;
            return Ok(Self::Sgs { code, frequency });
        }
        if let Some(rest) = id.strip_prefix("bcb.focus.") {
            return FocusSeries::parse(rest).map(Self::Focus);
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
    /// Response bodies (one per SGS window; one for Focus).
    pub bodies: Vec<Vec<u8>>,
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
    olinda_base: String,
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
    data_referencia: Option<String>,
    reuniao: Option<String>,
    mediana: Option<f64>,
    #[serde(rename = "baseCalculo")]
    base_calculo: Option<i64>,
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
            olinda_base: OLINDA_BASE_URL.to_owned(),
        })
    }

    /// Replaces the Olinda root used by PTAX, Selic auctions and the annual / Selic Focus
    /// entities (tests / mirrors). The monthly Focus entity keeps `focus_url`.
    #[must_use]
    pub fn with_olinda_base(mut self, base: &str) -> Self {
        base.trim_end_matches('/').clone_into(&mut self.olinda_base);
        self
    }

    /// PTAX bulletins of `currency` over `[start, end]` (every bulletin, or closing ones
    /// only). Each quote's `quoted_at` is its official Brasília instant.
    pub async fn fetch_ptax(
        &self,
        currency: Currency,
        start: Date,
        end: Date,
        closing_only: bool,
    ) -> Result<Vec<PtaxQuote>, ProviderError> {
        if start > end {
            return Err(ProviderError::Unsupported("start after end".into()));
        }
        let url = ptax_url(&self.olinda_base, currency, start, end, closing_only);
        let resp = self
            .gateway
            .get(&GatewayRequest::new(PROVIDER, &url)?)
            .await?;
        parse_ptax(currency, &resp.body)
    }

    /// Treasury auctions settled in Selic with a movement date in `[start, end]`.
    pub async fn fetch_selic_auctions(
        &self,
        start: Date,
        end: Date,
    ) -> Result<Vec<SelicAuctionRow>, ProviderError> {
        if start > end {
            return Err(ProviderError::Unsupported("start after end".into()));
        }
        let url = selic_auction_url(&self.olinda_base, start, end);
        let resp = self
            .gateway
            .get(&GatewayRequest::new(PROVIDER, &url)?)
            .await?;
        parse_selic_auctions(&resp.body)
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
            BcbSeries::Sgs { code, .. } => {
                let entry = sgs_entry(*code).ok_or_else(|| {
                    ProviderError::Unsupported(format!("SGS {code} not in catalog"))
                })?;
                let prefix = format!("bcb-sgs-{code}");
                for body in &raw.bodies {
                    let rows: Vec<SgsRow> = sonic_rs::from_slice(body)
                        .map_err(|e| ProviderError::parse(PROVIDER, format!("SGS json: {e}")))?;
                    out.reserve(rows.len());
                    for row in rows {
                        let Some(valor) = row.valor.as_deref().filter(|v| !v.trim().is_empty())
                        else {
                            continue;
                        };
                        let value: f64 = valor.trim().parse().map_err(|_| {
                            ProviderError::parse(PROVIDER, format!("bad SGS valor `{valor}`"))
                        })?;
                        let observation_date = Self::sgs_date(&row.data)?;
                        let preliminary = is_preliminary(entry, observation_date, sp_today);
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
            }
            BcbSeries::Focus(focus) => {
                let tag = focus.vintage_tag();
                for body in &raw.bodies {
                    let env: FocusEnvelope = sonic_rs::from_slice(body)
                        .map_err(|e| ProviderError::parse(PROVIDER, format!("Focus json: {e}")))?;
                    for row in env.value {
                        olinda::check_base_calculo(focus.base_calculo, row.base_calculo)?;
                        let Some(value) = row.mediana else { continue };
                        let survey: Date = row.data.parse().map_err(|_| {
                            ProviderError::parse(PROVIDER, format!("bad Focus Data `{}`", row.data))
                        })?;
                        // A Copom meeting has no reference month, and a reference-pinned
                        // annual id fixes its reference year in the id: for both, the
                        // survey date is the observation date (each weekly median is its
                        // own observation; Rule D3).
                        let observation_date = match (&focus.entity, focus.reference_year) {
                            (FocusEntity::Selic { .. }, _) => survey,
                            (_, Some(year)) => {
                                let reference = row.data_referencia.as_deref().unwrap_or("");
                                if reference != year.to_string() {
                                    return Err(ProviderError::parse(
                                        PROVIDER,
                                        format!(
                                            "Focus DataReferencia `{reference}` differs from the pinned {year}"
                                        ),
                                    ));
                                }
                                survey
                            }
                            _ => focus_reference(row.data_referencia.as_deref().unwrap_or(""))?,
                        };
                        let meeting = row.reuniao.as_deref().unwrap_or("");
                        out.push(MacroObservation {
                            series_id: q.series_id.clone(),
                            observation_date,
                            known_at: captured,
                            realtime_end: None,
                            vintage_id: capture_vintage(
                                &format!("bcb-focus-{tag}"),
                                captured,
                                &format!("{survey}|{observation_date}|{meeting}|{value}"),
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

#[derive(Deserialize)]
struct SgsErrorBody<'a> {
    #[serde(borrow)]
    erro: Option<SgsErrorDetail<'a>>,
}

#[derive(Deserialize)]
struct SgsErrorDetail<'a> {
    #[serde(borrow)]
    detail: Option<&'a str>,
}

/// Whether an SGS HTTP 404 body explicitly reports an empty window (`Value(s) not found`).
fn is_sgs_not_found(body: &[u8]) -> bool {
    sonic_rs::from_slice::<SgsErrorBody<'_>>(body)
        .ok()
        .and_then(|b| b.erro)
        .and_then(|e| e.detail)
        .is_some_and(|d| d.trim().eq_ignore_ascii_case("Value(s) not found"))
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
        let mut bodies = Vec::new();
        match &query.series {
            BcbSeries::Sgs { code, frequency } => {
                let windows = if *frequency == Frequency::Daily {
                    sgs_windows(query.start, query.end)?
                } else {
                    vec![(query.start, query.end)]
                };
                for (start, end) in windows {
                    let request =
                        GatewayRequest::new(PROVIDER, &format!("{}.{code}/dados", self.sgs_base))?
                            .with_query("formato", "json")
                            .with_query("dataInicial", dmy(start))
                            .with_query("dataFinal", dmy(end));
                    let resp = self.gateway.get_allowing_not_found(&request).await?;
                    if resp.status == 404 {
                        // SGS answers HTTP 404 with `Value(s) not found` for a window
                        // without any observation (e.g. before a series starts). Any
                        // other 404 body is a real upstream error so a transient 404
                        // cannot leave a permanent gap (issue #90).
                        if is_sgs_not_found(&resp.body) {
                            bodies.push(b"[]".to_vec());
                        } else {
                            return Err(ProviderError::Status {
                                status: 404,
                                host: request.host(),
                            }
                            .into());
                        }
                    } else {
                        bodies.push(resp.body);
                    }
                }
            }
            BcbSeries::Focus(focus) => {
                let url = match focus.entity {
                    FocusEntity::Monthly => self.focus_url.clone(),
                    _ => focus.url(&self.olinda_base),
                };
                // Built with `%20` for spaces: Olinda refuses the form-encoded `+`.
                let url = focus.request_url(&url, query.start, query.end);
                let request = GatewayRequest::new(PROVIDER, &url)?;
                bodies.push(self.gateway.get(&request).await?.body);
            }
        }
        Ok(BcbPayload {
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
        // Macro series carry canonical `SeriesId`s, so there is no vendor ticker to resolve.
        let mut obs = self.parse_payload(&raw)?;
        // D3 / A3: the query path never returns a row known after the request cutoff.
        obs.retain(|o| o.is_visible_as_of(raw.query.as_of));
        Ok(ProviderOutput::MacroObservations(obs))
    }
}
