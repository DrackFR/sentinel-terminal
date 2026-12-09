//! [`HttpGateway`]: the single path of every outbound HTTP call (SPEC-0004 §4.2,
//! SPEC-0028 §4.2).
//!
//! One logical request flows through, in order:
//!
//! 1. the opt-in gate of the provider's fetch mode (SPEC-0028 §4.3.5);
//! 2. single-flight de-duplication of identical idempotent requests (§4.2.3);
//! 3. per attempt: the circuit breaker (§4.2.2), the limiter max-wait guard (§4.2.1
//!    rule 5), a rate-limiter permit, download admission (§4.2.4), the request budget
//!    charge, then the transport;
//! 4. bounded, jittered retries of idempotent requests (§4.2.1).
//!
//! The gateway is the **only** retry path: the production client has its internal
//! retries disabled, so every attempt on the wire holds a limiter permit and is charged
//! to the request budget. A 429, or a 503 with `Retry-After`, is registered with the
//! limiter from the response head, before the body is read and before the permit is
//! released. Logs carry provider, host, path, status and latency only (Rule S5).

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use rand::rngs::SmallRng;
use rand::SeedableRng;
use sentinel_core::ProviderId;
use tokio::time::Instant;

use super::admission::Admission;
use super::breaker::{BreakerSnapshot, CircuitBreaker, Verdict};
use super::retry::{RequestOptions, RetryPolicy};
use super::single_flight::{FlightKey, SingleFlight};
use super::transport::{
    GatewayRequest, HttpTransport, RawResponse, ReqwestTransport, ResponseHead, UserAgent,
};
use crate::error::ProviderError;
use crate::policy::FetchGate;
use crate::rate_limit::RateLimiter;

/// Cheaply cloneable gateway (shared transport, limiter, breaker and in-flight table).
#[derive(Clone)]
pub struct HttpGateway {
    transport: Arc<dyn HttpTransport>,
    limiter: RateLimiter,
    retry: RetryPolicy,
    user_agent: Option<UserAgent>,
    breaker: Arc<CircuitBreaker>,
    /// `Some` when single-flight de-duplication is on (see [`HttpGateway::with_single_flight`]).
    flights: Option<Arc<SingleFlight>>,
    admission: Arc<Admission>,
    fetch_gate: Option<FetchGate>,
    rng: Arc<Mutex<SmallRng>>,
}

impl std::fmt::Debug for HttpGateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpGateway")
            .field("retry", &self.retry)
            .field("flights", &self.flights)
            .finish_non_exhaustive()
    }
}

/// What one attempt produced, after the breaker verdict was recorded.
enum Attempt {
    /// 2xx: done.
    Done(RawResponse),
    /// 429 or 503 with `Retry-After`: the limiter is blocked for `wait`.
    Throttled { wait: Duration, status: u16 },
    /// Transient (502/503/504 or a retryable transport kind): back off and retry.
    Transient(ProviderError),
    /// Anything else: return as is.
    Fatal(ProviderError),
}

impl HttpGateway {
    /// Production gateway over a shared HTTP/2 `reqwest` client.
    pub fn new(limiter: RateLimiter) -> Result<Self, ProviderError> {
        let transport = ReqwestTransport::new(Duration::from_secs(60))?;
        Ok(Self::with_transport(Arc::new(transport), limiter))
    }

    /// Gateway over any transport (tests inject a scripted one). It gets its own
    /// breaker and the process-wide [`Admission`] caps. Single-flight is off until
    /// [`HttpGateway::with_single_flight`]; gateways built by
    /// `ProviderRegistry::gateway` have it on.
    #[must_use]
    pub fn with_transport(transport: Arc<dyn HttpTransport>, limiter: RateLimiter) -> Self {
        Self {
            transport,
            limiter,
            retry: RetryPolicy::default(),
            user_agent: None,
            breaker: Arc::new(CircuitBreaker::new()),
            flights: None,
            admission: Admission::shared(),
            fetch_gate: None,
            rng: Arc::new(Mutex::new(SmallRng::from_rng(&mut rand::rng()))),
        }
    }

    /// Overrides the `User-Agent` of every request (e.g. the SEC EDGAR contact
    /// header). Validated, non-secret: see [`super::validate_user_agent`]. A request's
    /// own override ([`GatewayRequest::with_user_agent`]) takes precedence.
    pub fn with_user_agent(mut self, user_agent: &str) -> Result<Self, ProviderError> {
        self.user_agent = Some(UserAgent::parse(user_agent)?);
        Ok(self)
    }

    /// Overrides the 429 retry budget ([`RetryPolicy::max_retries_throttled`]).
    #[must_use]
    pub fn with_max_retries(mut self, max_retries: u32) -> Self {
        self.retry.max_retries_throttled = max_retries;
        self
    }

