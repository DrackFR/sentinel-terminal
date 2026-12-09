//! BIS Data Portal API v2 (SPEC-0033 §4.10).
//!
//! * `GET /api/v2/data/dataflow/BIS/{flow}/+/{key}` with
//!   `Accept: application/vnd.sdmx.data+csv;version=2.0.0` (PF-5(a)); `+` is the latest
//!   stable version.
//! * SDMX-CSV 2.0 with `STRUCTURE_ID` identity check; attribute-only rows (e.g.
//!   `WS_DPP`) are merged into the metadata.
//! * No stamp: `Capture` basis. Gaps are kept.
//! * S6: BIS terms of permitted use; property-price flows (`WS_SPP`, `WS_DPP`,
//!   `WS_CPP`) point to the national-sources document and narrow to `PersonalUse`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use sentinel_core::{ProviderId, ProviderManifest};

use super::address::{AddressTarget, GlobalAddress};
use super::error::MacroIntlError;
use super::licence::{bis_compiling_org, bis_licence};
use super::model::{CaptureDiagnostics, ObsWindow, SeriesCapture, SeriesMeta};
use super::period::Frequency;
use super::pit::{assemble, AssembleCtx, PriorRow};
use super::sdmx::csv::{decode_sdmx_csv, CsvRequest};
use super::sdmx::url::bis_request;
use super::source::{check_body, finish_capture, get_body, wrong_target, MacroIntlSource};
use crate::http::HttpGateway;
use crate::official::clock::Clock;

#[cfg(test)]
mod contract_tests;

/// Provider id.
pub const PROVIDER: &str = "bis";
/// Manifest source.
pub const PROVIDER_TOML: &str = include_str!("provider.toml");

/// BIS connector.
#[derive(Debug)]
pub struct BisProvider {
    gateway: HttpGateway,
    clock: Arc<dyn Clock>,
    manifest: ProviderManifest,
    provider_id: ProviderId,
}

impl BisProvider {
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
        if agency != "BIS" {
            return Err(wrong_target(PROVIDER));
        }
        let req = bis_request(flow, &key.join("."), window)?;
        let source_url = req.loggable_url();
        let body = get_body(PROVIDER, &self.gateway, &req).await?;
        let captured_at = self.clock.now();
        let expected = format!("BIS:{flow}");
        let series = decode_sdmx_csv(
            check_body(PROVIDER, &body)?,
            &CsvRequest {
                provider: PROVIDER,
                expected_structure: &expected,
                identity_component: "structure_id",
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

        let attrs = &series.attrs;
        let mut dimensions = series.dimensions.clone();
        if let Some(code) = series.dimension("COMPILING_ORG") {
            dimensions.push(("compiling_org".into(), bis_compiling_org(code)));
        }
        if let Some(b) = attrs.supp_info_breaks.as_ref().or(attrs.breaks.as_ref()) {
            dimensions.push(("breaks".into(), b.clone()));
        }
        if let Some(p) = &attrs.publications {
            dimensions.push(("publications".into(), p.clone()));
        }
        let ref_area = series.dimension("REF_AREA").unwrap_or_default();
        let licence = bis_licence(flow, attrs.source_ref.as_deref(), ref_area);
        let meta = SeriesMeta {
            title: attrs
                .title
                .clone()
                .or_else(|| attrs.title_ts.clone())
                .or_else(|| attrs.title_grp.clone()),
            unit: attrs.unit_measure.clone(),
            unit_mult: attrs.unit_mult.as_deref().and_then(|s| s.parse().ok()),
            decimals: attrs.decimals.as_deref().and_then(|s| s.parse().ok()),
            frequency,
            structure: series.structure.clone(),
            dimensions,
            // The API URL of the series, without query (no stable portal link is documented).
            source_url,
            upstream: attrs.source_ref.clone(),
            notes: Vec::new(),
            licence,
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

impl MacroIntlSource for BisProvider {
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
