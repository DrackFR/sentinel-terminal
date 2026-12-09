//! DBnomics API v22 (SPEC-0033 §4.7). Sentinel consumes HTTP only, never fetcher code.
//!
//! * `GET /v22/series/{provider}/{dataset[:release]}/{series}?observations=1&metadata=true`.
//! * Response identity (D1): `provider_code`, the dataset part of `dataset_code` and
//!   `series_code` must equal the request byte for byte, so a series mask never
//!   becomes a second stored id.
//! * **Releases (PF-5(b) absent).** The gateway exposes no redirect target, so a
//!   `:latest` request answered with a 3xx yields
//!   [`MacroIntlError::ReleaseResolutionUnavailable`]. Pin `None` tries the plain path
//!   first and, on a 404 only, exactly one `:latest` request.
//! * Every series is `PersonalUse`, share-alike (Q3).

use std::sync::Arc;

use futures_util::future::BoxFuture;
use sentinel_core::{ProviderId, ProviderManifest};
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use super::address::{AddressTarget, DbnReleasePin, GlobalAddress};
use super::error::{map_gateway_error, MacroIntlError};
use super::licence::dbnomics_licence;
use super::model::{CaptureDiagnostics, ObsWindow, SeriesCapture, SeriesMeta};
use super::period::{parse_period, Frequency};
use super::pit::{
    assemble, dbnomics_stamp, is_mixed_projection_source, AssembleCtx, DraftRow, PriorRow,
    MIXED_HISTORY_PROJECTION,
};
use super::source::{check_body, finish_capture, wrong_target, MacroIntlSource};
use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::clock::Clock;

#[cfg(test)]
mod contract_tests;

/// Provider id.
pub const PROVIDER: &str = "dbnomics";
/// API root.
pub const DBN_BASE: &str = "https://api.db.nomics.world/v22/";
/// Manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");

/// DBnomics connector.
#[derive(Debug)]
pub struct DbnomicsProvider {
    gateway: HttpGateway,
    clock: Arc<dyn Clock>,
    manifest: ProviderManifest,
    provider_id: ProviderId,
}

fn bad(reason: &str) -> MacroIntlError {
    MacroIntlError::parse(PROVIDER, reason)
}

/// Maps a DBnomics `@frequency` (Decision §4.7 item 3).
pub fn map_frequency(raw: &str) -> Result<Frequency, MacroIntlError> {
    match raw {
        "annual" => Ok(Frequency::A),
        "semi-annual" | "bi-annual" => Ok(Frequency::S),
        "quarterly" => Ok(Frequency::Q),
        "monthly" => Ok(Frequency::M),
        "weekly" => Ok(Frequency::W),
        "daily" => Ok(Frequency::D),
        other => Err(MacroIntlError::UnsupportedFrequency {
            raw: other.to_owned(),
        }),
    }
}

fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

/// A decoded DBnomics series.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DbnDoc {
    frequency: Frequency,
    rows: Vec<(String, String, Option<f64>, bool)>, // (period, period_start_day, value, nonfinite)
    indexed_at: Option<String>,
    series_name: Option<String>,
    dimensions: Vec<(String, String)>,
    release: Option<String>,
    provider_name: Option<String>,
    terms_of_use: Option<String>,
}