    /// Replaces the whole retry policy.
    #[must_use]
    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Turns on single-flight de-duplication of identical concurrent idempotent
    /// requests (SPEC-0028 §4.2.3). Clones made afterwards share the in-flight table.
    #[must_use]
    pub fn with_single_flight(mut self) -> Self {
        self.flights = Some(Arc::new(SingleFlight::default()));
        self
    }

    /// Shares a provider's circuit breaker (the registry holds one per provider id).
    #[must_use]
    pub fn with_breaker(mut self, breaker: Arc<CircuitBreaker>) -> Self {
        self.breaker = breaker;
        self
    }

    /// Replaces the admission controller (tests; the default is process-wide).
    #[must_use]
    pub fn with_admission(mut self, admission: Arc<Admission>) -> Self {
        self.admission = admission;
        self
    }

    /// Installs the provider's opt-in gate (SPEC-0028 §4.3.5).
    #[must_use]
    pub fn with_fetch_gate(mut self, gate: FetchGate) -> Self {
        self.fetch_gate = Some(gate);
        self
    }

    /// Seeds the jitter RNG (deterministic tests).
    #[must_use]
    pub fn with_rng_seed(mut self, seed: u64) -> Self {
        self.rng = Arc::new(Mutex::new(SmallRng::seed_from_u64(seed)));
        self
    }

    /// The limiter guarding this gateway.
    #[must_use]
    pub fn limiter(&self) -> &RateLimiter {
        &self.limiter
    }

    /// The retry policy.
    #[must_use]
    pub fn retry_policy(&self) -> &RetryPolicy {
        &self.retry
    }

    /// Health of this gateway's breaker.
    #[must_use]
    pub fn health(&self) -> BreakerSnapshot {
        self.breaker.snapshot()
    }

    /// Performs a rate-limited, idempotent GET. Returns the body of the first `2xx`
    /// response. A request carrying a body ([`GatewayRequest::with_json_body`]) is
    /// [`ProviderError::InvalidConfig`]: send it with [`HttpGateway::post`].
    pub async fn get(&self, req: &GatewayRequest) -> Result<RawResponse, ProviderError> {
        self.get_with(req, RequestOptions::default()).await
    }

    /// Performs a rate-limited, non-deduplicated GET that returns `(RawResponse, set_cookies)`
    /// for any HTTP status in `accepted_statuses` (in addition to `2xx`). Used for anonymous
    /// session handshakes such as `fc.yahoo.com` (which issues `Set-Cookie: A3=...` on 404).
    /// Runs through the full opt-in gate, circuit breaker, rate limiter and admission caps.
    pub async fn get_with_cookies(
        &self,
        req: &GatewayRequest,
        accepted_statuses: &[u16],
    ) -> Result<(RawResponse, Vec<String>), ProviderError> {
        if req.body.is_some() {
            return Err(ProviderError::InvalidConfig(
                "request with a body must be sent with HttpGateway::post".into(),
            ));
        }
        if let Some(gate) = &self.fetch_gate {
            gate.check()?;
        }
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
        let ticket = match self.breaker.try_acquire() {
            Ok(ticket) => ticket,
            Err(retry_after) => {
                return Err(ProviderError::CircuitOpen {
                    provider: Self::provider_id(req)?,
                    retry_after,
                })
            }
        };
        if self.limiter.block_remaining() > self.retry.max_wait {
            return Err(ProviderError::Saturated {
                host: req.host(),
                waited: Duration::ZERO,
            });
        }
        let permit = self.limiter.acquire(req.cost).await?;
        let admitted = self.admission.admit(&req.host()).await?;
        let head_seen = OnceLock::<ResponseHead>::new();
        let throttle = OnceLock::<Duration>::new();
        let limiter = &self.limiter;
        let on_head = |head: &ResponseHead| {
            let _ = head_seen.set(*head);
            if registers_block(head.status, head.retry_after) {
                throttle.get_or_init(|| limiter.on_throttled(head.retry_after));
            }
        };
        let sent = Instant::now();
        let result = self.transport.execute_with_headers(req, &on_head).await;
        let latency = sent.elapsed();
        self.limiter.record_latency(latency);
        drop(admitted);
        drop(permit);

        if let Some(wait) = throttle.get().copied() {
            ticket.record(Verdict::Unhealthy);
            return Err(ProviderError::Throttled {
                host: req.host(),
                retry_after: wait,
            });
        }
        let (resp, cookies) = match result {
            Ok(pair) => pair,
            Err(err) => {
                if err
                    .transport_kind()
                    .is_some_and(super::TransportKind::retried)
                {
                    ticket.record(Verdict::Unhealthy);
                } else {
                    drop(ticket);
                }
                return Err(err);
            }
        };
        if (200..=299).contains(&resp.status) || accepted_statuses.contains(&resp.status) {
            ticket.record(Verdict::Healthy);
            self.limiter.on_success();
            return Ok((resp, cookies));
        }
        ticket.record(Verdict::of_status(resp.status));
        Err(ProviderError::Status {
            status: resp.status,
            host: req.host(),
        })
    }

