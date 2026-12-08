//! [`HttpGateway`]: every outbound call acquires a rate-limiter permit first,
//! reports latency to the limiter and retries HTTP 429 with jittered exponential
//! backoff. Logs carry provider, host, path, status and latency only (Rule S5).
//!
//! The gateway is the **only** retry path: the production client has its internal
//! retries disabled, so every attempt on the wire holds a limiter permit and is charged
//! to the request budget. A 429 is registered with the limiter from the response head,
//! before the body is read and before the permit is released.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::time::Instant;

use super::transport::{
    GatewayRequest, HttpTransport, RawResponse, ReqwestTransport, ResponseHead, UserAgent,
};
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
    user_agent: Option<UserAgent>,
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
            user_agent: None,
        }
    }

    /// Overrides the `User-Agent` of every request (e.g. the SEC EDGAR contact
    /// header). Validated, non-secret: see [`super::validate_user_agent`]. A request's
    /// own override ([`GatewayRequest::with_user_agent`]) takes precedence.
    pub fn with_user_agent(mut self, user_agent: &str) -> Result<Self, ProviderError> {
        self.user_agent = Some(UserAgent::parse(user_agent)?);
        Ok(self)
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
        let with_ua;
        let req = match (&self.user_agent, &req.user_agent) {
            (Some(ua), None) => {
                with_ua = GatewayRequest {
                    user_agent: Some(ua.clone()),
                    ..req.clone()
                };
                &with_ua
            }
            _ => req,
        };
        let mut attempt = 0u32;
        loop {
            let permit = self.limiter.acquire(req.cost).await?;
            if let Some(budget) = &req.budget {
                // Every attempt is billable, so charge before dispatch (not per call).
                budget.charge()?;
            }
            // A 429 is registered as soon as its head arrives, *before* the body is read
            // (a failed body can never skip the block) and *before* the permit is
            // released (the next sequential request must already see the block).
            let throttle = OnceLock::<Duration>::new();
            let limiter = &self.limiter;
            let on_head = |head: &ResponseHead| {
                if head.status == 429 {
                    throttle.get_or_init(|| limiter.on_throttled(head.retry_after));
                }
            };
            let started = Instant::now();
            let result = self.transport.execute_observed(req, &on_head).await;
            let latency = started.elapsed();
            self.limiter.record_latency(latency);
            let throttled = match (throttle.get(), &result) {
                (Some(wait), _) => Some(*wait),
                // Defensive: a transport that never reported its head.
                (None, Ok(r)) if r.status == 429 => Some(self.limiter.on_throttled(r.retry_after)),
                _ => None,
            };
            drop(permit);

            if let Some(wait) = throttled {
                // The 429 body is irrelevant: a body error does not change the outcome.
                tracing::warn!(
                    provider = req.provider,
                    endpoint = %req.loggable_url(),
                    backoff_ms = wait.as_millis() as u64,
                    body_ok = result.is_ok(),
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
                continue;
            }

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
            if (200..=299).contains(&resp.status) {
                self.limiter.on_success();
                return Ok(resp);
            }
            return Err(ProviderError::Status {
                status: resp.status,
                host: req.host(),
            });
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
        assert!(
            err.contains("500") && !err.contains("SUPERSECRETKEY"),
            "{err}"
        );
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

    #[test]
    fn user_agent_override_is_validated() {
        assert!(crate::http::validate_user_agent("Sentinel research ops@example.org").is_ok());
        assert_eq!(
            crate::http::validate_user_agent("  Sentinel x@y.z  ").unwrap(),
            "Sentinel x@y.z"
        );
        let long = "a".repeat(257);
        for bad in [
            "",
            "   ",
            "bad\r\nX-Evil: 1",
            "tab\there",
            "caf\u{e9}",
            long.as_str(),
        ] {
            assert!(
                matches!(
                    crate::http::validate_user_agent(bad),
                    Err(ProviderError::InvalidConfig(_))
                ),
                "{bad:?}"
            );
        }
        let t = ScriptedTransport::new();
        let rl = RateLimiter::token_bucket(10, 10.0).unwrap();
        let gw = HttpGateway::with_transport(Arc::new(t), rl);
        assert!(gw.clone().with_user_agent("").is_err());
        assert!(gw.with_user_agent("Sentinel ops@example.org").is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn user_agent_override_reaches_the_transport_request() {
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok("{}"));
        let rl = RateLimiter::token_bucket(10, 10.0).unwrap();
        let gw = HttpGateway::with_transport(Arc::new(t.clone()), rl)
            .with_user_agent("Sentinel ops@example.org")
            .unwrap();
        let req = GatewayRequest::new("sec", "https://example.invalid/x").unwrap();
        gw.get(&req).await.unwrap();
        assert_eq!(
            t.requests()[0].user_agent.as_deref(),
            Some("Sentinel ops@example.org")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn throttle_is_registered_before_the_sequential_permit_is_released() {
        let t = ScriptedTransport::new();
        t.push(RawResponse {
            status: 429,
            retry_after: Some(Duration::from_secs(5)),
            body: vec![],
        });
        t.push(RawResponse::ok("{}"));
        t.push(RawResponse::ok("{}"));
        let rl = RateLimiter::sequential_burst_one(Duration::ZERO);
        let gw = HttpGateway::with_transport(Arc::new(t.clone()), rl);
        let t0 = Instant::now();
        let mut handles = Vec::new();
        for _ in 0..2 {
            let gw = gw.clone();
            handles.push(tokio::spawn(async move {
                let req = GatewayRequest::new("uspto", "https://example.invalid/x").unwrap();
                gw.get(&req).await.unwrap();
            }));
            tokio::task::yield_now().await;
        }
        for h in handles {
            h.await.unwrap();
        }
        let times: Vec<Duration> = t.requests().iter().map(|r| r.at - t0).collect();
        assert_eq!(times.len(), 3);
        assert_eq!(times[0], Duration::ZERO);
        // The second queued request must not be dispatched before the 5 s block lifts.
        assert!(times[1] >= Duration::from_secs(5), "{times:?}");
        assert!(times[2] >= Duration::from_secs(5), "{times:?}");
    }

    /// Reports a 429 head (Retry-After 30 s), then fails while reading the body.
    struct HeadThenBodyError;

    impl HttpTransport for HeadThenBodyError {
        fn execute<'a>(
            &'a self,
            _req: &'a GatewayRequest,
        ) -> crate::http::BoxFuture<'a, Result<RawResponse, ProviderError>> {
            Box::pin(async { Err(ProviderError::Transport("unused".into())) })
        }

        fn execute_observed<'a>(
            &'a self,
            _req: &'a GatewayRequest,
            on_head: crate::http::HeadObserver<'a>,
        ) -> crate::http::BoxFuture<'a, Result<RawResponse, ProviderError>> {
            Box::pin(async move {
                on_head(&ResponseHead {
                    status: 429,
                    retry_after: Some(Duration::from_secs(30)),
                });
                Err(ProviderError::Transport(
                    "error decoding response body".into(),
                ))
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_429_whose_body_fails_still_blocks_the_limiter() {
        let rl = RateLimiter::sequential_burst_one(Duration::ZERO);
        let gw = HttpGateway::with_transport(Arc::new(HeadThenBodyError), rl.clone())
            .with_max_retries(0);
        let req = GatewayRequest::new("loopback", "https://example.invalid/x").unwrap();
        let err = gw.get(&req).await.unwrap_err();
        assert!(
            matches!(err, ProviderError::Throttled { retry_after, .. } if retry_after == Duration::from_secs(30)),
            "{err:?}"
        );
        assert_eq!(rl.block_remaining(), Duration::from_secs(30));
    }

    #[tokio::test(start_paused = true)]
    async fn scripted_transport_debug_never_prints_the_credential() {
        const KEY: &str = "KEY-IN-DEBUG-31337";
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok("{}"));
        let gw = gateway(&t);
        let req = GatewayRequest::new("fred_alfred", "https://example.invalid/o")
            .unwrap()
            .with_auth(Auth::Query {
                name: "api_key",
                value: SecretString::new(KEY),
            });
        gw.get(&req).await.unwrap();
        let dbg = format!("{t:?} {:?}", t.requests());
        assert!(!dbg.contains(KEY) && dbg.contains("[REDACTED]"), "{dbg}");
    }
}
