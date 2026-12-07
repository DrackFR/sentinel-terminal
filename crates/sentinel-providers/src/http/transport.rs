//! Transport abstraction: the production `reqwest` (rustls + ring, native roots,
//! HTTP/2, gzip) client and a deterministic in-memory transport for offline tests.

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::Url;

use super::secret::{SecretString, REDACTED};
use crate::error::ProviderError;

/// Boxed `Send` future (object-safe async).
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Credential injection mode. Values are [`SecretString`]s and never logged.
#[derive(Clone, Default)]
pub enum Auth {
    /// No credential.
    #[default]
    None,
    /// `Authorization: Bearer <secret>`.
    Bearer(SecretString),
    /// A named header carrying the secret.
    Header {
        /// Header name.
        name: &'static str,
        /// Header value.
        value: SecretString,
    },
    /// A query parameter carrying the secret (e.g. FRED `api_key`).
    Query {
        /// Parameter name.
        name: &'static str,
        /// Parameter value.
        value: SecretString,
    },
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            _ => f.write_str(REDACTED),
        }
    }
}

/// Per-request quota hook (e.g. Brapi's monthly allowance). The gateway calls
/// [`RequestBudget::charge`] before **every** transport dispatch, retries included.
pub trait RequestBudget: Send + Sync {
    /// Charges one outbound attempt; `Err` blocks the dispatch.
    fn charge(&self) -> Result<(), ProviderError>;
}

/// One outbound GET. `url` and `query` must contain no secrets; credentials go in `auth`.
#[derive(Clone)]
pub struct GatewayRequest {
    /// Provider id (log field).
    pub provider: &'static str,
    /// Endpoint URL without query string.
    pub url: Url,
    /// Non-secret query parameters.
    pub query: Vec<(String, String)>,
    /// Credential, injected only inside the transport.
    pub auth: Auth,
    /// Rate-limiter cost of this call.
    pub cost: u32,
    /// Validated non-secret `User-Agent` override (see [`validate_user_agent`]).
    pub user_agent: Option<String>,
    /// Optional quota charged on every attempt.
    pub budget: Option<Arc<dyn RequestBudget>>,
}

/// Maximum accepted `User-Agent` length.
pub const MAX_USER_AGENT_LEN: usize = 256;

/// Validates a non-auth `User-Agent` override (e.g. the SEC EDGAR contact header).
///
/// Rejects empty/blank values, anything longer than [`MAX_USER_AGENT_LEN`] and any
/// control or non-printable-ASCII character (header injection). The value is **not**
/// a secret and is logged as-is, so credentials must never be placed in it.
pub fn validate_user_agent(ua: &str) -> Result<String, ProviderError> {
    let trimmed = ua.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::InvalidConfig("user agent is empty".into()));
    }
    if trimmed.len() > MAX_USER_AGENT_LEN {
        return Err(ProviderError::InvalidConfig(format!(
            "user agent longer than {MAX_USER_AGENT_LEN} bytes"
        )));
    }
    if !trimmed.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err(ProviderError::InvalidConfig(
            "user agent must be printable ASCII without control characters".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// `scheme://host[:port]/path`, never the query string.
fn loggable(url: &Url) -> String {
    let port = url.port().map_or(String::new(), |p| format!(":{p}"));
    format!(
        "{}://{}{}{}",
        url.scheme(),
        url.host_str().unwrap_or("?"),
        port,
        url.path()
    )
}

impl GatewayRequest {
    /// New request with cost 1 and no credential.
    pub fn new(provider: &'static str, url: &str) -> Result<Self, ProviderError> {
        let url = Url::parse(url)
            .map_err(|e| ProviderError::Unsupported(format!("invalid url: {e}")))?;
        Ok(Self {
            provider,
            url,
            query: Vec::new(),
            auth: Auth::None,
            cost: 1,
            user_agent: None,
            budget: None,
        })
    }

    /// Adds a non-secret query parameter.
    #[must_use]
    pub fn with_query(mut self, key: &str, value: impl Into<String>) -> Self {
        self.query.push((key.to_owned(), value.into()));
        self
    }

    /// Sets the credential.
    #[must_use]
    pub fn with_auth(mut self, auth: Auth) -> Self {
        self.auth = auth;
        self
    }

    /// Attaches a quota charged before every attempt (retries included).
    #[must_use]
    pub fn with_budget(mut self, budget: Arc<dyn RequestBudget>) -> Self {
        self.budget = Some(budget);
        self
    }

    /// Sets the limiter cost.
    #[must_use]
    pub fn with_cost(mut self, cost: u32) -> Self {
        self.cost = cost;
        self
    }

    /// `scheme://host[:port]/path` only: safe to log (never the query string).
    #[must_use]
    pub fn loggable_url(&self) -> String {
        loggable(&self.url)
    }

    /// Host only (used in errors).
    #[must_use]
    pub fn host(&self) -> String {
        self.url.host_str().unwrap_or("?").to_owned()
    }

    /// Final URL including the query (and a query credential). **Contains secrets
    /// when `auth` is [`Auth::Query`]: transport use only, never log it.**
    #[must_use]
    pub fn resolved_url(&self) -> Url {
        let mut url = self.url.clone();
        if !self.query.is_empty() || matches!(self.auth, Auth::Query { .. }) {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in &self.query {
                pairs.append_pair(k, v);
            }
            if let Auth::Query { name, value } = &self.auth {
                pairs.append_pair(name, value.expose());
            }
        }
        url
    }
}

impl fmt::Debug for GatewayRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayRequest")
            .field("provider", &self.provider)
            .field("url", &self.loggable_url())
            .field("auth", &self.auth)
            .field("cost", &self.cost)
            .finish_non_exhaustive()
    }
}