    /// [`HttpGateway::get`] with per-call options (e.g. a background job's longer
    /// `max_wait`, Owner Question Q6).
    pub async fn get_with(
        &self,
        req: &GatewayRequest,
        opts: RequestOptions,
    ) -> Result<RawResponse, ProviderError> {
        if req.body.is_some() {
            // A body makes the transport send a POST: only `post` may carry one.
            return Err(ProviderError::InvalidConfig(
                "request with a body must be sent with HttpGateway::post".into(),
            ));
        }
        self.dispatch(req, opts, true).await
    }

    /// Crate-private GET that also returns HTTP 404 responses (instead of converting
    /// them to `ProviderError::Status`) so a connector such as BCB SGS can inspect the
    /// body to distinguish a documented empty window from a transient 404 (issue #90).
    pub(crate) async fn get_allowing_not_found(
        &self,
        req: &GatewayRequest,
    ) -> Result<RawResponse, ProviderError> {
        if req.body.is_some() {
            return Err(ProviderError::InvalidConfig(
                "request with a body must be sent with HttpGateway::post".into(),
            ));
        }
        self.dispatch_inner(req, RequestOptions::default(), true, true)
            .await
    }

    /// Performs a rate-limited JSON POST (SPEC-0025 CS-2). Returns the body of the
    /// first `2xx` response.
    ///
    /// Same loop as [`HttpGateway::get`]: opt-in gate, a limiter permit before every
    /// dispatch, the budget charged on every attempt, a 429 (or 503 with
    /// `Retry-After`) registered from the response head, jittered retries, and logs
    /// carrying provider, host, path, status and latency only (never the body).
    ///
    /// The request is retried and de-duplicated only when `req.idempotent` is `true`,
    /// which for a body-carrying request means the caller set
    /// [`GatewayRequest::with_idempotent`]`(true)` (SPEC-0028 §4.2.1 rule 2). Identical
    /// concurrent idempotent POSTs share one flight; the flight key covers the method
    /// and the body, so a POST never merges with a GET or with a POST of another body.
    ///
    /// A request without a body ([`GatewayRequest::with_json_body`]) is
    /// [`ProviderError::InvalidConfig`] and reaches no transport.
    pub async fn post(&self, req: &GatewayRequest) -> Result<RawResponse, ProviderError> {
        if req.body.is_none() {
            return Err(ProviderError::InvalidConfig(
                "POST request has no body".into(),
            ));
        }
        self.dispatch(req, RequestOptions::default(), req.idempotent)
            .await
    }

    /// Shared entry point. `idempotent` decides retries and single-flight; `get`
    /// always passes `true` and `post` passes `req.idempotent` (SPEC-0025 CS-2).
    pub(crate) async fn dispatch(
        &self,
        req: &GatewayRequest,
        opts: RequestOptions,
        idempotent: bool,
    ) -> Result<RawResponse, ProviderError> {
        self.dispatch_inner(req, opts, idempotent, false).await
    }

    async fn dispatch_inner(
        &self,
        req: &GatewayRequest,
        opts: RequestOptions,
        idempotent: bool,
        accept_404: bool,
    ) -> Result<RawResponse, ProviderError> {
        if let Some(gate) = &self.fetch_gate {
            gate.check()?;
        }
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
        match (&self.flights, idempotent) {
            (Some(flights), true) => {
                let key = flight_key(req);
                flights
                    .run(key, || self.execute(req, opts, true, accept_404))
                    .await
            }
            _ => self.execute(req, opts, idempotent, accept_404).await,
        }
    }

    fn provider_id(req: &GatewayRequest) -> Result<ProviderId, ProviderError> {
        ProviderId::new(req.provider)
            .map_err(|_| ProviderError::InvalidConfig("invalid provider id on request".into()))
    }

    fn draw_backoff(&self, attempt: u32) -> Duration {
        let mut rng = self.rng.lock().unwrap_or_else(PoisonError::into_inner);
        self.retry.draw_backoff(attempt, &mut *rng)
    }

