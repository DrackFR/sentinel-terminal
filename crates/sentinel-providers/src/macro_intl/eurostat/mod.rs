//! Eurostat Dissemination API, SDMX 2.1 data query with `format=JSON` (JSON-stat 2.0)
//! (SPEC-0033 §4.8).
//!
//! * One series per request; the limiter is sequential, one request every 2 s.
//! * Stamp: JSON-stat `updated` (§4.4.1), never the `UPDATE_DATA` annotation.
//! * S6: CC BY 4.0 with attribution; non-EU/EFTA/candidate geos and the ECB-sourced
//!   `ERT_`/`IRT_` datasets narrow to `PersonalUse`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use sentinel_core::{ProviderId, ProviderManifest};

use super::address::{AddressTarget, GlobalAddress};
use super::error::MacroIntlError;
use super::licence::eurostat_licence;
use super::model::{CaptureDiagnostics, ObsWindow, SeriesCapture, SeriesMeta};
use super::period::{parse_period, Frequency};
use super::pit::{assemble, eurostat_stamp, AssembleCtx, DraftRow, PriorRow};
use super::sdmx::jsonstat::decode_jsonstat;
use super::sdmx::status::{eurostat_flags, FlagOutcome};
use super::sdmx::url::eurostat_request;
use super::source::{
    check_body, finish_capture, get_body, utc_date_text, wrong_target, MacroIntlSource,
};
use crate::http::HttpGateway;
use crate::official::clock::Clock;

#[cfg(test)]
mod contract_tests;

/// Provider id.
pub const PROVIDER: &str = "eurostat";
/// Manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");
/// Discontinued HICP dataset and its note (§4.8 item 4).
pub const DISCONTINUED: [(&str, &str); 1] =
    [("PRC_HICP_MANR", "discontinued; superseded by PRC_HICP_MINR")];

/// Eurostat connector.
#[derive(Debug)]
pub struct EurostatProvider {
    gateway: HttpGateway,
    clock: Arc<dyn Clock>,
    manifest: ProviderManifest,
    provider_id: ProviderId,
}

impl EurostatProvider {
    /// New connector over an injected gateway and clock.
    pub fn new(gateway: HttpGateway, clock: Arc<dyn Clock>) -> Result<Self, MacroIntlError> {
        Ok(Self {
            gateway,
            clock,
            manifest: ProviderManifest::from_toml_str(PROVIDER_TOML)?,
            provider_id: ProviderId::new(PROVIDER)?,
        })
    }

    async fn capture(
        &self,
        addr: &GlobalAddress,
        window: ObsWindow,
        prior: &[PriorRow],
    ) -> Result<SeriesCapture, MacroIntlError> {
        let AddressTarget::Sdmx { agency, flow, key } = &addr.target else {
            return Err(wrong_target(PROVIDER));
        };
        if agency != "ESTAT" {
            return Err(wrong_target(PROVIDER));
        }
        let req = eurostat_request(flow, &key.join("."), window)?;
        let body = get_body(PROVIDER, &self.gateway, &req).await?;
        let captured_at = self.clock.now();
        let series = decode_jsonstat(check_body(PROVIDER, &body)?, flow, key)?;

        let mut diag = CaptureDiagnostics::default();
        let stamp = series.updated.as_deref().and_then(eurostat_stamp);
        if stamp.is_none() {
            diag.stamp_unusable = 1;
        }
        let hint = series
            .freq
            .as_deref()
            .map(Frequency::from_sdmx_code)
            .transpose()?;
        let mut drafts = Vec::with_capacity(series.observations.len());
        let mut frequency = hint;
        for o in &series.observations {
            diag.rows_in += 1;
            let flags = match eurostat_flags(&o.status) {
                FlagOutcome::Keep(f) => f,
                FlagOutcome::Missing => {
                    diag.missing += 1;
                    continue;
                }
                FlagOutcome::Confidential => {
                    diag.confidential += 1;
                    continue;
                }
            };
            let Some(value) = o.value else {
                diag.missing += 1;
                continue;
            };
            let (freq, date) = parse_period(&o.time_period, hint)?;
            frequency.get_or_insert(freq);
            drafts.push(DraftRow {
                label: o.time_period.clone(),
                frequency: freq,
                date,
                value,
                flags,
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
            parse_stamp: eurostat_stamp,
        };
        let observations = assemble(&ctx, drafts, &mut diag)?;

        let mut dimensions = series.dimensions;
        if let Some((_, note)) = DISCONTINUED.iter().find(|(d, _)| d == flow) {
            dimensions.push(("note".into(), (*note).to_owned()));
        }
        let geo = dimensions
            .iter()
            .find(|(d, _)| d == "geo")
            .map(|(_, c)| c.as_str());
        let licence = eurostat_licence(flow, geo, &utc_date_text(captured_at));
        let meta = SeriesMeta {
            title: series.label,
            unit: series.unit_label,
            unit_mult: None,
            decimals: None,
            frequency: frequency.unwrap_or(Frequency::A),
            structure: Some(match &series.version {
                Some(v) => format!("ESTAT:{flow}({v})"),
                None => format!("ESTAT:{flow}"),
            }),
            dimensions,
            source_url: format!("https://doi.org/10.2908/{flow}"),
            upstream: None,
            notes: Vec::new(),
            licence,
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

impl MacroIntlSource for EurostatProvider {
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
