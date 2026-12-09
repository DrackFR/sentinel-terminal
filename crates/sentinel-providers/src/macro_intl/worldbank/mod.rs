//! World Bank Indicators API v2, World Development Indicators (source 2)
//! (SPEC-0033 §4.6).
//!
//! * `GET /v2/country/{AREA}/indicator/{IND}?format=json&per_page=1000&page={n}`; the
//!   `scale` parameter is never sent. At most 20 pages.
//! * One stamp per capture: every page must carry the same `lastupdated`, otherwise the
//!   whole capture uses `Capture` basis (`page_stamp_mismatch = 1`).
//! * Response identity (D1): `countryiso3code` and `indicator.id` of every row must
//!   equal the request byte for byte (legacy aliases such as `ROM` → `ROU` fail).
//! * Errors arrive with HTTP 200 (`[{"message":[{"id":"120",…}]}]`).
//! * Per-indicator `License_Type` override from the Metadata API, cached in memory.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::BoxFuture;
use sentinel_core::{ProviderId, ProviderManifest};
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use super::address::{AddressTarget, GlobalAddress, WbAreaTable};
use super::error::MacroIntlError;
use super::licence::worldbank_licence;
use super::model::{CaptureDiagnostics, ObsWindow, SeriesCapture, SeriesMeta};
use super::period::{parse_period, Frequency};
use super::pit::{assemble, worldbank_stamp, AssembleCtx, DraftRow, PriorRow};
use super::sdmx::status::worldbank_flags;
use super::source::{check_body, finish_capture, get_body, wrong_target, MacroIntlSource};
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::clock::Clock;

#[cfg(test)]
mod contract_tests;

/// Provider id.
pub const PROVIDER: &str = "worldbank";
/// API root.
pub const WB_BASE: &str = "https://api.worldbank.org/v2/";
/// Manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");
/// Page size (Decision §4.6 item 1).
pub const PER_PAGE: u32 = 1000;
/// Maximum pages per capture.
pub const MAX_PAGES: u32 = 20;

/// Metadata API values of one indicator.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WbMeta {
    /// `IndicatorName`.
    pub indicator_name: Option<String>,
    /// `Unitofmeasure`.
    pub unit: Option<String>,
    /// `License_Type`.
    pub license_type: Option<String>,
    /// `Source`.
    pub source: Option<String>,
}

impl WbMeta {
    fn footprint(&self) -> usize {
        [
            &self.indicator_name,
            &self.unit,
            &self.license_type,
            &self.source,
        ]
        .iter()
        .map(|s| s.as_ref().map_or(0, String::capacity))
        .sum()
    }
}

/// World Bank WDI connector.
#[derive(Debug)]
pub struct WorldBankProvider {
    gateway: HttpGateway,
    clock: Arc<dyn Clock>,
    manifest: ProviderManifest,
    provider_id: ProviderId,
    meta_cache: Mutex<HashMap<String, WbMeta>>,
    areas: Mutex<Option<Arc<WbAreaTable>>>,
}

fn bad(reason: &str) -> MacroIntlError {
    MacroIntlError::parse(PROVIDER, reason)
}

fn text_of(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if let Some(s) = v.as_str() {
        return Some(s.to_owned());
    }
    v.as_i64().map(|n| n.to_string())
}

fn uint_of(v: Option<&Value>) -> Option<u32> {
    let v = v?;
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// One decoded data row.
#[derive(Debug, Clone, PartialEq)]
struct WbRow {
    date: String,
    value: Option<f64>,
    obs_status: String,
    unit: String,
    decimal: Option<u8>,
    indicator_name: Option<String>,
}

/// One decoded page.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WbPage {
    pages: u32,
    lastupdated: Option<String>,
    rows: Vec<WbRow>,
}

/// Rejects an error body (HTTP 200 with `message`).
fn check_message(doc: &Value) -> Result<(), MacroIntlError> {
    let first = doc.as_array().and_then(|a| a.iter().next());
    if let Some(msg) = first.and_then(|h| h.get("message")) {
        let id = msg
            .as_array()
            .and_then(|a| a.iter().next())
            .and_then(|m| text_of(m.get("id")))
            .unwrap_or_else(|| "unknown".into());
        return Err(MacroIntlError::SourceRejected {
            provider: PROVIDER,
            code: format!("wb_{id}"),
        });
    }
    Ok(())
}

