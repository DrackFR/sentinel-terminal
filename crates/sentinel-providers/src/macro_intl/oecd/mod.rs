//! OECD Data API, SDMX REST with `format=csvfile` (SDMX-CSV 1.0) (SPEC-0033 §4.9).
//!
//! * Agency and flow are sent as typed; the API is case-insensitive for them, so the
//!   `DATAFLOW` identity check keeps one canonical id per series (D1).
//! * No stamp: `Capture` basis. `meta.prepared` and `Last-Modified` are never used.
//! * Economic Outlook (`DSD_EO*`) leaves `OBS_STATUS` empty for projections; the period
//!   rule flags future periods and the series carries `mixed_history_projection`.
//! * S6: `CONF_STATUS` other than `F` narrows to `PersonalUse`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use sentinel_core::{ProviderId, ProviderManifest};

use super::address::{AddressTarget, GlobalAddress};
use super::error::MacroIntlError;
use super::licence::oecd_licence;
use super::model::{CaptureDiagnostics, ObsWindow, SeriesCapture, SeriesMeta};
use super::period::Frequency;
use super::pit::{
    assemble, is_mixed_projection_source, AssembleCtx, PriorRow, MIXED_HISTORY_PROJECTION,
};
use super::sdmx::csv::{decode_sdmx_csv, CsvRequest};
use super::sdmx::url::oecd_request;
use super::source::{
    check_body, finish_capture, get_body, utc_date_text, wrong_target, MacroIntlSource,
};
use crate::http::HttpGateway;
use crate::official::clock::Clock;

#[cfg(test)]
mod contract_tests;

/// Provider id.
pub const PROVIDER: &str = "oecd";
/// Manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");

/// OECD connector.
#[derive(Debug)]
pub struct OecdProvider {
    gateway: HttpGateway,
    clock: Arc<dyn Clock>,
    manifest: ProviderManifest,
    provider_id: ProviderId,
}

impl OecdProvider {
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
        if addr.provider_id != PROVIDER {
            return Err(wrong_target(PROVIDER));
        }
        let dotted = key.join(".");
        let req = oecd_request(agency, flow, &dotted, window)?;
        let body = get_body(PROVIDER, &self.gateway, &req).await?;
        let captured_at = self.clock.now();
        let expected = format!("{agency}:{flow}");
        let series = decode_sdmx_csv(
            check_body(PROVIDER, &body)?,
            &CsvRequest {
                provider: PROVIDER,
                expected_structure: &expected,
                identity_component: "dataflow",
                key,
            },
        )?;

        let mut diag = CaptureDiagnostics::default();
        let hint = series
            .dimension("FREQ")
            .map(Frequency::from_sdmx_code)
            .transpose()?;
        let drafts = series.draft_rows(hint, &mut diag)?;
        let frequency = hint
            .or_else(|| drafts.first().map(|d| d.frequency))
            .unwrap_or(Frequency::A);
        let ctx = AssembleCtx {
            provider: PROVIDER,
            provider_id: &self.provider_id,
            series_id: &addr.series_id,
            stamp: None,
            captured_at,
            prior,
            release: None,
            window,
            parse_stamp: |_| None,
        };
        let observations = assemble(&ctx, drafts, &mut diag)?;
        let mut notes = Vec::new();
        if is_mixed_projection_source(PROVIDER, "", flow) {
            notes.push(MIXED_HISTORY_PROJECTION);
        }
        let attrs = &series.attrs;
        let meta = SeriesMeta {
            title: attrs.title.clone().or_else(|| attrs.title_ts.clone()),
            unit: attrs.unit_measure.clone(),
            unit_mult: attrs.unit_mult.as_deref().and_then(|s| s.parse().ok()),
            decimals: attrs.decimals.as_deref().and_then(|s| s.parse().ok()),
            frequency,
            structure: series.structure.clone(),
            dimensions: series.dimensions.clone(),
            source_url: format!(
                "https://data-explorer.oecd.org/vis?df[ds]=dsDisseminateFinalDMZ&df[ag]={agency}&df[id]={flow}&dq={dotted}"
            ),
            upstream: None,
            notes,
            licence: oecd_licence(flow, &utc_date_text(captured_at), series.conf_restricted),
        };
        Ok(finish_capture(
            addr,
            meta,
            observations,
            captured_at,
            None,
            diag,
        ))
    }
}

impl MacroIntlSource for OecdProvider {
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