pub(crate) fn parse_doc(
    body: &[u8],
    provider: &str,
    dataset: &str,
    series: &str,
) -> Result<DbnDoc, MacroIntlError> {
    let doc: Value = sonic_rs::from_slice(body).map_err(|_| bad("invalid JSON"))?;
    if let Some(errors) = doc.get("errors") {
        let non_empty = errors.as_array().is_some_and(|a| !a.is_empty())
            || errors.as_object().is_some_and(|o| !o.is_empty())
            || errors.as_str().is_some_and(|s| !s.is_empty());
        if non_empty {
            return Err(MacroIntlError::SourceRejected {
                provider: PROVIDER,
                code: "dbn_errors".into(),
            });
        }
    }
    let series_obj = doc.get("series").ok_or_else(|| bad("missing series"))?;
    let num_found = series_obj.get("num_found").and_then(|v| v.as_u64());
    let docs = series_obj
        .get("docs")
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad("missing series.docs"))?;
    if num_found != Some(1) || docs.len() != 1 {
        return Err(MacroIntlError::NotASingleSeries);
    }
    let d = docs.first().ok_or(MacroIntlError::NotASingleSeries)?;

    let returned_provider = str_at(d, "provider_code").unwrap_or_default();
    if returned_provider != provider {
        return Err(MacroIntlError::IdentityMismatch {
            component: "provider",
            requested: provider.to_owned(),
            returned: returned_provider.to_owned(),
        });
    }
    let dataset_code = str_at(d, "dataset_code").unwrap_or_default();
    let (returned_dataset, release) = match dataset_code.split_once(':') {
        Some((ds, r)) => (ds, Some(r.to_owned())),
        None => (dataset_code, None),
    };
    if returned_dataset != dataset {
        return Err(MacroIntlError::IdentityMismatch {
            component: "dataset",
            requested: dataset.to_owned(),
            returned: returned_dataset.to_owned(),
        });
    }
    let returned_series = str_at(d, "series_code").unwrap_or_default();
    if returned_series != series {
        return Err(MacroIntlError::IdentityMismatch {
            component: "series",
            requested: series.to_owned(),
            returned: returned_series.to_owned(),
        });
    }

    let frequency = map_frequency(str_at(d, "@frequency").unwrap_or_default())?;
    let arr = |key: &str| {
        d.get(key)
            .and_then(|v| v.as_array())
            .ok_or_else(|| bad("missing observation array"))
    };
    let periods = arr("period")?;
    let starts = arr("period_start_day")?;
    let values = arr("value")?;
    if periods.len() != starts.len() || periods.len() != values.len() {
        return Err(bad("observation arrays differ in length"));
    }
    let mut rows = Vec::with_capacity(periods.len());
    for ((p, s), v) in periods.iter().zip(starts.iter()).zip(values.iter()) {
        let period = p.as_str().ok_or_else(|| bad("non-string period"))?;
        let start = s
            .as_str()
            .ok_or_else(|| bad("non-string period_start_day"))?;
        let (value, nonfinite) = if v.is_null() {
            (None, false)
        } else if let Some(x) = v.as_f64() {
            (Some(x), false)
        } else {
            match v.as_str() {
                Some("NA") => (None, false),
                Some(t) => match t.parse::<f64>() {
                    Ok(x) if x.is_finite() => (Some(x), false),
                    Ok(_) => (None, true),
                    Err(_) => return Err(bad("non-numeric value")),
                },
                None => return Err(bad("non-numeric value")),
            }
        };
        rows.push((period.to_owned(), start.to_owned(), value, nonfinite));
    }
    let dimensions = d
        .get("dimensions")
        .and_then(|v| v.as_object())
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.to_owned(), s.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let provider_obj = doc.get("provider");
    Ok(DbnDoc {
        frequency,
        rows,
        indexed_at: str_at(d, "indexed_at").map(str::to_owned),
        series_name: str_at(d, "series_name").map(str::to_owned),
        dimensions,
        release,
        provider_name: provider_obj
            .and_then(|p| str_at(p, "name"))
            .map(str::to_owned),
        terms_of_use: provider_obj
            .and_then(|p| str_at(p, "terms_of_use"))
            .map(str::to_owned),
    })
}

impl DbnomicsProvider {
    /// New connector over an injected gateway and clock.
    pub fn new(gateway: HttpGateway, clock: Arc<dyn Clock>) -> Result<Self, MacroIntlError> {
        Ok(Self {
            gateway,
            clock,
            manifest: ProviderManifest::from_toml_str(PROVIDER_TOML)?,
            provider_id: ProviderId::new(PROVIDER)?,
        })
    }

