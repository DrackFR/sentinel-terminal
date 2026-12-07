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

    /// Sets the limiter cost.
    #[must_use]
    pub fn with_cost(mut self, cost: u32) -> Self {
        self.cost = cost;
        self
    }

    /// `scheme://host[:port]/path` only: safe to log (never the query string).
    #[must_use]
    pub fn loggable_url(&self) -> String {
        let port = self.url.port().map_or(String::new(), |p| format!(":{p}"));
        format!(
            "{}://{}{}{}",
            self.url.scheme(),
            self.url.host_str().unwrap_or("?"),
            port,
            self.url.path()
        )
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
            let resp = builder
                .send()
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

/// What a [`ScriptedTransport`] saw.
#[derive(Debug, Clone)]
pub struct RecordedRequest {
    /// Resolved URL **including** any query credential (test inspection only).
    pub url: Url,
    /// Credential that was supplied.
    pub auth: Auth,
}

/// Deterministic in-memory transport: pops scripted responses in order and records
/// every request. Used by the offline contract tests (zero network).
#[derive(Debug, Default, Clone)]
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

impl HttpTransport for ScriptedTransport {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let recorded = RecordedRequest {
            url: req.resolved_url(),
            auth: req.auth.clone(),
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