/// Buffered response.
#[derive(Debug, Clone)]
pub struct RawResponse {
    /// HTTP status.
    pub status: u16,
    /// Parsed `Retry-After` (seconds form), if present.
    pub retry_after: Option<Duration>,
    /// Decompressed body.
    pub body: Vec<u8>,
}

impl RawResponse {
    /// Convenience constructor for a `200` response.
    #[must_use]
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            retry_after: None,
            body: body.into(),
        }
    }
}

/// One network round trip.
pub trait HttpTransport: Send + Sync {
    /// Executes the request (no rate limiting, retries or logging here).
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>>;
}

/// Production transport: one shared `reqwest::Client` (HTTP/2, gzip, rustls).
#[derive(Debug, Clone)]
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    /// Builds the shared client.
    pub fn new(timeout: Duration) -> Result<Self, ProviderError> {
        let client = reqwest::Client::builder()
            .use_rustls_tls()
            // S5: a redirect would re-send the request (and, via `Referer`, the
            // credential-bearing URL) to another origin, bypassing the limiter.
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .gzip(true)
            .timeout(timeout)
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("sentinel-providers/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| ProviderError::Transport(e.without_url().to_string()))?;
        Ok(Self { client })
    }
}

impl HttpTransport for ReqwestTransport {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        Box::pin(async move {
            let mut builder = self.client.get(req.resolved_url());
            if let Some(ua) = &req.user_agent {
                builder = builder.header(reqwest::header::USER_AGENT, ua.as_str());
            }
            match &req.auth {
                Auth::Bearer(secret) => {
                    builder = builder.bearer_auth(secret.expose());
                }
                Auth::Header { name, value } => {
                    let mut hv = reqwest::header::HeaderValue::from_str(value.expose())
                        .map_err(|_| ProviderError::Transport("invalid credential header".into()))?;
                    hv.set_sensitive(true);
                    builder = builder.header(*name, hv);
                }
                Auth::Query { .. } | Auth::None => {}
            }
            let resp = NoDiagnostics(Box::pin(builder.send()))
                .await
                .map_err(|e| ProviderError::Transport(e.without_url().to_string()))?;
            let status = resp.status().as_u16();
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(Duration::from_secs);
            let body = resp
                .bytes()
                .await
                .map_err(|e| ProviderError::Transport(e.without_url().to_string()))?
                .to_vec();
            Ok(RawResponse {
                status,
                retry_after,
                body,
            })
        })
    }
}

/// Polls the wrapped future with `tracing` disabled, so client-side transport
/// diagnostics (which may embed the credential-bearing URL) are never emitted from
/// our task. Residual: hyper/h2 connection tasks run on their own; composition roots
/// should also apply [`TRANSPORT_LOG_DIRECTIVES`].
struct NoDiagnostics<F>(Pin<Box<F>>);

impl<F: Future> Future for NoDiagnostics<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<F::Output> {
        let none = tracing::Dispatch::none();
        tracing::dispatcher::with_default(&none, || self.0.as_mut().poll(cx))
    }
}

/// `tracing` filter directives that silence third-party transport crates whose
/// trace output can include request targets (Rule S5). Apply in the composition root.
pub const TRANSPORT_LOG_DIRECTIVES: &str =
    "h2=off,hyper=off,hyper_util=off,reqwest=off,rustls=off,tokio_rustls=off";

/// What a [`ScriptedTransport`] saw.
#[derive(Clone)]
pub struct RecordedRequest {
    /// Resolved URL **including** any query credential (test inspection only).
    /// Never printed by `Debug`.
    pub url: Url,
    /// Credential that was supplied.
    pub auth: Auth,
    /// `User-Agent` override carried by the request, if any.
    pub user_agent: Option<String>,
    /// Virtual/real time at which the request was dispatched.
    pub at: tokio::time::Instant,
}

impl fmt::Debug for RecordedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordedRequest")
            .field("url", &loggable(&self.url))
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

/// Deterministic in-memory transport: pops scripted responses in order and records
/// every request. Used by the offline contract tests (zero network).
#[derive(Default, Clone)]
pub struct ScriptedTransport {
    script: Arc<Mutex<VecDeque<Result<RawResponse, String>>>>,
    seen: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl ScriptedTransport {
    /// Empty script.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues a response.
    pub fn push(&self, resp: RawResponse) {
        self.script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(Ok(resp));
    }

    /// Queues a transport failure.
    pub fn push_error(&self, message: &str) {
        self.script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(Err(message.to_owned()));
    }

    /// Requests received so far.
    #[must_use]
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl fmt::Debug for ScriptedTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        f.debug_struct("ScriptedTransport")
            .field("requests", &*seen)
            .finish_non_exhaustive()
    }
}

impl HttpTransport for ScriptedTransport {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let recorded = RecordedRequest {
            url: req.resolved_url(),
            auth: req.auth.clone(),
            user_agent: req.user_agent.clone(),
            at: tokio::time::Instant::now(),
        };
        let next = {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(recorded);
            self.script
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
        };
        Box::pin(async move {
            match next {
                Some(Ok(resp)) => Ok(resp),
                Some(Err(msg)) => Err(ProviderError::Transport(msg)),
                None => Err(ProviderError::Transport("scripted transport exhausted".into())),
            }
        })
    }
}