    fn request(
        provider: &str,
        dataset_segment: &str,
        series: &str,
    ) -> Result<(GatewayRequest, String), MacroIntlError> {
        let mut url = reqwest::Url::parse(DBN_BASE).map_err(|_| bad("invalid base URL"))?;
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|()| bad("base URL cannot be a base"))?;
            path.pop_if_empty();
            path.extend(["series", provider, dataset_segment, series]);
        }
        let source_url = url.as_str().to_owned();
        let req = GatewayRequest::new(PROVIDER, url.as_str())
            .map_err(MacroIntlError::Provider)?
            .with_query("observations", "1")
            .with_query("metadata", "true");
        Ok((req, source_url))
    }

    async fn get_raw(
        &self,
        provider: &str,
        dataset_segment: &str,
        series: &str,
    ) -> Result<(Vec<u8>, String), Result<ProviderError, MacroIntlError>> {
        let (req, url) = Self::request(provider, dataset_segment, series).map_err(Err)?;
        match self.gateway.get(&req).await {
            Ok(resp) => Ok((resp.body, url)),
            Err(e) => Err(Ok(e)),
        }
    }

    /// The `Latest` procedure (PF-5(b) absent): a 3xx cannot be resolved.
    async fn get_latest(
        &self,
        provider: &str,
        dataset: &str,
        series: &str,
    ) -> Result<(Vec<u8>, String), MacroIntlError> {
        match self
            .get_raw(provider, &format!("{dataset}:latest"), series)
            .await
        {
            Ok(ok) => Ok(ok),
            Err(Ok(ProviderError::Status {
                status: 300..=399, ..
            })) => Err(MacroIntlError::ReleaseResolutionUnavailable),
            Err(Ok(e)) => Err(map_gateway_error(PROVIDER, e)),
            Err(Err(e)) => Err(e),
        }
    }

    async fn fetch(
        &self,
        provider: &str,
        dataset: &str,
        series: &str,
        pin: &DbnReleasePin,
    ) -> Result<(Vec<u8>, String), MacroIntlError> {
        match pin {
            DbnReleasePin::Release(r) => self
                .get_raw(provider, &format!("{dataset}:{r}"), series)
                .await
                .map_err(|e| e.map_or_else(|m| m, |p| map_gateway_error(PROVIDER, p))),
            DbnReleasePin::Latest => self.get_latest(provider, dataset, series).await,
            DbnReleasePin::None => match self.get_raw(provider, dataset, series).await {
                Ok(ok) => Ok(ok),
                Err(Ok(ProviderError::Status { status: 404, .. })) => {
                    self.get_latest(provider, dataset, series).await
                }
                Err(Ok(e)) => Err(map_gateway_error(PROVIDER, e)),
                Err(Err(e)) => Err(e),
            },
        }
    }

    async fn capture(
        &self,
        addr: &GlobalAddress,
        window: ObsWindow,
        prior: &[PriorRow],
    ) -> Result<SeriesCapture, MacroIntlError> {
        let AddressTarget::Dbn {
            provider,
            dataset,
            series,
            release,
        } = &addr.target
        else {
            return Err(wrong_target(PROVIDER));
        };
        let (body, source_url) = self.fetch(provider, dataset, series, release).await?;
        let captured_at = self.clock.now();
        let doc = parse_doc(check_body(PROVIDER, &body)?, provider, dataset, series)?;

        let mut diag = CaptureDiagnostics::default();
        let stamp = doc.indexed_at.as_deref().and_then(dbnomics_stamp);
        if stamp.is_none() {
            diag.stamp_unusable = 1;
        }
        let freq = doc.frequency;
        let mut drafts = Vec::with_capacity(doc.rows.len());
        for (period, start, value, nonfinite) in doc.rows {
            diag.rows_in += 1;
            let b = start.as_bytes();
            if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
                return Err(bad("bad period_start_day"));
            }
            let date: jiff::civil::Date = start.parse().map_err(|_| bad("bad period_start_day"))?;
            if matches!(freq, Frequency::A | Frequency::Q | Frequency::M) {
                let (_, label_date) = parse_period(&period, Some(freq))
                    .map_err(|_| bad("period label disagrees with frequency"))?;
                if label_date != date {
                    return Err(bad("period differs from period_start_day"));
                }
            }
            if nonfinite {
                diag.nonfinite += 1;
                continue;
            }
            let Some(value) = value else {
                diag.missing += 1;
                continue;
            };
            drafts.push(DraftRow {
                label: period,
                frequency: freq,
                date,
                value,
                flags: Default::default(),
            });
        }
        let ctx = AssembleCtx {
            provider: PROVIDER,
            provider_id: &self.provider_id,
            series_id: &addr.series_id,
            stamp: stamp.as_ref(),
            captured_at,
            prior,
            release: doc.release.as_deref(),
            window,
            parse_stamp: dbnomics_stamp,
        };
        let observations = assemble(&ctx, drafts, &mut diag)?;
        let mut notes = Vec::new();
        if is_mixed_projection_source(PROVIDER, provider, dataset) {
            notes.push(MIXED_HISTORY_PROJECTION);
        }
        let meta = SeriesMeta {
            title: doc.series_name,
            unit: None,
            unit_mult: None,
            decimals: None,
            frequency: freq,
            structure: None,
            dimensions: doc.dimensions,
            source_url,
            upstream: Some(provider.clone()),
            notes,
            licence: dbnomics_licence(
                doc.provider_name.as_deref().unwrap_or(provider),
                doc.terms_of_use.as_deref().unwrap_or("unknown"),
            ),
        };
        Ok(finish_capture(
            addr,
            meta,
            observations,
            captured_at,
            stamp,
            diag,
        ))
    }
}

impl MacroIntlSource for DbnomicsProvider {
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
