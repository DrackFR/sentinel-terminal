#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]
//! Shared helpers of the SPEC-0032 provider news tests (§4.9.3, §4.12): synthetic
//! fixture loading, a scripted gateway, test wrappers implementing `NewsSource`, and
//! the endpoint-only request check of §4.7.5. Included with
//! `#[path = "news_support.rs"] mod support;`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use sentinel_core::news::{NewsFrame, NewsItem};
use sentinel_core::{
    CoreError, EntityNode, EntityResolver, Figi, InstrumentNode, Lei, ProviderId,
    VendorTickerMapping,
};
use sentinel_providers::http::{
    GatewayRequest, HttpGateway, RawResponse, RetryPolicy, ScriptedTransport,
};
use sentinel_providers::news::{
    fetch_poll, ingest_poll, NewsError, NewsPollStats, NewsSource, NewsSourceDescriptor, NewsState,
    ParseContext, RawCandidate, SourceStatus,
};
use sentinel_providers::official::clock::FixedClock;
use sentinel_providers::RateLimiter;

/// Reception instant used by most tests.
pub const T0: &str = "2026-12-08T13:00:00Z";
/// A later poll.
pub const T1: &str = "2026-12-08T13:20:00Z";
/// A still later poll.
pub const T2: &str = "2026-12-08T13:40:00Z";

/// Root of the news fixtures.
pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/news")
}

/// Bytes of one news fixture, relative to `tests/fixtures/news`.
pub fn news_fixture(rel: &str) -> Vec<u8> {
    let path = fixtures_dir().join(rel);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
}

pub fn ts(rfc3339: &str) -> jiff::Timestamp {
    rfc3339.parse().unwrap()
}

pub fn ns(rfc3339: &str) -> i64 {
    i64::try_from(ts(rfc3339).as_nanosecond()).unwrap()
}

pub fn clock(rfc3339: &str) -> FixedClock {
    FixedClock(ts(rfc3339))
}

pub fn pid(id: &str) -> ProviderId {
    ProviderId::new(id).unwrap()
}

/// Gateway over a scripted transport: permissive limiter, no transient retry, so one
/// scripted 503 ends the call (the pipeline adds no retry loop of its own).
pub fn scripted_gateway(t: &ScriptedTransport) -> HttpGateway {
    HttpGateway::with_transport(
        std::sync::Arc::new(t.clone()),
        RateLimiter::token_bucket(1000, 1000.0).unwrap(),
    )
    .with_retry_policy(RetryPolicy {
        max_retries_transient: 0,
        max_retries_throttled: 0,
        ..RetryPolicy::default()
    })
}

pub fn ok(body: Vec<u8>) -> RawResponse {
    RawResponse::ok(body)
}

pub fn status(code: u16) -> RawResponse {
    RawResponse {
        status: code,
        retry_after: None,
        body: Vec::new(),
    }
}

/// Resolver that resolves nothing (the official sources carry no structured symbol).
#[derive(Default)]
pub struct NoResolver;

impl EntityResolver for NoResolver {
    fn resolve_vendor_ticker(
        &self,
        _provider: &ProviderId,
        _vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        Ok(None)
    }

    fn instrument(&self, _figi: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        Ok(None)
    }

    fn entity_by_lei(&self, _lei: &Lei) -> Result<Option<EntityNode>, CoreError> {
        Ok(None)
    }
}

/// Test wrapper over a real source: counts `parse` calls, and may replace the
/// descriptor (an `Enabled` copy of a blocked source, or another provider id). `parse`
/// always delegates to the real parser; `requests` builds one plain GET per endpoint of
/// the wrapper's descriptor, behind its status gate.
pub struct TestSource {
    inner: Box<dyn NewsSource>,
    descriptor: NewsSourceDescriptor,
    parses: AtomicUsize,
}

impl TestSource {
    /// Same descriptor as `inner`.
    pub fn wrap(inner: impl NewsSource + 'static) -> Self {
        let descriptor = *inner.descriptor();
        Self::with_descriptor(inner, descriptor)
    }

    /// A copy of `inner`'s descriptor with status `Enabled`.
    pub fn enabled(inner: impl NewsSource + 'static) -> Self {
        let mut descriptor = *inner.descriptor();
        descriptor.status = SourceStatus::Enabled;
        Self::with_descriptor(inner, descriptor)
    }

    /// Any descriptor over `inner`'s parser.
    pub fn with_descriptor(
        inner: impl NewsSource + 'static,
        descriptor: NewsSourceDescriptor,
    ) -> Self {
        Self {
            inner: Box::new(inner),
            descriptor,
            parses: AtomicUsize::new(0),
        }
    }

    pub fn parse_count(&self) -> usize {
        self.parses.load(Ordering::SeqCst)
    }
}

impl NewsSource for TestSource {
    fn descriptor(&self) -> &NewsSourceDescriptor {
        &self.descriptor
    }

    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError> {
        self.descriptor.plain_requests()
    }

    fn parse(
        &self,
        endpoint_index: usize,
        body: &[u8],
        ctx: &ParseContext,
    ) -> Result<Vec<RawCandidate>, NewsError> {
        self.parses.fetch_add(1, Ordering::SeqCst);
        self.inner.parse(endpoint_index, body, ctx)
    }
}

/// One full cycle: `fetch_poll` then `ingest_poll`.
pub async fn poll(
    src: &dyn NewsSource,
    gw: &HttpGateway,
    clock: &FixedClock,
    state: &mut NewsState,
) -> Result<(NewsFrame, NewsPollStats), NewsError> {
    let fetched = fetch_poll(src, gw, clock).await;
    ingest_poll(src, fetched, &NoResolver, state)
}

/// §4.7.5: every recorded request URL is one of the given descriptors' endpoints.
pub fn assert_only_endpoints(t: &ScriptedTransport, descriptors: &[&NewsSourceDescriptor]) {
    for req in t.requests() {
        let url = req.url.as_str();
        assert!(
            descriptors.iter().any(|d| d.endpoints.contains(&url)),
            "request outside the descriptor endpoints: {url}"
        );
    }
}

/// Items of a frame keyed by their headline.
pub fn by_headline(frame: &NewsFrame) -> HashMap<String, NewsItem> {
    frame
        .items
        .iter()
        .map(|i| (i.headline.clone(), i.clone()))
        .collect()
}

/// Count of one reject reason in a stats or counters map.
pub fn rejected(
    map: &std::collections::BTreeMap<sentinel_providers::news::ItemReject, u32>,
    r: sentinel_providers::news::ItemReject,
) -> u32 {
    map.get(&r).copied().unwrap_or(0)
}