    /// The retry loop of one logical request (leader only).
    async fn execute(
        &self,
        req: &GatewayRequest,
        opts: RequestOptions,
        idempotent: bool,
        accept_404: bool,
    ) -> Result<RawResponse, ProviderError> {
        let max_wait = opts.max_wait.unwrap_or(self.retry.max_wait);
        let started = Instant::now();
        let mut throttled_retries = 0u32;
        let mut transient_retries = 0u32;
        loop {
            let attempt = self.attempt(req, max_wait, accept_404).await?;
            let elapsed = started.elapsed();
            match attempt {
                Attempt::Done(resp) => return Ok(resp),
                Attempt::Fatal(err) => return Err(err),
                Attempt::Throttled { wait, status } => {
                    let throttled = ProviderError::Throttled {
                        host: req.host(),
                        retry_after: wait,
                    };
                    let (used, cap) = if status == 429 {
                        (&mut throttled_retries, self.retry.max_retries_throttled)
                    } else {
                        (&mut transient_retries, self.retry.max_retries_transient)
                    };
                    if !idempotent || *used >= cap {
                        return Err(if status == 429 {
                            throttled
                        } else {
                            ProviderError::Status {
                                status,
                                host: req.host(),
                            }
                        });
                    }
                    // Rule 5: a wait beyond the per-call maximum is never slept through.
                    if wait > max_wait || elapsed.saturating_add(wait) > self.retry.budget {
                        return Err(throttled);
                    }
                    *used += 1;
                    // No sleep here: the limiter block releases the next permit.
                }
                Attempt::Transient(err) => {
                    if !idempotent || transient_retries >= self.retry.max_retries_transient {
                        return Err(err);
                    }
                    let wait = self.draw_backoff(transient_retries);
                    if wait > max_wait || elapsed.saturating_add(wait) > self.retry.budget {
                        return Err(err);
                    }
                    transient_retries += 1;
                    tracing::debug!(
                        provider = req.provider,
                        endpoint = %req.loggable_url(),
                        backoff_ms = wait.as_millis() as u64,
                        attempt = transient_retries,
                        "transient failure; backing off"
                    );
                    // The retry re-acquires a limiter slot after the backoff, so a
                    // backoff shorter than the spacing is padded to the next slot.
                    tokio::time::sleep(wait).await;
                }
            }
        }
    }

    /// One attempt: breaker, limiter guard and permit, admission, budget, transport.
    async fn attempt(
        &self,
        req: &GatewayRequest,
        max_wait: Duration,
        accept_404: bool,
    ) -> Result<Attempt, ProviderError> {
        let ticket = match self.breaker.try_acquire() {
            Ok(ticket) => ticket,
            Err(retry_after) => {
                return Err(ProviderError::CircuitOpen {
                    provider: Self::provider_id(req)?,
                    retry_after,
                })
            }
        };
        if self.limiter.block_remaining() > max_wait {
            // Rule 5: a limiter block longer than the per-call maximum fails fast.
            return Err(ProviderError::Saturated {
                host: req.host(),
                waited: Duration::ZERO,
            });
        }
        let permit = self.limiter.acquire(req.cost).await?;
        let admitted = self.admission.admit(&req.host()).await?;
        if let Some(budget) = &req.budget {
            // Every attempt that reaches the wire is billable: charge before dispatch.
            budget.charge()?;
        }
        // A 429 (or 503 with Retry-After) is registered as soon as its head arrives,
        // *before* the body is read (a failed body can never skip the block) and
        // *before* the permit is released (the next sequential request must already
        // see the block).
        let head_seen = OnceLock::<ResponseHead>::new();
        let throttle = OnceLock::<Duration>::new();
        let limiter = &self.limiter;
        let on_head = |head: &ResponseHead| {
            let _ = head_seen.set(*head);
            if registers_block(head.status, head.retry_after) {
                throttle.get_or_init(|| limiter.on_throttled(head.retry_after));
            }
        };
        let sent = Instant::now();
        let result = self.transport.execute_observed(req, &on_head).await;
        let latency = sent.elapsed();
        self.limiter.record_latency(latency);
        if let Ok(resp) = &result {
            // Defensive: a transport that never reported its head.
            if head_seen.get().is_none() {
                on_head(&ResponseHead {
                    status: resp.status,
                    retry_after: resp.retry_after,
                });
            }
        }
        drop(admitted);
        drop(permit);

        let Some(head) = head_seen.get().copied() else {
            // No HTTP response at all: refund the budget, classify the failure.
            if let Some(budget) = &req.budget {
                budget.refund();
            }
            let err = match result {
                Err(err) => err,
                Ok(_) => ProviderError::Transport("transport returned no response".into()),
            };
            return Ok(self.transport_failure(req, err, latency, ticket));
        };

        if let Some(wait) = throttle.get().copied() {
            ticket.record(Verdict::Unhealthy);
            // The throttled body is irrelevant: a body error does not change the outcome.
            if head.status == 429 {
                tracing::warn!(
                    provider = req.provider,
                    endpoint = %req.loggable_url(),
                    backoff_ms = wait.as_millis() as u64,
                    body_ok = result.is_ok(),
                    "http 429; backing off"
                );
            } else {
                tracing::warn!(
                    provider = req.provider,
                    endpoint = %req.loggable_url(),
                    status = head.status,
                    backoff_ms = wait.as_millis() as u64,
                    body_ok = result.is_ok(),
                    "http 503 with retry-after; backing off"
                );
            }
            return Ok(Attempt::Throttled {
                wait,
                status: head.status,
            });
        }

        let resp = match result {
            Ok(resp) => resp,
            // The head arrived but the body failed (or another failure after the head).
            Err(err) => return Ok(self.transport_failure(req, err, latency, ticket)),
        };
        tracing::debug!(
            provider = req.provider,
            endpoint = %req.loggable_url(),
            status = resp.status,
            latency_ms = latency.as_millis() as u64,
            "http response"
        );
        let verdict = Verdict::of_status(resp.status);
        ticket.record(verdict);
        if (200..=299).contains(&resp.status) {
            self.limiter.on_success();
            return Ok(Attempt::Done(resp));
        }
        if accept_404 && resp.status == 404 {
            return Ok(Attempt::Done(resp));
        }
        let err = ProviderError::Status {
            status: resp.status,
            host: req.host(),
        };
        if matches!(resp.status, 502..=504) {
            Ok(Attempt::Transient(err))
        } else {
            Ok(Attempt::Fatal(err))
        }
    }

