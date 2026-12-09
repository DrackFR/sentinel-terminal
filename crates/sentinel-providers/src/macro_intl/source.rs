//! The [`MacroIntlSource`] trait and the shared `DataProvider` adapter (SPEC-0033
//! §4.12), plus the body checks every connector applies (§4.0).
//!
//! **Injection only.** The gateway and the clock are always injected by the host;
//! nothing under `src/macro_intl/**` builds a production transport, gateway or clock.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, ProviderManifest, ProviderOutput,
    ProviderRequest,
};

use super::address::{GlobalAddress, GlobalSeriesResolver};
use super::error::{map_gateway_error, MacroIntlError};
use super::model::{
    CaptureDiagnostics, FreshnessHint, ObsWindow, SeriesCapture, SeriesMeta, SourceStamp,
};
use super::pit::{Assembled, PriorRow};
use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Largest accepted response body.
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

/// One connector of this module.
pub trait MacroIntlSource: Send + Sync {
    /// Provider id (`worldbank`, `dbnomics`, `eurostat`, `oecd`, `bis`).
    fn provider_id(&self) -> &'static str;
    /// Manifest.
    fn manifest(&self) -> &ProviderManifest;
    /// Captures one series. `prior` are the open rows the host holds (`&[]` on the
    /// `DataProvider` path).
    fn fetch_capture<'a>(
        &'a self,
        addr: &'a GlobalAddress,
        window: ObsWindow,
        prior: &'a [PriorRow],
    ) -> BoxFuture<'a, Result<SeriesCapture, MacroIntlError>>;
}

/// Vendor query of the adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroIntlQuery {
    /// Routed address (its `series_id` is the canonical id itself).
    pub address: GlobalAddress,
    /// Window on `observation_date`.
    pub window: ObsWindow,
    /// Knowledge cutoff.
    pub as_of: Timestamp,
}

/// One generic adapter: every connector is exposed as a `DataProvider`.
#[derive(Debug)]
pub struct MacroIntlProvider<S: MacroIntlSource> {
    source: S,
    resolver: Arc<GlobalSeriesResolver>,
}

impl<S: MacroIntlSource> MacroIntlProvider<S> {
    /// Wraps a connector.
    pub fn new(source: S, resolver: Arc<GlobalSeriesResolver>) -> Self {
        Self { source, resolver }
    }

    /// The wrapped connector.
    pub fn source(&self) -> &S {
        &self.source
    }
}

fn unsupported(reason: &str) -> CoreError {
    ProviderError::Unsupported(format!("macro_intl: {reason}")).into()
}

impl<S: MacroIntlSource> DataProvider for MacroIntlProvider<S> {
    type VendorQuery = MacroIntlQuery;
    type RawPayload = (SeriesCapture, Timestamp);

    fn manifest(&self) -> &ProviderManifest {
        self.source.manifest()
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(id) = &req.topic else {
            return Err(unsupported("only macro:pit:<SERIES> topics are served"));
        };
        if self.resolver.provider_for(id) != Some(self.source.provider_id()) {
            return Err(unsupported(&format!(
                "series is not served by {}",
                self.source.provider_id()
            )));
        }
        let address = self
            .resolver
            .from_series_id(id)
            .map_err(|e| unsupported(e.code()))?;
        Ok(MacroIntlQuery {
            address,
            window: ObsWindow {
                start: req.start,
                end: req.end,
            },
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let capture = self
            .source
            .fetch_capture(&query.address, query.window, &[])
            .await?;
        Ok((capture, query.as_of))
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let (capture, as_of) = raw;
        let mut rows: Vec<_> = capture
            .observations
            .into_iter()
            .map(|o| o.obs)
            .filter(|o| o.is_visible_as_of(as_of))
            .collect();
        rows.sort_by(|a, b| {
            a.observation_date
                .cmp(&b.observation_date)
                .then(a.known_at.cmp(&b.known_at))
        });
        Ok(ProviderOutput::MacroObservations(rows))
    }
}

/// One GET through the gateway, mapped per §4.5.5.
pub(crate) async fn get_body(
    provider: &'static str,
    gateway: &HttpGateway,
    req: &GatewayRequest,
) -> Result<Vec<u8>, MacroIntlError> {
    gateway
        .get(req)
        .await
        .map(|r| r.body)
        .map_err(|e| map_gateway_error(provider, e))
}

/// Body checks (§4.0): at most [`MAX_BODY_BYTES`], one optional UTF-8 BOM removed,
/// valid UTF-8. Returns the body without its BOM.
pub(crate) fn check_body<'a>(
    provider: &'static str,
    body: &'a [u8],
) -> Result<&'a [u8], MacroIntlError> {
    if body.len() > MAX_BODY_BYTES {
        return Err(MacroIntlError::parse(provider, "body exceeds 32 MiB"));
    }
    let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    if std::str::from_utf8(body).is_err() {
        return Err(MacroIntlError::parse(provider, "body is not valid UTF-8"));
    }
    Ok(body)
}

/// The address does not carry this connector's target type.
pub(crate) fn wrong_target(provider: &'static str) -> MacroIntlError {
    MacroIntlError::Provider(ProviderError::Unsupported(format!(
        "macro_intl: address is not a {provider} target"
    )))
}

/// Builds the capture and its freshness hint (§4.3.3).
///
/// The hint uses the latest emittable observation **before** the window filter, so a
/// capture with a historical window of a current series is not reported as lagging.
pub(crate) fn finish_capture(
    address: &GlobalAddress,
    meta: SeriesMeta,
    assembled: Assembled,
    captured_at: Timestamp,
    stamp: Option<SourceStamp>,
    diagnostics: CaptureDiagnostics,
) -> SeriesCapture {
    let freshness = FreshnessHint::compute(meta.frequency, assembled.latest_emittable, captured_at);
    SeriesCapture {
        address: address.clone(),
        meta,
        observations: assembled.observations,
        captured_at,
        stamp,
        diagnostics,
        freshness,
    }
}

/// `{DATE}` placeholder: `captured_at` in UTC as `YYYY-MM-DD`.
pub(crate) fn utc_date_text(ts: Timestamp) -> String {
    ts.strftime("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn body_checks() {
        assert_eq!(check_body("oecd", b"\xEF\xBB\xBFa,b").unwrap(), b"a,b");
        assert!(check_body("oecd", b"\xFF\xFE").is_err());
        let big = vec![b' '; MAX_BODY_BYTES + 1];
        assert!(matches!(
            check_body("oecd", &big),
            Err(MacroIntlError::Parse { .. })
        ));
    }
}
