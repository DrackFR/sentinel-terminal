//! Vendor fetches of one job (SPEC-0026 §0.5.4 price basis, §0.5.5 connectors).
//!
//! Each job builds its connector with the public constructor and a one-entry symbol map
//! `{figi → ticker}`, over the provider's long-lived gateway (shared limiter, breaker,
//! admission and single-flight). brapi runs the TET steps itself and reads
//! `BrapiOutput.bar_basis`; Tiingo is parsed with `parse_eod`, which reads only the
//! unadjusted fields. Yahoo (personal use) is one long-lived connector, so its anonymous
//! cookie/crumb session survives across jobs; its daily chart is split-adjusted only and
//! `parse_daily` multiplies the split factors back out (exact ratios), so the bars stored
//! are as-traded raw prices (D3). Tests replace a provider with an [`OhlcvSource`] double through
//! `HostRuntimeBuilder::ohlcv_source` (never called by `src/main.rs`).

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{
    IDENTITY_MISMATCH, PRODUCER_PARSE, QUOTA_EXHAUSTED, RATE_LIMITED, UPSTREAM,
};
use sentinel_core::{
    CoreError, DataProvider, EntityResolver, Figi, ProviderOutput, ProviderRequest, RawOhlcvBar,
};
use sentinel_providers::brapi::{BarBasis, Brapi, BrapiConfig};
use sentinel_providers::personal::yahoo::{Yahoo, YahooQuery};
use sentinel_providers::{HttpGateway, ProviderError, SecretString};

use super::metered::CURRENT_JOB;
use crate::clock::{HostClock, ProviderClock};
use crate::identity::BoxFuture;

/// A test double for one provider: returns a canned output with no producer-side guard
/// (SPEC-0026 §0.5.4 test seam).
pub trait OhlcvSource: Send + Sync {
    /// Fetches and transforms `request`.
    fn fetch<'a>(
        &'a self,
        request: &'a ProviderRequest,
        resolver: &'a (dyn EntityResolver + Sync),
    ) -> BoxFuture<'a, Result<ProviderOutput, ProviderError>>;
}

/// One vendor answer, transformed.
#[derive(Debug, Clone)]
pub(crate) struct Fetched {
    pub(crate) figi: Figi,
    pub(crate) bars: Vec<RawOhlcvBar>,
    /// The host clock read when `extract_raw` returned.
    pub(crate) captured_at: Timestamp,
    /// brapi only: some kept bar was reconstructed from adjusted prices.
    pub(crate) reconstructed: bool,
    /// brapi only: the answer came from the retry without `includeRaw`.
    pub(crate) include_raw_refused: bool,
}

/// Maps a connector error to a job code (§0.5.6).
pub(crate) fn provider_error_code(err: &ProviderError) -> &'static str {
    match err {
        ProviderError::Unresolved { .. } => IDENTITY_MISMATCH,
        ProviderError::Parse { .. } => PRODUCER_PARSE,
        ProviderError::BudgetExhausted(_) => QUOTA_EXHAUSTED,
        ProviderError::Throttled { .. } | ProviderError::RateLimit(_) => RATE_LIMITED,
        ProviderError::Core(CoreError::InvalidPayload(_)) => PRODUCER_PARSE,
        _ => wire_code().unwrap_or(UPSTREAM),
    }
}

/// The code the job's wire observations imply, if any.
fn wire_code() -> Option<&'static str> {
    CURRENT_JOB
        .try_with(|job| {
            if job.wire.quota_refused.load(Ordering::SeqCst) {
                Some(QUOTA_EXHAUSTED)
            } else if job.wire.throttled.load(Ordering::SeqCst) {
                Some(RATE_LIMITED)
            } else {
                None
            }
        })
        .ok()
        .flatten()
}

/// Maps an `extract_raw` error (a `CoreError` that lost its variant) to a job code.
pub(crate) fn extract_error_code(err: &CoreError) -> &'static str {
    if let Some(code) = wire_code() {
        return code;
    }
    match err {
        CoreError::Provider(text) if text.starts_with("request budget exhausted") => {
            QUOTA_EXHAUSTED
        }
        _ => UPSTREAM,
    }
}

/// The real vendor of a routed provider.
#[derive(Clone)]
pub(crate) enum RealSource {
    /// brapi over its gateway.
    Brapi(Arc<HttpGateway>),
    /// Tiingo over its gateway.
    #[cfg(sentinel_has_global)]
    Tiingo(Arc<HttpGateway>),
    /// Yahoo Finance (personal use), one connector for the host's life.
    Yahoo(Arc<Yahoo>),
}

