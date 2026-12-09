//! Offline test helpers (SPEC-0033 §6, §7): every gateway is built over a
//! `ScriptedTransport`, every clock is a `FixedClock`, fixtures are synthetic.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityNode, EntityResolver, Figi, InstrumentNode, Lei,
    MacroObservation, ProviderId, ProviderOutput, ProviderRequest, SeriesId, VendorTickerMapping,
};

use super::address::{GlobalAddress, GlobalSeriesResolver};
use super::model::{KnownAtBasis, SeriesCapture};
use super::source::{MacroIntlProvider, MacroIntlSource};
use crate::http::{Auth, HttpGateway, RawResponse, ScriptedTransport};
use crate::official::clock::{Clock, FixedClock};
use crate::rate_limit::RateLimiter;

/// Default capture instant of the contract tests (§4.4.5 V3/V10).
pub(crate) const CAPTURED_AT: &str = "2026-12-07T23:31:16Z";

/// Parses an RFC 3339 instant.
pub(crate) fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

/// A fixed clock at `s`.
pub(crate) fn clock_at(s: &str) -> Arc<dyn Clock> {
    Arc::new(FixedClock(ts(s)))
}

/// `src/macro_intl/`.
pub(crate) fn module_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/macro_intl")
}

/// Bytes of one synthetic fixture.
pub(crate) fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(module_dir().join("fixtures").join(name)).unwrap()
}

/// Text of one synthetic fixture.
pub(crate) fn fixture_text(name: &str) -> String {
    String::from_utf8(fixture(name)).unwrap()
}

/// A limiter that never delays a test.
pub(crate) fn open_limiter() -> RateLimiter {
    RateLimiter::token_bucket(10_000, 10_000.0).unwrap()
}

/// A scripted transport and a gateway over it.
pub(crate) fn scripted() -> (Arc<ScriptedTransport>, HttpGateway) {
    scripted_with(open_limiter())
}

/// A scripted transport and a gateway over it, sharing `limiter`.
pub(crate) fn scripted_with(limiter: RateLimiter) -> (Arc<ScriptedTransport>, HttpGateway) {
    let transport = Arc::new(ScriptedTransport::new());
    let gateway = HttpGateway::with_transport(transport.clone(), limiter);
    (transport, gateway)
}

/// A `200` response with a fixture body.
pub(crate) fn ok_fixture(name: &str) -> RawResponse {
    RawResponse::ok(fixture(name))
}

/// An empty-bodied response with `status`.
pub(crate) fn status(code: u16) -> RawResponse {
    RawResponse {
        status: code,
        retry_after: None,
        body: Vec::new(),
    }
}

/// A `200` response whose body exceeds 32 MiB.
pub(crate) fn oversized() -> RawResponse {
    RawResponse::ok(vec![b' '; super::source::MAX_BODY_BYTES + 1024 * 1024])
}

/// Canonical id.
pub(crate) fn sid(s: &str) -> SeriesId {
    SeriesId::new(s).unwrap()
}

/// The built-in resolver.
pub(crate) fn resolver() -> Arc<GlobalSeriesResolver> {
    Arc::new(GlobalSeriesResolver::with_builtin())
}

/// Parses user input with the built-in resolver.
pub(crate) fn addr(input: &str) -> GlobalAddress {
    GlobalSeriesResolver::with_builtin().parse(input).unwrap()
}

/// Every request was keyless, and at least one was made (scripted path used).
pub(crate) fn assert_requests_clean(transport: &ScriptedTransport) {
    let seen = transport.requests();
    assert!(!seen.is_empty(), "the scripted transport saw no request");
    for r in &seen {
        assert!(matches!(r.auth, Auth::None), "request carried a credential");
    }
}