    fn transport_failure(
        &self,
        req: &GatewayRequest,
        err: ProviderError,
        latency: Duration,
        ticket: super::breaker::BreakerTicket,
    ) -> Attempt {
        tracing::warn!(
            provider = req.provider,
            endpoint = %req.loggable_url(),
            latency_ms = latency.as_millis() as u64,
            kind = ?err.transport_kind(),
            "transport failure"
        );
        match err.transport_kind() {
            Some(kind) if kind.retried() => {
                ticket.record(Verdict::Unhealthy);
                Attempt::Transient(err)
            }
            // TLS, invalid URL and unclassified failures: not retried, not counted.
            _ => {
                drop(ticket);
                Attempt::Fatal(err)
            }
        }
    }
}

/// Single-flight key of a request. The method and the body are part of it, so a GET
/// and a POST, or two POSTs with different bodies, never share a flight (SPEC-0028
/// §4.2.3). A GET hashes `"GET"` and an empty body, exactly as before SPEC-0025 CS-2.
fn flight_key(req: &GatewayRequest) -> FlightKey {
    FlightKey::of(req.method(), req, req.body.as_deref().unwrap_or_default())
}

/// Whether a response head blocks the shared limiter: any 429, and a 503 that
/// carries `Retry-After` (SPEC-0028 §4.2.1 rule 7).
fn registers_block(status: u16, retry_after: Option<Duration>) -> bool {
    status == 429 || (status == 503 && retry_after.is_some())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    use super::*;
    use crate::error::TransportKind;
    use crate::http::{Auth, ScriptedTransport, SecretString};

    fn gateway(t: &ScriptedTransport) -> HttpGateway {
        let rl = RateLimiter::token_bucket(100, 100.0).unwrap();
        HttpGateway::with_transport(Arc::new(t.clone()), rl)
    }

    // SPEC-0028 §4.2.10 row 24 (the public `post` lands with SPEC-0025 CS-2): the
    // shared entry point already honours `idempotent = false`.
    #[tokio::test(start_paused = true)]
    async fn sf_post_not_deduplicated() {
        let t = ScriptedTransport::new();
        for _ in 0..3 {
            t.push_after(Duration::from_millis(10), RawResponse::ok("{}"));
        }
        let gw = gateway(&t).with_single_flight();
        let req = GatewayRequest::new("demo", "https://x.test/submit")
            .unwrap()
            .with_idempotent(false);
        let (a, b, c) = tokio::join!(
            gw.dispatch(&req, RequestOptions::default(), false),
            gw.dispatch(&req, RequestOptions::default(), false),
            gw.dispatch(&req, RequestOptions::default(), false),
        );
        a.unwrap();
        b.unwrap();
        c.unwrap();
        assert_eq!(
            t.requests().len(),
            3,
            "non-idempotent calls are never merged"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn gw_non_idempotent_request_not_retried() {
        for first in [Err(TransportKind::Connect), Ok(503_u16), Ok(429), Ok(502)] {
            let t = ScriptedTransport::new();
            match first {
                Err(kind) => t.push_transport_error(kind),
                Ok(status) => t.push(RawResponse {
                    status,
                    retry_after: None,
                    body: vec![],
                }),
            }
            t.push(RawResponse::ok("never reached"));
            let gw = gateway(&t);
            let req = GatewayRequest::new("demo", "https://x.test/submit")
                .unwrap()
                .with_idempotent(false);
            assert!(!req.idempotent);
            let err = gw
                .dispatch(&req, RequestOptions::default(), false)
                .await
                .unwrap_err();
            assert!(!matches!(err, ProviderError::CircuitOpen { .. }), "{err:?}");
            assert_eq!(t.requests().len(), 1, "{first:?}: exactly one attempt");
        }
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
        for i in 0..2 {
            let gw = gw.clone();
            handles.push(tokio::spawn(async move {
                // Distinct URLs: identical concurrent GETs would share one flight.
                let url = format!("https://example.invalid/x{i}");
                let req = GatewayRequest::new("uspto", &url).unwrap();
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

    // ------------------------------------------------- SPEC-0025 CS-2: POST surface

    const CS2_URL: &str = "https://x.test/v3/mapping";
    /// Distinctive text that must never leave the body (Debug output, logs).
    const BODY_MARKER: &str = "BODY-MARKER-cs2-7741";

    fn cs2_get() -> GatewayRequest {
        GatewayRequest::new("cs2_demo", CS2_URL).unwrap()
    }

    fn cs2_post(body: &str) -> GatewayRequest {
        cs2_get().with_json_body(body.as_bytes().to_vec())
    }

    fn marker_body() -> String {
        format!(r#"[{{"idType":"TICKER","idValue":"{BODY_MARKER}"}}]"#)
    }

    fn cs2_gateway(t: &ScriptedTransport, limiter: RateLimiter, seed: u64) -> HttpGateway {
        HttpGateway::with_transport(Arc::new(t.clone()), limiter)
            .with_admission(Arc::new(Admission::new()))
            .with_rng_seed(seed)
    }

    // Each CS-2 test owns its `Admission`: the process-wide one is shared with the
    // other `x.test` tests of this binary, and under `start_paused` a momentary
    // saturation would auto-advance past `ADMISSION_WAIT` and fail spuriously.
    fn cs2_default_gateway(t: &ScriptedTransport) -> HttpGateway {
        cs2_gateway(t, RateLimiter::token_bucket(100, 100.0).unwrap(), 25)
    }

    #[test]
    fn cs2_with_json_body_defaults_to_non_idempotent_unless_set_explicitly() {
        assert!(
            cs2_get().idempotent,
            "a GET request still defaults to idempotent"
        );
        assert!(
            !cs2_post("{}").idempotent,
            "a POST defaults to non-idempotent"
        );
        assert!(cs2_post("{}").with_idempotent(true).idempotent);
        assert!(
            cs2_get()
                .with_idempotent(true)
                .with_json_body(b"{}".to_vec())
                .idempotent,
            "an explicit choice made before the body is kept"
        );
        assert!(
            !cs2_get()
                .with_idempotent(false)
                .with_json_body(b"{}".to_vec())
                .idempotent
        );
        assert_eq!(cs2_get().method(), "GET");
        assert_eq!(cs2_post("{}").method(), "POST");
    }

    #[tokio::test(start_paused = true)]
    async fn cs2_get_and_post_record_method_and_body() {
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok("{}"));
        t.push(RawResponse::ok("[]"));
        let gw = cs2_default_gateway(&t);
        let body = br#"[{"idType":"TICKER","idValue":"PETR4","exchCode":"BZ"}]"#;
        assert_eq!(gw.get(&cs2_get()).await.unwrap().body, b"{}");
        let post = cs2_get().with_json_body(body.to_vec());
        assert_eq!(gw.post(&post).await.unwrap().body, b"[]");
        let seen = t.requests();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].method, "GET");
        assert!(seen[0].body.is_none());
        assert_eq!(seen[1].method, "POST");
        assert_eq!(seen[1].body.as_deref(), Some(&body[..]), "the exact bytes");
        assert_eq!(seen[1].url.as_str(), CS2_URL);
    }

    #[tokio::test(start_paused = true)]
    async fn cs2_debug_prints_the_body_length_only() {
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok("{}"));
        let gw = cs2_default_gateway(&t);
        let body = marker_body();
        let req = cs2_post(&body);
        gw.post(&req).await.unwrap();
        let recorded = t.requests().remove(0);
        assert_eq!(recorded.body.as_deref(), Some(body.as_bytes()));
        // Neither the text nor the raw byte list of the body may appear.
        let bytes_list = format!("{:?}", &body.as_bytes()[..4]);
        let bytes_list = bytes_list.trim_end_matches(']');
        let req_dbg = format!("{req:?}");
        let rec_dbg = format!("{recorded:?}");
        for text in [&req_dbg, &rec_dbg, &format!("{t:?}"), &format!("{gw:?}")] {
            assert!(!text.contains(BODY_MARKER), "body leaked: {text}");
            assert!(!text.contains(bytes_list), "body bytes leaked: {text}");
        }
        let len = body.len();
        assert!(req_dbg.contains(&format!("body_len: {len}")), "{req_dbg}");
        assert!(
            rec_dbg.contains(&format!("body_len: Some({len})")),
            "{rec_dbg}"
        );
        assert!(rec_dbg.contains("\"POST\""), "{rec_dbg}");
        // A GET request's Debug has no body field at all.
        assert!(!format!("{:?}", cs2_get()).contains("body"));
    }

    #[tokio::test(start_paused = true)]
    async fn cs2_post_without_body_is_invalid_config() {
        let t = ScriptedTransport::new();
        t.push(RawResponse::ok("{}"));
        let gw = cs2_default_gateway(&t);
        let err = gw.post(&cs2_get()).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidConfig(_)), "{err:?}");
        assert!(t.requests().is_empty(), "no transport call");
        // The converse guard: a body-carrying request is never sent by `get`, which
        // would otherwise reach the transport as a POST.
        let err = gw.get(&cs2_post("{}")).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidConfig(_)), "{err:?}");
        assert!(t.requests().is_empty(), "no transport call");
    }

    // The crate's single global TRACE subscriber routes events to this thread's sink,
    // so callsite interest caching can never hide an event from the capture (a scoped
    // `set_default` subscriber is racy in the shared unit-test binary).
    #[cfg(sentinel_has_stream)]
    #[tokio::test(start_paused = true)]
    async fn cs2_post_logs_never_contain_the_body() {
        use crate::stream::test_support::{capture_logs, logged};
        let (_guard, buf) = capture_logs();

        let t = ScriptedTransport::new();
        // Every log path of the loop: a 429, a 503 with Retry-After, a transient 502,
        // a transport failure, then the 2xx response line.
        t.push(RawResponse {
            status: 429,
            retry_after: None,
            body: vec![],
        });
        t.push(RawResponse {
            status: 503,
            retry_after: Some(Duration::from_secs(1)),
            body: vec![],
        });
        t.push(RawResponse {
            status: 502,
            retry_after: None,
            body: vec![],
        });
        t.push_transport_error(TransportKind::Connect);
        t.push(RawResponse::ok("{}"));
        let gw = cs2_gateway(&t, RateLimiter::token_bucket(100, 100.0).unwrap(), 25)
            .with_retry_policy(crate::http::RetryPolicy {
                max_retries_transient: 4,
                ..crate::http::RetryPolicy::default()
            });
        let req = cs2_post(&marker_body()).with_idempotent(true);
        gw.post(&req).await.unwrap();
        assert_eq!(t.requests().len(), 5);

        let logs = logged(&buf);
        for expected in [
            "cs2_demo",
            "x.test/v3/mapping",
            "http 429",
            "http 503",
            "transient failure",
            "transport failure",
            "http response",
        ] {
            assert!(logs.contains(expected), "missing {expected:?}: {logs}");
        }
        assert!(!logs.contains(BODY_MARKER), "body leaked: {logs}");
        assert!(!logs.contains("idValue"), "body leaked: {logs}");
    }

    #[tokio::test(start_paused = true)]
    async fn cs2_flight_key_differs_by_method_and_body() {
        let get = cs2_get();
        let a = cs2_post(r#"{"a":1}"#).with_idempotent(true);
        let b = cs2_post(r#"{"b":2}"#).with_idempotent(true);
        assert_eq!(
            flight_key(&get),
            FlightKey::of("GET", &get, &[]),
            "the GET key is unchanged"
        );
        assert_ne!(
            flight_key(&get),
            flight_key(&a),
            "method is part of the key"
        );
        assert_ne!(flight_key(&a), flight_key(&b), "body is part of the key");
        assert_eq!(flight_key(&a), flight_key(&a.clone()));
        // An empty body still differs from a GET (the method differs).
        assert_ne!(
            flight_key(&get),
            flight_key(&cs2_get().with_json_body(Vec::new()))
        );

        // Behaviour: GET, POST a, POST b and a second POST a, concurrently.
        let t = ScriptedTransport::new();
        for _ in 0..6 {
            t.push_after(Duration::from_millis(10), RawResponse::ok("{}"));
        }
        let gw = cs2_default_gateway(&t).with_single_flight();
        let mut handles = Vec::new();
        for (is_post, req) in [(false, get), (true, a.clone()), (true, b), (true, a)] {
            let gw = gw.clone();
            handles.push(tokio::spawn(async move {
                if is_post {
                    gw.post(&req).await
                } else {
                    gw.get(&req).await
                }
            }));
        }
        for h in handles {
            h.await.unwrap().unwrap();
        }
        let seen = t.requests();
        assert_eq!(
            seen.len(),
            3,
            "GET, POST a and POST b are separate flights; the two POST a share one"
        );
        assert_eq!(seen.iter().filter(|r| r.method == "GET").count(), 1);
        assert_eq!(seen.iter().filter(|r| r.method == "POST").count(), 2);
        for payload in [&br#"{"a":1}"#[..], &br#"{"b":2}"#[..]] {
            assert_eq!(
                seen.iter()
                    .filter(|r| r.body.as_deref() == Some(payload))
                    .count(),
                1,
                "each distinct body is sent exactly once"
            );
        }

        // Two identical non-idempotent POSTs are never merged.
        let n = cs2_post(r#"{"a":1}"#);
        assert!(!n.idempotent);
        let (x, y) = (gw.clone(), gw.clone());
        let (n1, n2) = (n.clone(), n);
        let h1 = tokio::spawn(async move { x.post(&n1).await });
        let h2 = tokio::spawn(async move { y.post(&n2).await });
        h1.await.unwrap().unwrap();
        h2.await.unwrap().unwrap();
        assert_eq!(t.requests().len(), 5);
    }

    /// Charges and refunds of a [`crate::http::RequestBudget`].
    #[derive(Default)]
    struct TallyBudget {
        charged: AtomicU32,
        refunded: AtomicU32,
    }

    impl crate::http::RequestBudget for TallyBudget {
        fn charge(&self) -> Result<(), ProviderError> {
            self.charged.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn refund(&self) {
            self.refunded.fetch_add(1, Ordering::SeqCst);
        }
    }

    enum Step {
        Status(u16, Option<u64>),
        Fail(TransportKind),
    }

    /// What one logical call did: outcome, dispatch offsets, budget and limiter state.
    #[derive(Debug, PartialEq)]
    struct Trace {
        outcome: Result<Vec<u8>, String>,
        offsets: Vec<Duration>,
        charged: u32,
        refunded: u32,
        block_after: Duration,
        consecutive_unhealthy: u32,
    }

    async fn run_script(script: &[Step], post: bool, idempotent: bool) -> Trace {
        let t = ScriptedTransport::new();
        for step in script {
            match step {
                Step::Status(status, ra) => t.push(RawResponse {
                    status: *status,
                    retry_after: ra.map(Duration::from_secs),
                    body: if *status == 200 {
                        b"ok".to_vec()
                    } else {
                        vec![]
                    },
                }),
                Step::Fail(kind) => t.push_transport_error(*kind),
            }
        }
        let limiter = RateLimiter::gcra_fixed_window(1, Duration::from_millis(110), 1).unwrap();
        let gw = cs2_gateway(&t, limiter.clone(), 25);
        let budget = Arc::new(TallyBudget::default());
        let req = cs2_get().with_budget(Arc::clone(&budget) as Arc<dyn crate::http::RequestBudget>);
        let req = if post {
            req.with_json_body(b"{\"q\":1}".to_vec())
                .with_idempotent(idempotent)
        } else {
            req
        };
        let t0 = Instant::now();
        let result = if post {
            gw.post(&req).await
        } else {
            gw.get(&req).await
        };
        let trace = Trace {
            outcome: result.map(|r| r.body).map_err(|e| format!("{e:?}")),
            offsets: t.requests().iter().map(|r| r.at - t0).collect(),
            charged: budget.charged.load(Ordering::SeqCst),
            refunded: budget.refunded.load(Ordering::SeqCst),
            block_after: limiter.block_remaining(),
            consecutive_unhealthy: gw.health().consecutive_unhealthy,
        };
        assert!(t
            .requests()
            .iter()
            .all(|r| r.method == if post { "POST" } else { "GET" }));
        trace
    }

    #[tokio::test(start_paused = true)]
    async fn cs2_post_429_retry_and_budget_match_get() {
        use Step::{Fail, Status};
        let scripts: [&[Step]; 7] = [
            &[Status(429, None), Status(200, None)],
            &[
                Status(429, Some(1)),
                Status(429, Some(2)),
                Status(200, None),
            ],
            &[Status(503, Some(1)), Status(200, None)],
            &[Status(502, None), Status(504, None), Status(200, None)],
            &[Fail(TransportKind::Connect), Status(200, None)],
            &[Status(429, Some(30)), Status(200, None)],
            &[Status(500, None), Status(200, None)],
        ];
        for (i, script) in scripts.iter().enumerate() {
            let get = run_script(script, false, true).await;
            let post = run_script(script, true, true).await;
            assert_eq!(post, get, "script {i}: an idempotent POST behaves as a GET");

            // A non-idempotent POST makes one attempt but still charges the budget
            // and registers a 429 (or 503 with Retry-After) from the head.
            let once = run_script(script, true, false).await;
            assert_eq!(once.offsets, vec![Duration::ZERO], "script {i}");
            assert_eq!(once.charged, 1, "script {i}");
            if let Status(429 | 503, Some(_)) | Status(429, None) = script[0] {
                assert!(once.block_after > Duration::ZERO, "script {i}: {once:?}");
                assert!(once.outcome.is_err(), "script {i}");
            }
        }
    }
}