pub(crate) fn parse_page(
    body: &[u8],
    indicator: &str,
    area: &str,
) -> Result<WbPage, MacroIntlError> {
    let doc: Value = sonic_rs::from_slice(body).map_err(|_| bad("invalid JSON"))?;
    check_message(&doc)?;
    let arr = doc
        .as_array()
        .ok_or_else(|| bad("expected [header, rows]"))?;
    let header = arr.first().ok_or_else(|| bad("missing header"))?;
    let source_id = text_of(header.get("sourceid")).unwrap_or_default();
    let has_rows = arr
        .get(1)
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());
    // An empty answer may carry no source id; any row needs source 2.
    if source_id != "2" && !(source_id.is_empty() && !has_rows) {
        return Err(MacroIntlError::UnsupportedWbSource { source_id });
    }
    let pages = uint_of(header.get("pages")).unwrap_or(1);
    let lastupdated = header
        .get("lastupdated")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let mut rows = Vec::new();
    if let Some(list) = arr.get(1).and_then(|v| v.as_array()) {
        rows.reserve(list.len());
        for row in list.iter() {
            let iso3 = row
                .get("countryiso3code")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if iso3 != area {
                return Err(MacroIntlError::IdentityMismatch {
                    component: "area",
                    requested: area.to_owned(),
                    returned: iso3.to_owned(),
                });
            }
            let ind = row.get("indicator");
            let ind_id = ind
                .and_then(|i| i.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if ind_id != indicator {
                return Err(MacroIntlError::IdentityMismatch {
                    component: "indicator",
                    requested: indicator.to_owned(),
                    returned: ind_id.to_owned(),
                });
            }
            let value = match row.get("value") {
                None => None,
                Some(v) if v.is_null() => None,
                Some(v) => Some(v.as_f64().ok_or_else(|| bad("non-numeric value"))?),
            };
            rows.push(WbRow {
                date: text_of(row.get("date")).ok_or_else(|| bad("missing date"))?,
                value,
                obs_status: text_of(row.get("obs_status")).unwrap_or_default(),
                unit: text_of(row.get("unit")).unwrap_or_default(),
                decimal: uint_of(row.get("decimal")).and_then(|d| u8::try_from(d).ok()),
                indicator_name: text_of(ind.and_then(|i| i.get("value"))),
            });
        }
    }
    Ok(WbPage {
        pages,
        lastupdated,
        rows,
    })
}

/// Parses `/v2/country?format=json&per_page=400` into the area table (§4.2.4).
pub fn parse_area_table(body: &[u8]) -> Result<WbAreaTable, MacroIntlError> {
    let body = check_body(PROVIDER, body)?;
    let doc: Value = sonic_rs::from_slice(body).map_err(|_| bad("invalid JSON"))?;
    check_message(&doc)?;
    let rows = doc
        .as_array()
        .and_then(|a| a.get(1))
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad("expected [header, rows]"))?;
    let mut table = WbAreaTable::new();
    for row in rows.iter() {
        let id = row.get("id").and_then(|v| v.as_str()).unwrap_or_default();
        let iso2 = row
            .get("iso2Code")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if id.is_empty() || iso2.is_empty() {
            continue;
        }
        let region = row
            .get("region")
            .and_then(|r| r.get("value"))
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if region.trim() == "Aggregates" {
            table.insert_aggregate(iso2, id);
        } else {
            table.insert_country(iso2, id);
        }
    }
    Ok(table)
}

