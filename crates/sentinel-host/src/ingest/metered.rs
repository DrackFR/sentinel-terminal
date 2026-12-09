//! `MeteredTransport` (SPEC-0026 §0.5.5 "Every wire attempt is charged, against its own
//! job"): a host-owned wrapper of the production `HttpTransport`.
//!
//! The job reaches it through the `CURRENT_JOB` task-local, which the job sets around
//! its connector calls. Before each attempt (every gateway retry included) one unit of
//! the job's reservation becomes `charged`, durably. A refused charge returns
//! `ProviderError::Policy` without sending; that error has no `transport_kind`, so the
//! gateway neither retries it nor counts it in its breaker. A pre-send failure (connect
//! / DNS, invalid URL) is refunded. An attempt outside any job is refused.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use sentinel_providers::http::TransportKind;
use sentinel_providers::http::{
    BoxFuture, GatewayRequest, HeadObserver, HttpTransport, RawResponse, ResponseHead,
};
use sentinel_providers::ProviderError;

use super::quota::QuotaBook;
use super::route::RouteProvider;
use crate::clock::HostClock;

/// What one job's wire attempts showed (for job codes and the brapi plan mark).
#[derive(Debug, Default)]
pub struct JobWire {
    /// Attempts charged.
    pub attempts: AtomicU64,
    /// An HTTP 429 (or a throttling 503 with `Retry-After`) was seen.
    pub throttled: AtomicBool,
    /// Largest `Retry-After` seen, in milliseconds.
    pub retry_after_ms: AtomicU64,
    /// The quota ledger refused an attempt.
    pub quota_refused: AtomicBool,
    /// HTTP statuses in attempt order.
    pub statuses: Mutex<Vec<u16>>,
}

impl JobWire {
    fn observe(&self, head: &ResponseHead) {
        self.statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(head.status);
        if head.status == 429 || (head.status == 503 && head.retry_after.is_some()) {
            self.throttled.store(true, Ordering::SeqCst);
        }
        if let Some(wait) = head.retry_after {
            let ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
            self.retry_after_ms.fetch_max(ms, Ordering::SeqCst);
        }
    }

    /// Statuses seen so far.
    pub fn statuses(&self) -> Vec<u16> {
        self.statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The job context carried by `CURRENT_JOB`.
#[derive(Debug)]
pub struct JobContext {
    /// Job id.
    pub job_id: String,
    /// Observations.
    pub wire: JobWire,
}

tokio::task_local! {
    /// The job whose connector calls are running on this task.
    pub static CURRENT_JOB: Arc<JobContext>;
}

/// The metering wrapper of one provider's transport.
pub struct MeteredTransport {
    inner: Arc<dyn HttpTransport>,
    provider: RouteProvider,
    quota: Arc<QuotaBook>,
    clock: Arc<dyn HostClock>,
}

impl MeteredTransport {
    /// Wraps `inner` for `provider`.
    #[must_use]
    pub fn new(
        inner: Arc<dyn HttpTransport>,
        provider: RouteProvider,
        quota: Arc<QuotaBook>,
        clock: Arc<dyn HostClock>,
    ) -> Self {
        Self {
            inner,
            provider,
            quota,
            clock,
        }
    }
}

/// A failure before any request byte reached the vendor (DNS / connect, bad URL).
fn is_pre_send(err: &ProviderError) -> bool {
    matches!(
        err.transport_kind(),
        Some(TransportKind::Connect | TransportKind::InvalidUrl)
    )
}

fn refused() -> ProviderError {
    ProviderError::Policy("quota ledger exhausted".to_owned())
}

impl HttpTransport for MeteredTransport {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let ignore = |_: &ResponseHead| {};
        Box::pin(async move { self.execute_observed(req, &ignore).await })
    }

    fn execute_observed<'a>(
        &'a self,
        req: &'a GatewayRequest,
        on_head: HeadObserver<'a>,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let call = self.execute_with_headers(req, on_head);
        Box::pin(async move { call.await.map(|(resp, _)| resp) })
    }

    /// The metered round trip; keeps the `Set-Cookie` headers of the inner transport
    /// (Yahoo's anonymous cookie session needs them).
    fn execute_with_headers<'a>(
        &'a self,
        req: &'a GatewayRequest,
        on_head: HeadObserver<'a>,
    ) -> BoxFuture<'a, Result<(RawResponse, Vec<String>), ProviderError>> {
        Box::pin(async move {
            let Ok(job) = CURRENT_JOB.try_with(Arc::clone) else {
                return Err(ProviderError::Policy(
                    "vendor call outside a host job".to_owned(),
                ));
            };
            if self
                .quota
                .charge(self.provider, &job.job_id, self.clock.now())
                .await
                .is_err()
            {
                job.wire.quota_refused.store(true, Ordering::SeqCst);
                return Err(refused());
            }
            job.wire.attempts.fetch_add(1, Ordering::SeqCst);
            let observe = |head: &ResponseHead| {
                job.wire.observe(head);
                on_head(head);
            };
            let result = self.inner.execute_with_headers(req, &observe).await;
            if let Err(err) = &result {
                if is_pre_send(err) {
                    self.quota
                        .refund(self.provider, &job.job_id, self.clock.now())
                        .await;
                    job.wire.attempts.fetch_sub(1, Ordering::SeqCst);
                }
            }
            result
        })
    }
}