impl RealSource {
    /// Whether this source needs a BYOK key from the vault.
    pub(crate) fn needs_key(&self) -> bool {
        !matches!(self, Self::Yahoo(_))
    }
}

/// Where a job fetches from.
#[derive(Clone)]
pub(crate) enum JobSource {
    Real(RealSource),
    Double(Arc<dyn OhlcvSource>),
}

impl JobSource {
    /// Runs one fetch. Must run inside `CURRENT_JOB.scope`.
    pub(crate) async fn fetch(
        &self,
        request: &ProviderRequest,
        figi: &Figi,
        symbol: &str,
        key: Option<SecretString>,
        resolver: &(dyn EntityResolver + Sync),
        clock: &Arc<dyn HostClock>,
    ) -> Result<Fetched, &'static str> {
        match self {
            Self::Double(source) => {
                let output = source
                    .fetch(request, resolver)
                    .await
                    .map_err(|e| provider_error_code(&e))?;
                let captured_at = clock.now();
                match output {
                    ProviderOutput::OhlcvBars { figi, bars } => Ok(Fetched {
                        figi,
                        bars,
                        captured_at,
                        reconstructed: false,
                        include_raw_refused: false,
                    }),
                    _ => Err(PRODUCER_PARSE),
                }
            }
            Self::Real(RealSource::Brapi(gateway)) => {
                let key = key.ok_or(UPSTREAM)?;
                let symbols = HashMap::from([(figi.clone(), symbol.to_owned())]);
                let brapi = Brapi::new(Arc::clone(gateway), key, BrapiConfig::default(), symbols)
                    .map_err(|e| provider_error_code(&e))?
                    .with_clock(Arc::new(ProviderClock(Arc::clone(clock))));
                let query = brapi.transform_query(request).map_err(|_| UPSTREAM)?;
                let raw = brapi
                    .extract_raw(&query)
                    .await
                    .map_err(|e| extract_error_code(&e))?;
                let captured_at = clock.now();
                let out = brapi
                    .parse_bundle(&raw, resolver)
                    .map_err(|e| provider_error_code(&e))?;
                Ok(Fetched {
                    figi: out.figi,
                    bars: out.bars,
                    captured_at,
                    reconstructed: out.bar_basis == BarBasis::ReconstructedFromAdjusted,
                    include_raw_refused: out.include_raw_refused,
                })
            }
            #[cfg(sentinel_has_global)]
            Self::Real(RealSource::Tiingo(gateway)) => {
                use sentinel_providers::global::tiingo::{Tiingo, TiingoConfig};
                let key = key.ok_or(UPSTREAM)?;
                let symbols = HashMap::from([(figi.clone(), symbol.to_owned())]);
                let tiingo =
                    Tiingo::new(Arc::clone(gateway), key, TiingoConfig::default(), symbols)
                        .map_err(|e| provider_error_code(&e))?
                        .with_clock(Arc::new(ProviderClock(Arc::clone(clock))));
                let query = tiingo.transform_query(request).map_err(|_| UPSTREAM)?;
                let raw = tiingo
                    .extract_raw(&query)
                    .await
                    .map_err(|e| extract_error_code(&e))?;
                let captured_at = clock.now();
                let out = tiingo
                    .parse_eod(&raw, resolver)
                    .map_err(|e| provider_error_code(&e))?;
                Ok(Fetched {
                    figi: out.figi,
                    bars: out.bars,
                    captured_at,
                    reconstructed: false,
                    include_raw_refused: false,
                })
            }
            Self::Real(RealSource::Yahoo(yahoo)) => {
                let query = YahooQuery {
                    figi: figi.clone(),
                    symbol: symbol.to_owned(),
                    start: request.start,
                    end: request.end,
                    as_of: request.as_of_date,
                };
                let raw = yahoo
                    .fetch_daily_raw(&query)
                    .await
                    .map_err(|e| provider_error_code(&e))?;
                let captured_at = clock.now();
                let out = yahoo
                    .parse_daily(&raw, resolver)
                    .map_err(|e| provider_error_code(&e))?;
                Ok(Fetched {
                    figi: out.figi,
                    bars: out.bars,
                    captured_at,
                    // Split unadjustment uses exact split ratios: raw, not reconstructed
                    // from dividend-adjusted prices (`adjclose` is never read).
                    reconstructed: false,
                    include_raw_refused: false,
                })
            }
        }
    }
}