/// Parses `/v2/sources/2/series/{IND}/metadata?format=json`
/// (`source[0].concept[0].variable[0].metatype[]`).
pub fn parse_metadata(body: &[u8]) -> Result<WbMeta, MacroIntlError> {
    let body = check_body(PROVIDER, body)?;
    let doc: Value = sonic_rs::from_slice(body).map_err(|_| bad("invalid JSON"))?;
    let metatypes = doc
        .get("source")
        .and_then(|v| v.as_array())
        .and_then(|a| a.iter().next())
        .and_then(|s| s.get("concept"))
        .and_then(|v| v.as_array())
        .and_then(|a| a.iter().next())
        .and_then(|c| c.get("variable"))
        .and_then(|v| v.as_array())
        .and_then(|a| a.iter().next())
        .and_then(|v| v.get("metatype"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad("metadata without metatype entries"))?;
    let mut meta = WbMeta::default();
    for m in metatypes.iter() {
        let value = text_of(m.get("value")).filter(|v| !v.trim().is_empty());
        match m.get("id").and_then(|v| v.as_str()) {
            Some("IndicatorName") => meta.indicator_name = value,
            Some("Unitofmeasure") => meta.unit = value,
            Some("License_Type") => meta.license_type = value,
            Some("Source") => meta.source = value,
            _ => {}
        }
    }
    Ok(meta)
}

impl WorldBankProvider {
    /// New connector over an injected gateway and clock.
    pub fn new(gateway: HttpGateway, clock: Arc<dyn Clock>) -> Result<Self, MacroIntlError> {
        Ok(Self {
            gateway,
            clock,
            manifest: ProviderManifest::from_toml_str(PROVIDER_TOML)?,
            provider_id: ProviderId::new(PROVIDER)?,
            meta_cache: Mutex::new(HashMap::new()),
            areas: Mutex::new(None),
        })
    }

    fn url(segments: &[&str]) -> Result<GatewayRequest, MacroIntlError> {
        let mut url = reqwest::Url::parse(WB_BASE).map_err(|_| bad("invalid base URL"))?;
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|()| bad("base URL cannot be a base"))?;
            path.pop_if_empty();
            for s in segments {
                path.push(s);
            }
        }
        GatewayRequest::new(PROVIDER, url.as_str()).map_err(MacroIntlError::Provider)
    }

    /// Loads the area table (`GET /v2/country?format=json&per_page=400`) and keeps it
    /// for the aggregate marker of later captures.
    pub async fn load_area_table(&self) -> Result<WbAreaTable, MacroIntlError> {
        let req = Self::url(&["country"])?
            .with_query("format", "json")
            .with_query("per_page", "400");
        let body = get_body(PROVIDER, &self.gateway, &req).await?;
        let table = parse_area_table(&body)?;
        *self.areas.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(table.clone()));
        Ok(table)
    }

    /// Bytes held while idle: the area table plus the metadata cache (map entries and
    /// the capacity of every stored `String`).
    #[must_use]
    pub fn idle_footprint(&self) -> usize {
        let areas = self
            .areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |t| t.footprint());
        let cache = self
            .meta_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = std::mem::size_of::<(String, WbMeta)>();
        areas
            + cache
                .iter()
                .map(|(k, v)| entry + k.capacity() + v.footprint())
                .sum::<usize>()
    }

    #[cfg(test)]
    pub(crate) fn insert_meta_for_test(&self, indicator: &str, meta: WbMeta) {
        self.meta_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(indicator.to_owned(), meta);
    }

    async fn metadata(&self, indicator: &str) -> Option<WbMeta> {
        let cached = self
            .meta_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(indicator)
            .cloned();
        if cached.is_some() {
            return cached;
        }
        let req = Self::url(&["sources", "2", "series", indicator, "metadata"])
            .ok()?
            .with_query("format", "json");
        let meta = match get_body(PROVIDER, &self.gateway, &req).await {
            Ok(body) => parse_metadata(&body),
            Err(e) => Err(e),
        };
        match meta {
            Ok(m) => {
                self.meta_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(indicator.to_owned(), m.clone());
                Some(m)
            }
            Err(_) => {
                tracing::debug!(provider = PROVIDER, "indicator metadata unavailable");
                None
            }
        }
    }

    async fn capture(
        &self,
        addr: &GlobalAddress,
        window: ObsWindow,
        prior: &[PriorRow],
    ) -> Result<SeriesCapture, MacroIntlError> {
        let AddressTarget::Wb { indicator, area } = &addr.target else {
            return Err(wrong_target(PROVIDER));
        };
        let mut pages: Vec<WbPage> = Vec::new();
        let mut page_no = 1u32;
        loop {
            let req = Self::url(&["country", area, "indicator", indicator])?
                .with_query("format", "json")
                .with_query("per_page", PER_PAGE.to_string())
                .with_query("page", page_no.to_string());
            let body = get_body(PROVIDER, &self.gateway, &req).await?;
            let page = parse_page(check_body(PROVIDER, &body)?, indicator, area)?;
            if page.pages > MAX_PAGES {
                return Err(bad("more than 20 pages"));
            }
            let total = page.pages;
            pages.push(page);
            if page_no >= total {
                break;
            }
            page_no += 1;
        }
        let meta = self.metadata(indicator).await;
        let captured_at = self.clock.now();

        let mut diag = CaptureDiagnostics::default();
        let first_stamp = pages.first().and_then(|p| p.lastupdated.clone());
        let agree = first_stamp.is_some() && pages.iter().all(|p| p.lastupdated == first_stamp);
        let stamp = if agree {
            let s = first_stamp.as_deref().and_then(worldbank_stamp);
            if s.is_none() {
                diag.stamp_unusable = 1;
            }
            s
        } else {
            diag.page_stamp_mismatch = 1;
            None
        };

        let mut drafts = Vec::new();
        let mut frequency: Option<Frequency> = None;
        let (mut first_name, mut first_unit, mut decimals) = (None, None, None);
        for row in pages.into_iter().flat_map(|p| p.rows) {
            diag.rows_in += 1;
            let (freq, date) = parse_period(&row.date, frequency)?;
            frequency.get_or_insert(freq);
            if first_name.is_none() {
                first_name.clone_from(&row.indicator_name);
                decimals = row.decimal;
            }
            if first_unit.is_none() && !row.unit.is_empty() {
                first_unit = Some(row.unit.clone());
            }
            let Some(value) = row.value else {
                diag.missing += 1;
                continue;
            };
            drafts.push(DraftRow {
                label: row.date,
                frequency: freq,
                date,
                value,
                flags: worldbank_flags(&row.obs_status),
            });
        }
        let ctx = AssembleCtx {
            provider: PROVIDER,
            provider_id: &self.provider_id,
            series_id: &addr.series_id,
            stamp: stamp.as_ref(),
            captured_at,
            prior,
            release: None,
            window,
            parse_stamp: worldbank_stamp,
        };
        let observations = assemble(&ctx, drafts, &mut diag)?;

        let meta_ref = meta.as_ref();
        let mut dimensions = vec![
            ("indicator".to_owned(), indicator.clone()),
            ("area".to_owned(), area.clone()),
        ];
        let aggregate = self
            .areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|t| t.is_aggregate_id(area));
        if aggregate {
            dimensions.push(("aggregate".into(), "true".into()));
        }
        let series_meta = SeriesMeta {
            title: meta_ref
                .and_then(|m| m.indicator_name.clone())
                .or(first_name),
            unit: meta_ref.and_then(|m| m.unit.clone()).or(first_unit),
            unit_mult: None,
            decimals,
            frequency: frequency.unwrap_or(Frequency::A),
            structure: None,
            dimensions,
            source_url: format!("https://data.worldbank.org/indicator/{indicator}"),
            upstream: meta_ref.and_then(|m| m.source.clone()),
            notes: Vec::new(),
            licence: worldbank_licence(
                meta_ref.and_then(|m| m.license_type.as_deref()),
                meta_ref.and_then(|m| m.source.as_deref()),
            ),
        };
        Ok(finish_capture(
            addr,
            series_meta,
            observations,
            captured_at,
            stamp,
            diag,
        ))
    }
}

impl MacroIntlSource for WorldBankProvider {
    fn provider_id(&self) -> &'static str {
        PROVIDER
    }

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn fetch_capture<'a>(
        &'a self,
        addr: &'a GlobalAddress,
        window: ObsWindow,
        prior: &'a [PriorRow],
    ) -> BoxFuture<'a, Result<SeriesCapture, MacroIntlError>> {
        Box::pin(self.capture(addr, window, prior))
    }
}
