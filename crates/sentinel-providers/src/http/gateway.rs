//! [`HttpGateway`]: every outbound call acquires a rate-limiter permit first,
//! reports latency to the limiter and retries HTTP 429 with jittered exponential
//! backoff. Logs carry provider, host, path, status and latency only (Rule S5).

use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use super::transport::{GatewayRequest, HttpTransport, RawResponse, ReqwestTransport};
use crate::error::ProviderError;
use crate::rate_limit::RateLimiter;

/// Default number of retries after an HTTP 429.
pub const DEFAULT_MAX_RETRIES: u32 = 4;

/// Cheaply cloneable gateway (shared transport and limiter).
#[derive(Clone)]
pub struct HttpGateway {
    transport: Arc<dyn HttpTransport>,
    limiter: RateLimiter,
    max_retries: u32,
}

impl std::fmt::Debug for HttpGateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpGateway")
            .field("max_retries", &self.max_retries)
            .finish_non_exhaustive()
    }
}

impl HttpGateway {
    /// Production gateway over a shared HTTP/2 `reqwest` client.
    pub fn new(limiter: RateLimiter) -> Result<Self, ProviderError> {
        let transport = ReqwestTransport::new(Duration::from_secs(60))?;
        Ok(Self::with_transport(Arc::new(transport), limiter))
    }

    /// Gateway over any transport (tests inject a scripted one).
    #[must_use]
    pub fn with_transport(transport: Arc<dyn HttpTransport>, limiter: RateLimiter) -> Self {
        Self {
            transport,
            limiter,
            max_retries: DEFAULT_MAX_RETRIES,
        }
    }

    /// Overrides the 429 retry budget.
    #[must_use]
    pub fn with_max_retries(mut self, max_retries: u32) -> Self {
        self.max_retries = max_retries;
        self
    }

    /// The limiter guarding this gateway.
    #[must_use]
    pub fn limiter(&self) -> &RateLimiter {
        &self.limiter
    }

    /// Performs a rate-limited GET. Returns the body of the first `2xx` response.
    pub async fn get(&self, req: &GatewayRequest) -> Result<RawResponse, ProviderError> {
        let mut attempt = 0u32;
        loop {
            let permit = self.limiter.acquire(req.cost).await?;
            let started = Instant::now();
            let result = self.transport.execute(req).await;
            let latency = started.elapsed();
            self.limiter.record_latency(latency);
            drop(permit);

            let resp = match result {
                Ok(resp) => resp,
                Err(err) => {
                    tracing::warn!(
                        provider = req.provider,
                        endpoint = %req.loggable_url(),
                        latency_ms = latency.as_millis() as u64,
                        "transport failure"
                    );
                    return Err(err);
                }
            };
            tracing::debug!(
                provider = req.provider,
                endpoint = %req.loggable_url(),
                status = resp.status,
                latency_ms = latency.as_millis() as u64,
                "http response"
            );
            match resp.status {
                200..=299 => {
                    self.limiter.on_success();
                    return Ok(resp);
                }
                429 => {
                    let wait = self.limiter.on_throttled(resp.retry_after);
                    tracing::warn!(
                        provider = req.provider,
                        endpoint = %req.loggable_url(),
                        backoff_ms = wait.as_millis() as u64,
                        attempt,
                        "http 429; backing off"
                    );
                    if attempt >= self.max_retries {
                        return Err(ProviderError::Throttled {
                            host: req.host(),
                            retry_after: wait,
                        });
                    }
                    attempt += 1;
                }
                status => {
                    return Err(ProviderError::Status {
                        status,
                        host: req.host(),
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::Arc;

    use super::*;
    use crate::http::{Auth, ScriptedTransport, SecretString};

    fn gateway(t: &ScriptedTransport) -> HttpGateway {
        let rl = RateLimiter::token_bucket(100, 100.0).unwrap();
        HttpGateway::with_transport(Arc::new(t.clone()), rl)
    }

    #[tokio::test(start_paused = true)]
    async fn retries_429_with_backoff_then_succeeds() {
        let t = ScriptedTransport::new();
        t.push(RawResponse {
            status: 429,
            retry_after: None,
            body: vec![],
        });
        t.push(RawResponse::ok("{}"));
        let gw = gateway(&t);
        let req = GatewayRequest::new("brapi", "https://brapi.dev/api/quote/PETR4").unwrap();
        let t0 = Instant::now();
        let resp = gw.get(&req).await.unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(t.requests().len(), 2);
        let waited = Instant::now() - t0;
        assert!(waited >= Duration::from_millis(50), "{waited:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_after_retry_budget() {
        let t = ScriptedTransport::new();
        for _ in 0..3 {
            t.push(RawResponse {
                status: 429,
                retry_after: Some(Duration::from_secs(1)),
                body: vec![],
            });
        }
        let gw = gateway(&t).with_max_retries(2);
        let req = GatewayRequest::new("brapi", "https://brapi.dev/x").unwrap();
        let err = gw.get(&req).await.unwrap_err();
        assert!(matches!(err, ProviderError::Throttled { .. }), "{err:?}");
        assert_eq!(t.requests().len(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn non_success_status_is_an_error_without_query() {
        let t = ScriptedTransport::new();
        t.push(RawResponse {
            status: 500,
            retry_after: None,
            body: vec![],
        });
        let gw = gateway(&t);
        let req = GatewayRequest::new("fred_alfred", "https://api.stlouisfed.org/fred/x")
            .unwrap()
            .with_auth(Auth::Query {
                name: "api_key",
                value: SecretString::new("SUPERSECRETKEY"),
            });
        let err = gw.get(&req).await.unwrap_err().to_string();
        assert!(err.contains("500") && !err.contains("SUPERSECRETKEY"), "{err}");
    }

    #[tokio::test(start_paused = true)]
    async fn debug_and_loggable_urls_never_leak_credentials() {
        const TOKEN: &str = "TOKEN-SHOULD-NEVER-APPEAR-42";
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok("{}"));
        let gw = gateway(&t);
        let req = GatewayRequest::new("fred_alfred", "https://api.stlouisfed.org/fred/series")
            .unwrap()
            .with_query("series_id", "CPIAUCSL")
            .with_auth(Auth::Query {
                name: "api_key",
                value: SecretString::new(TOKEN),
            });
        gw.get(&req).await.unwrap();
        // The token DID reach the transport (it is injected at the last moment)...
        assert!(t.requests()[0].url.as_str().contains(TOKEN));
        // ...but never reaches Debug output or the loggable URL.
        let dbg = format!("{req:?} {:?} {gw:?}", req.auth);
        assert!(dbg.contains("[REDACTED]") && !dbg.contains(TOKEN), "{dbg}");
        assert!(!req.loggable_url().contains(TOKEN));
        assert!(!req.loggable_url().contains("api_key"));
        let bearer = Auth::Bearer(SecretString::new(TOKEN));
        assert_eq!(format!("{bearer:?}"), "[REDACTED]");
    }
}