/// Invariants every contract-test capture must hold (§5, §7):
/// `observations.capacity() <= rows_in`; stamp basis → `known_at >= upper_bound`,
/// otherwise `known_at == captured_at`; no `known_at` at midnight UTC of a date-only
/// stamp; vintage ids at most 128 bytes.
pub(crate) fn assert_capture_invariants(cap: &SeriesCapture) {
    let rows_in = usize::try_from(cap.diagnostics.rows_in).unwrap();
    assert!(
        cap.observations.capacity() <= rows_in,
        "capacity {} > rows_in {rows_in}",
        cap.observations.capacity()
    );
    assert_eq!(
        cap.diagnostics.emitted as usize,
        cap.observations.len(),
        "emitted counter"
    );
    let date_only_midnight = cap.stamp.as_ref().and_then(|s| {
        (s.raw.len() == 10)
            .then(|| s.raw.parse::<jiff::civil::Date>().ok())
            .flatten()
            .map(|d| {
                jiff::tz::Offset::UTC
                    .to_timestamp(d.at(0, 0, 0, 0))
                    .unwrap()
            })
    });
    for o in &cap.observations {
        match o.basis {
            KnownAtBasis::Capture => assert_eq!(o.obs.known_at, cap.captured_at),
            _ => {
                let stamp = cap.stamp.as_ref().expect("stamp basis without stamp");
                assert!(o.obs.known_at >= stamp.upper_bound);
                assert!(o.obs.known_at <= cap.captured_at);
            }
        }
        assert_ne!(
            Some(o.obs.known_at),
            date_only_midnight,
            "midnight UTC (D3)"
        );
        assert!(o.obs.vintage_id.as_str().len() <= 128);
        assert_eq!(o.obs.series_id, cap.address.series_id);
    }
    let dates: Vec<_> = cap
        .observations
        .iter()
        .map(|o| o.obs.observation_date)
        .collect();
    assert!(dates.windows(2).all(|w| w[0] < w[1]), "ascending dates");
}

/// Entity resolver that knows nothing (macro series need none).
pub(crate) struct NoopResolver;

impl EntityResolver for NoopResolver {
    fn resolve_vendor_ticker(
        &self,
        _: &ProviderId,
        _: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        Ok(None)
    }

    fn instrument(&self, _: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        Ok(None)
    }

    fn entity_by_lei(&self, _: &Lei) -> Result<Option<EntityNode>, CoreError> {
        Ok(None)
    }
}

/// A `MacroPit` request for `id` at `as_of` with the full window.
pub(crate) fn pit_request(id: &str, as_of: Timestamp) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MacroPit(sid(id)),
        as_of_date: as_of,
        start: None,
        end: None,
    }
}

/// Runs the three `DataProvider` steps.
pub(crate) async fn run_provider<S: MacroIntlSource>(
    provider: &MacroIntlProvider<S>,
    req: &ProviderRequest,
) -> Result<Vec<MacroObservation>, CoreError> {
    let query = provider.transform_query(req)?;
    let raw = provider.extract_raw(&query).await?;
    match provider.transform_data(raw, &NoopResolver)? {
        ProviderOutput::MacroObservations(rows) => Ok(rows),
        other => panic!("unexpected output {other:?}"),
    }
}

/// The message of an unsupported request must carry the §4.0 prefix.
pub(crate) fn assert_unsupported(err: &CoreError) {
    match err {
        CoreError::Provider(s) => assert!(
            s.starts_with("unsupported request: macro_intl: "),
            "unexpected message {s}"
        ),
        other => panic!("expected CoreError::Provider, got {other:?}"),
    }
}

#[derive(Clone, Default)]
struct LogBuf(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogBuf {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs `fut` on a current-thread runtime under a scoped TRACE subscriber and returns
/// its output with every log line emitted meanwhile.
pub(crate) fn with_captured_logs<F: Future>(fut: F) -> (F::Output, String) {
    let buf = LogBuf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let out = tracing::subscriber::with_default(subscriber, || {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(fut)
    });
    let text =
        String::from_utf8_lossy(&buf.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned();
    (out, text)
}

/// No log line contains a recorded query string or a query parameter name (§7).
pub(crate) fn assert_logs_clean(logs: &str, transport: &ScriptedTransport) {
    assert!(!logs.is_empty(), "the test subscriber captured nothing");
    for r in transport.requests() {
        if let Some(q) = r.url.query() {
            assert!(!logs.contains(q), "query string leaked into logs");
        }
    }
    for needle in [
        "format=",
        "per_page=",
        "observations=",
        "metadata=",
        "startPeriod=",
        "endPeriod=",
        "TIME_PERIOD]=",
    ] {
        assert!(!logs.contains(needle), "{needle} leaked into logs");
    }
}
