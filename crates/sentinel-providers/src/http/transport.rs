//! Transport abstraction: the production `reqwest` (rustls + ring, native roots,
//! HTTP/2, gzip) client and a deterministic in-memory transport for offline tests.

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use reqwest::header::HeaderValue;
use reqwest::Url;

use super::secret::{SecretString, REDACTED};
use crate::error::{ProviderError, TransportKind};
use crate::official::clock::{system_clock, Clock};
use crate::rate_limit::MAX_RETRY_AFTER;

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
/// [`RequestBudget::charge`] before **every** transport dispatch, retries included,
/// and [`RequestBudget::refund`] when that attempt got no HTTP response (transport
/// failure before a response head), so a budget that implements `refund` counts
/// exactly one unit per response received (SPEC-0028 §4.2.8). An attempt refused by
/// the circuit breaker, the limiter guard or admission is never charged.
pub trait RequestBudget: Send + Sync {
    /// Charges one outbound attempt; `Err` blocks the dispatch.
    fn charge(&self) -> Result<(), ProviderError>;

    /// Returns the charge of an attempt that received no HTTP response. The default
    /// keeps the charge (budgets that bill every attempt on the wire).
    fn refund(&self) {}
}

/// One outbound request: a GET, or a POST when it carries a JSON body (SPEC-0025
/// CS-2). `url`, `query` and the body must contain no secrets; credentials go in `auth`.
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
    /// Pre-validated non-secret `User-Agent` override. Crate-private so it can only be
    /// set through [`GatewayRequest::with_user_agent`] / `HttpGateway::with_user_agent`
    /// (which validate it); read it with [`GatewayRequest::user_agent`].
    pub(crate) user_agent: Option<UserAgent>,
    /// Optional quota charged on every attempt.
    pub budget: Option<Arc<dyn RequestBudget>>,
    /// Whether the request may be retried and de-duplicated (SPEC-0028 §4.2.1 rule 2).
    /// Defaults to `true`. `HttpGateway::get` always treats a request as idempotent; a
    /// POST (SPEC-0025 CS-2) is non-idempotent unless the caller sets
    /// [`GatewayRequest::with_idempotent`]`(true)`.
    pub idempotent: bool,
    /// `Accept` media type, always a member of [`ACCEPT_ALLOWLIST`]. Crate-private so it
    /// can only be set through [`GatewayRequest::with_accept`]; read it with
    /// [`GatewayRequest::accept`] (SPEC-0033 PF-5(a)).
    pub(crate) accept: Option<&'static str>,
    /// JSON request body (SPEC-0025 CS-2). `Some` makes the request a POST. Crate-private
    /// so it can only be set through [`GatewayRequest::with_json_body`]. Never a secret,
    /// never logged, and printed by `Debug` as its length only.
    pub(crate) body: Option<Arc<[u8]>>,
    /// Whether the caller chose `idempotent` explicitly with
    /// [`GatewayRequest::with_idempotent`]. When it did not, adding a body lowers the
    /// default to `false` (SPEC-0028 §2: a POST is non-idempotent unless the caller
    /// set `with_idempotent(true)`).
    pub(crate) idempotent_explicit: bool,
}

/// The only `Accept` values a request may carry (SPEC-0033 PF-5(a)). BIS API v2
/// negotiates its format through `Accept` alone; SDMX-CSV 2.0.0 is the value SPEC-0033
/// sends and 1.0.0 is its listed fallback.
pub const ACCEPT_ALLOWLIST: &[&str] = &[
    "application/vnd.sdmx.data+csv;version=2.0.0",
    "application/vnd.sdmx.data+csv;version=1.0.0",
];

/// Maximum accepted `User-Agent` length.
pub const MAX_USER_AGENT_LEN: usize = 256;

/// Validates a non-auth `User-Agent` override (e.g. the SEC EDGAR contact header).
///
/// The **original** input is validated before anything is trimmed: it is rejected
/// when empty, longer than [`MAX_USER_AGENT_LEN`] bytes, or when it contains any
/// control character (including `\t`, `\r`, `\n`, DEL) or any non-ASCII byte (header
/// injection, Unicode whitespace). Only then are leading/trailing ASCII spaces
/// trimmed; an all-space value is rejected. The value is **not** a secret and is
/// logged as-is, so credentials must never be placed in it. Error messages never echo
/// the input.
pub fn validate_user_agent(ua: &str) -> Result<String, ProviderError> {
    user_agent_fault(ua).map_err(|reason| ProviderError::InvalidConfig(reason.to_owned()))
}

/// The rule behind [`validate_user_agent`], with a static, input-free reason on refusal.
/// One source of truth: the SEC contact check reuses it so a UI can show the exact reason.
pub(crate) fn user_agent_fault(ua: &str) -> Result<String, &'static str> {
    if ua.is_empty() {
        return Err("user agent is empty");
    }
    if ua.len() > MAX_USER_AGENT_LEN {
        return Err("user agent is longer than 256 bytes");
    }
    if let Some(bad) = ua.bytes().find(|b| !(0x20..=0x7e).contains(b)) {
        return Err(if bad.is_ascii() {
            "user agent contains a control character"
        } else {
            "user agent contains a non-ASCII byte"
        });
    }
    let trimmed = ua.trim_matches(' ');
    if trimmed.is_empty() {
        return Err("user agent is blank");
    }
    Ok(trimmed.to_owned())
}

/// A `User-Agent` value that passed [`validate_user_agent`]. Only this crate can build
/// one, so the override cannot bypass validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UserAgent {
    text: String,
    header: HeaderValue,
}

impl UserAgent {
    pub(crate) fn parse(ua: &str) -> Result<Self, ProviderError> {
        let text = validate_user_agent(ua)?;
        let header = HeaderValue::from_str(&text)
            .map_err(|_| ProviderError::InvalidConfig("user agent is not a valid header".into()))?;
        Ok(Self { text, header })
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.text
    }

    fn header(&self) -> &HeaderValue {
        &self.header
    }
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
    /// New request with cost 1, no credential and `idempotent = true`.
    ///
    /// An unparsable URL yields the fixed [`ProviderError::invalid_url`] error, which
    /// never chains the parser error (it may echo the URL, SPEC-0028 §4.1).
    pub fn new(provider: &'static str, url: &str) -> Result<Self, ProviderError> {
        let url = Url::parse(url).map_err(|_| ProviderError::invalid_url())?;
        Ok(Self {
            provider,
            url,
            query: Vec::new(),
            auth: Auth::None,
            cost: 1,
            user_agent: None,
            budget: None,
            idempotent: true,
            accept: None,
            body: None,
            idempotent_explicit: false,
        })
    }

    /// Marks the request as idempotent (retried, de-duplicated) or not. The choice is
    /// explicit, so a later [`GatewayRequest::with_json_body`] keeps it.
    #[must_use]
    pub fn with_idempotent(mut self, idempotent: bool) -> Self {
        self.idempotent = idempotent;
        self.idempotent_explicit = true;
        self
    }

    /// Attaches a JSON body, which makes the request a POST sent with
    /// `content-type: application/json` (SPEC-0025 CS-2, sent by `HttpGateway::post`).
    ///
    /// The body must contain **no secret**: credentials go in `auth`. It is never
    /// logged, and `Debug` prints its length only.
    ///
    /// A POST is non-idempotent (never retried, never de-duplicated) unless the caller
    /// sets [`GatewayRequest::with_idempotent`]`(true)`, before or after this call.
    #[must_use]
    pub fn with_json_body(mut self, body: Vec<u8>) -> Self {
        self.body = Some(Arc::from(body));
        if !self.idempotent_explicit {
            self.idempotent = false;
        }
        self
    }

    /// `"POST"` when the request carries a body, `"GET"` otherwise.
    pub(crate) fn method(&self) -> &'static str {
        if self.body.is_some() {
            "POST"
        } else {
            "GET"
        }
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

    /// Per-request `User-Agent` override, validated by [`validate_user_agent`].
    ///
    /// This (and `HttpGateway::with_user_agent`) is the only way to set the override:
    /// the field is crate-private, so validation cannot be bypassed.
    ///
    /// ```compile_fail
    /// use sentinel_providers::http::GatewayRequest;
    /// let mut req = GatewayRequest::new("sec", "https://example.invalid/x").unwrap();
    /// req.user_agent = None; // error: field `user_agent` is private
    /// ```
    pub fn with_user_agent(mut self, user_agent: &str) -> Result<Self, ProviderError> {
        self.user_agent = Some(UserAgent::parse(user_agent)?);
        Ok(self)
    }

    /// Sets the `Accept` header. Only members of [`ACCEPT_ALLOWLIST`] are accepted;
    /// any other value is [`ProviderError::InvalidConfig`] (SPEC-0033 PF-5(a)).
    ///
    /// ```compile_fail
    /// use sentinel_providers::http::GatewayRequest;
    /// let mut req = GatewayRequest::new("bis", "https://example.invalid/x").unwrap();
    /// req.accept = Some("text/html"); // error: field `accept` is private
    /// ```
    pub fn with_accept(mut self, media_type: &'static str) -> Result<Self, ProviderError> {
        if !ACCEPT_ALLOWLIST.contains(&media_type) {
            return Err(ProviderError::InvalidConfig(
                "accept media type is not in ACCEPT_ALLOWLIST".into(),
            ));
        }
        self.accept = Some(media_type);
        Ok(self)
    }

    /// The `Accept` media type, if one was set with [`GatewayRequest::with_accept`].
    #[must_use]
    pub fn accept(&self) -> Option<&'static str> {
        self.accept
    }

    /// The validated `User-Agent` override, if any.
    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.user_agent.as_ref().map(UserAgent::as_str)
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

    /// The JSON body of a POST (never a secret; fake transports route on it).
    #[must_use]
    pub fn json_body(&self) -> Option<&[u8]> {
        self.body.as_deref()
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
        let mut d = f.debug_struct("GatewayRequest");
        d.field("provider", &self.provider)
            .field("url", &self.loggable_url())
            .field("auth", &self.auth)
            .field("cost", &self.cost)
            .field("idempotent", &self.idempotent)
            .field("accept", &self.accept);
        if let Some(body) = &self.body {
            // The length only, never the bytes (SPEC-0025 CS-2).
            d.field("body_len", &body.len());
        }
        d.finish_non_exhaustive()
    }
}

/// Buffered response.
#[derive(Debug, Clone)]
pub struct RawResponse {
    /// HTTP status.
    pub status: u16,
    /// Parsed `Retry-After` delay (delta-seconds or HTTP-date, see [`parse_retry_after`]).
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

/// Status line and headers of a response, known before its body is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResponseHead {
    /// HTTP status.
    pub status: u16,
    /// Parsed `Retry-After` delay, if any.
    pub retry_after: Option<Duration>,
}

/// Callback receiving the [`ResponseHead`] as soon as it arrives.
pub type HeadObserver<'a> = &'a (dyn Fn(&ResponseHead) + Send + Sync);

/// One network round trip.
pub trait HttpTransport: Send + Sync {
    /// Executes the request (no rate limiting, retries or logging here).
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>>;

    /// Like [`HttpTransport::execute`], but reports the [`ResponseHead`] to `on_head`
    /// as soon as the status and headers arrive, **before** the body is read, so a
    /// failed body can never hide an HTTP 429 from the limiter. The default reports it
    /// after `execute` (correct for buffered transports); streaming transports
    /// override it.
    fn execute_observed<'a>(
        &'a self,
        req: &'a GatewayRequest,
        on_head: HeadObserver<'a>,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let call = self.execute(req);
        Box::pin(async move {
            let resp = call.await?;
            on_head(&ResponseHead {
                status: resp.status,
                retry_after: resp.retry_after,
            });
            Ok(resp)
        })
    }

    /// Like [`HttpTransport::execute_observed`], also returning any `Set-Cookie` response
    /// headers (used by anonymous cookie/crumb sessions such as Yahoo Finance).
    fn execute_with_headers<'a>(
        &'a self,
        req: &'a GatewayRequest,
        on_head: HeadObserver<'a>,
    ) -> BoxFuture<'a, Result<(RawResponse, Vec<String>), ProviderError>> {
        let call = self.execute_observed(req, on_head);
        Box::pin(async move { Ok((call.await?, Vec::new())) })
    }
}

/// Parses a `Retry-After` value (RFC 9110 section 10.2.3) into a delay measured from `now`.
///
/// * `delay-seconds` (`1*DIGIT`): that many seconds.
/// * `HTTP-date` in all three RFC 9110 section 5.6.7 forms: IMF-fixdate
///   (`Sun, 06 Nov 1994 08:49:37 GMT`), obsolete RFC 850 (`Sunday, 06-Nov-94 08:49:37
///   GMT`, two-digit years resolved with the 50-year rule) and asctime
///   (`Sun Nov  6 08:49:37 1994`). A date in the past yields `Duration::ZERO`.
///
/// Results are bounded by [`MAX_RETRY_AFTER`]; anything else yields `None`.
#[must_use]
pub fn parse_retry_after(value: &str, now: Timestamp) -> Option<Duration> {
    let v = value.trim_matches(|c| c == ' ' || c == '\t');
    if v.is_empty() {
        return None;
    }
    if v.bytes().all(|b| b.is_ascii_digit()) {
        let secs = v.parse::<u64>().unwrap_or(u64::MAX);
        return Some(Duration::from_secs(secs).min(MAX_RETRY_AFTER));
    }
    let at = parse_http_date(v, now)?;
    let delta = at.duration_since(now);
    if delta.is_negative() {
        return Some(Duration::ZERO);
    }
    Duration::try_from(delta)
        .ok()
        .map(|d| d.min(MAX_RETRY_AFTER))
}

fn parse_http_date(v: &str, now: Timestamp) -> Option<Timestamp> {
    use jiff::fmt::strtime;
    let utc = jiff::tz::Offset::UTC;
    if let Ok(tm) = strtime::parse("%a, %d %b %Y %H:%M:%S GMT", v) {
        return utc.to_timestamp(tm.to_datetime().ok()?).ok();
    }
    if let Ok(tm) = strtime::parse("%a %b %e %H:%M:%S %Y", v) {
        return utc.to_timestamp(tm.to_datetime().ok()?).ok();
    }
    // Obsolete RFC 850: two-digit year. RFC 9110: a year that appears to be more than
    // 50 years in the future is the most recent past year with the same last two digits.
    let mut tm = strtime::parse("%A, %d-%b-%y %H:%M:%S GMT", v).ok()?;
    let yy = tm.year()?.rem_euclid(100);
    let this_year = utc.to_datetime(now).year();
    let mut year = this_year - this_year.rem_euclid(100) + yy;
    if year > this_year + 50 {
        year -= 100;
    }
    tm.set_year(Some(year)).ok()?;
    utc.to_timestamp(tm.to_datetime().ok()?).ok()
}

/// Production transport: one shared `reqwest::Client` (HTTP/2, gzip, rustls).
#[derive(Debug, Clone)]
pub struct ReqwestTransport {
    client: reqwest::Client,
    /// Wall clock used to turn an HTTP-date `Retry-After` into a delay.
    clock: Arc<dyn Clock>,
}

/// Shared client configuration of the production transport.
fn client_builder(timeout: Duration) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .use_rustls_tls()
        // S5: a redirect would re-send the request (and, via `Referer`, the
        // credential-bearing URL) to another origin, bypassing the limiter.
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        // Sections 4.2 / 4.5: reqwest 0.12.28 retries HTTP/2 protocol NACKs
        // (REFUSED_STREAM, graceful GOAWAY) by default, re-sending the request on the
        // wire without a limiter permit or a budget charge. Every retry must go through
        // the gateway, so client-internal retries are disabled.
        .retry(reqwest::retry::never())
        .gzip(true)
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10))
        .user_agent(concat!("sentinel-providers/", env!("CARGO_PKG_VERSION")))
}

impl ReqwestTransport {
    /// Builds the shared client.
    pub fn new(timeout: Duration) -> Result<Self, ProviderError> {
        Self::from_builder(client_builder(timeout))
    }

    fn from_builder(builder: reqwest::ClientBuilder) -> Result<Self, ProviderError> {
        let client = builder
            .build()
            .map_err(|e| ProviderError::InvalidConfig(e.without_url().to_string()))?;
        Ok(Self {
            client,
            clock: system_clock(),
        })
    }

    /// Replaces the wall clock used to compute HTTP-date `Retry-After` delays.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }
}

fn ignore_head(_: &ResponseHead) {}

impl HttpTransport for ReqwestTransport {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        self.execute_observed(req, &ignore_head)
    }

    fn execute_observed<'a>(
        &'a self,
        req: &'a GatewayRequest,
        on_head: HeadObserver<'a>,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let call = self.execute_with_headers(req, on_head);
        Box::pin(async move { call.await.map(|(resp, _)| resp) })
    }

    fn execute_with_headers<'a>(
        &'a self,
        req: &'a GatewayRequest,
        on_head: HeadObserver<'a>,
    ) -> BoxFuture<'a, Result<(RawResponse, Vec<String>), ProviderError>> {
        Box::pin(async move {
            let mut builder = match &req.body {
                // SPEC-0025 CS-2: a body makes the request a JSON POST.
                Some(body) => self
                    .client
                    .post(req.resolved_url())
                    .header(
                        reqwest::header::CONTENT_TYPE,
                        HeaderValue::from_static("application/json"),
                    )
                    .body(body.to_vec()),
                None => self.client.get(req.resolved_url()),
            };
            if let Some(ua) = &req.user_agent {
                builder = builder.header(reqwest::header::USER_AGENT, ua.header().clone());
            }
            if let Some(accept) = req.accept {
                let hv = HeaderValue::from_str(accept).map_err(|_| {
                    ProviderError::InvalidConfig("accept media type is not a valid header".into())
                })?;
                builder = builder.header(reqwest::header::ACCEPT, hv);
            }
            match &req.auth {
                Auth::Bearer(secret) => {
                    builder = builder.bearer_auth(secret.expose());
                }
                Auth::Header { name, value } => {
                    let mut hv =
                        reqwest::header::HeaderValue::from_str(value.expose()).map_err(|_| {
                            ProviderError::Transport("invalid credential header".into())
                        })?;
                    hv.set_sensitive(true);
                    builder = builder.header(*name, hv);
                }
                Auth::Query { .. } | Auth::None => {}
            }
            let resp = NoDiagnostics(Box::pin(builder.send()))
                .await
                .map_err(classify_send_error)?;
            let set_cookies: Vec<String> = resp
                .headers()
                .get_all(reqwest::header::SET_COOKIE)
                .iter()
                .filter_map(|v| v.to_str().ok().map(str::to_owned))
                .collect();
            let head = ResponseHead {
                status: resp.status().as_u16(),
                retry_after: resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| parse_retry_after(s, self.clock.now())),
            };
            // Report status + headers BEFORE reading the body: a truncated or failed
            // 429 body can never skip the limiter block.
            on_head(&head);
            let body = NoDiagnostics(Box::pin(resp.bytes()))
                .await
                .map_err(|e| {
                    let kind = if e.is_timeout() {
                        TransportKind::Timeout
                    } else {
                        TransportKind::BodyRead
                    };
                    ProviderError::transport(kind, e.without_url())
                })?
                .to_vec();
            Ok((
                RawResponse {
                    status: head.status,
                    retry_after: head.retry_after,
                    body,
                },
                set_cookies,
            ))
        })
    }
}

/// Whether a TLS (rustls) error appears anywhere in the source chain, including inside
/// `std::io::Error` wrappers (whose `source()` skips the wrapped error).
fn is_tls_error(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur = Some(err);
    while let Some(e) = cur {
        if e.downcast_ref::<rustls::Error>().is_some() {
            return true;
        }
        if let Some(inner) = e
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
        {
            if is_tls_error(inner) {
                return true;
            }
        }
        cur = e.source();
    }
    false
}

/// Maps a `send()` failure to a classified, URL-free [`ProviderError`] (SPEC-0028 §4.1).
fn classify_send_error(e: reqwest::Error) -> ProviderError {
    if e.is_builder() {
        // Unsupported scheme or malformed URL: fixed text, never chained.
        return ProviderError::invalid_url();
    }
    let kind = if is_tls_error(&e) {
        TransportKind::Tls
    } else if e.is_timeout() {
        TransportKind::Timeout
    } else if e.is_connect() {
        TransportKind::Connect
    } else if e.is_body() || e.is_decode() {
        TransportKind::BodyRead
    } else {
        TransportKind::Reset
    };
    ProviderError::transport(kind, e.without_url())
}

/// Polls the wrapped future with `tracing` disabled, so client-side transport
/// diagnostics (which may embed the credential-bearing URL) are never emitted from
/// our task. Residual: hyper/h2 connection tasks run on their own; composition roots
/// should also apply [`TRANSPORT_LOG_DIRECTIVES`].
struct NoDiagnostics<F>(Pin<Box<F>>);

impl<F: Future> Future for NoDiagnostics<F> {
    type Output = F::Output;

    fn poll(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<F::Output> {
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
    /// `Accept` media type carried by the request, if any (SPEC-0033 PF-5(a)).
    pub accept: Option<&'static str>,
    /// Virtual/real time at which the request was dispatched.
    pub at: tokio::time::Instant,
    /// HTTP method: `"GET"`, or `"POST"` when the request carried a body (SPEC-0025 CS-2).
    pub method: &'static str,
    /// The exact body bytes of a POST; `None` for a GET. `Debug` prints the length only.
    pub body: Option<Arc<[u8]>>,
}

impl fmt::Debug for RecordedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordedRequest")
            .field("method", &self.method)
            .field("url", &loggable(&self.url))
            .field("auth", &self.auth)
            .field("body_len", &self.body.as_ref().map(|b| b.len()))
            .finish_non_exhaustive()
    }
}

/// One scripted step: an optional virtual delay, optional `Set-Cookie` headers, and the outcome.
type Step = (Duration, Vec<String>, Result<RawResponse, ProviderError>);

/// Deterministic in-memory transport: pops scripted responses in order and records
/// every request. Used by the offline contract tests (zero network).
#[derive(Default, Clone)]
pub struct ScriptedTransport {
    script: Arc<Mutex<VecDeque<Step>>>,
    seen: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl ScriptedTransport {
    /// Empty script.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn push_step(
        &self,
        delay: Duration,
        cookies: Vec<String>,
        outcome: Result<RawResponse, ProviderError>,
    ) {
        self.script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back((delay, cookies, outcome));
    }

    /// Queues a response.
    pub fn push(&self, resp: RawResponse) {
        self.push_step(Duration::ZERO, Vec::new(), Ok(resp));
    }

    /// Queues a response with `Set-Cookie` headers.
    pub fn push_with_cookies(&self, resp: RawResponse, cookies: Vec<String>) {
        self.push_step(Duration::ZERO, cookies, Ok(resp));
    }

    /// Queues a response delivered after `delay` (virtual time under a paused clock).
    pub fn push_after(&self, delay: Duration, resp: RawResponse) {
        self.push_step(delay, Vec::new(), Ok(resp));
    }

    /// Queues an **unclassified** transport failure (never retried, never counted by
    /// the breaker).
    pub fn push_error(&self, message: &str) {
        self.push_step(
            Duration::ZERO,
            Vec::new(),
            Err(ProviderError::Transport(message.to_owned())),
        );
    }

    /// Queues a classified transport failure (SPEC-0028 §4.1).
    pub fn push_transport_error(&self, kind: TransportKind) {
        self.push_step(
            Duration::ZERO,
            Vec::new(),
            Err(ProviderError::transport(kind, "scripted failure")),
        );
    }

    /// Queues a classified transport failure raised after `delay`.
    pub fn push_transport_error_after(&self, delay: Duration, kind: TransportKind) {
        self.push_step(
            delay,
            Vec::new(),
            Err(ProviderError::transport(kind, "scripted failure")),
        );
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
        let call = self.execute_with_headers(req, &ignore_head);
        Box::pin(async move { call.await.map(|(resp, _)| resp) })
    }

    fn execute_with_headers<'a>(
        &'a self,
        req: &'a GatewayRequest,
        on_head: HeadObserver<'a>,
    ) -> BoxFuture<'a, Result<(RawResponse, Vec<String>), ProviderError>> {
        let recorded = RecordedRequest {
            url: req.resolved_url(),
            auth: req.auth.clone(),
            user_agent: req.user_agent().map(str::to_owned),
            accept: req.accept(),
            at: tokio::time::Instant::now(),
            method: req.method(),
            body: req.body.clone(),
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
                Some((delay, cookies, outcome)) => {
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    let resp = outcome?;
                    on_head(&ResponseHead {
                        status: resp.status,
                        retry_after: resp.retry_after,
                    });
                    Ok((resp, cookies))
                }
                None => Err(ProviderError::Transport(
                    "scripted transport exhausted".into(),
                )),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::http::HttpGateway;
    use crate::rate_limit::RateLimiter;

    fn rejected(ua: &str) -> bool {
        matches!(
            validate_user_agent(ua),
            Err(ProviderError::InvalidConfig(_))
        )
    }

    #[test]
    fn user_agent_rejects_an_empty_value() {
        assert!(rejected(""));
    }

    #[test]
    fn user_agent_rejects_a_leading_tab_before_trimming() {
        assert!(rejected("\tSentinel ops@example.org"));
    }

    #[test]
    fn user_agent_rejects_a_trailing_crlf_before_trimming() {
        assert!(rejected("Sentinel ops@example.org\r\n"));
        assert!(rejected("Sentinel\r\nX-Evil: 1"));
        assert!(rejected("Sentinel ops@example.org\n"));
    }

    #[test]
    fn user_agent_rejects_leading_non_ascii_whitespace() {
        assert!(rejected("\u{a0}Sentinel ops@example.org"), "NO-BREAK SPACE");
        assert!(rejected("\u{2003}Sentinel ops@example.org"), "EM SPACE");
        assert!(rejected("Sentinel caf\u{e9}"));
    }

    #[test]
    fn user_agent_rejects_257_bytes_even_if_trimming_would_shorten_it() {
        let padded = format!(" {}", "a".repeat(256));
        assert_eq!(padded.len(), 257);
        assert!(rejected(&padded));
        assert!(rejected(&"a".repeat(257)));
        assert!(!rejected(&"a".repeat(256)), "exactly 256 bytes is allowed");
    }

    #[test]
    fn user_agent_rejects_other_control_bytes_and_blank_values() {
        for bad in ["Sentinel\u{0}", "Sentinel\u{7f}", "\u{1b}[31m", "   "] {
            assert!(rejected(bad), "{bad:?}");
        }
    }

    #[test]
    fn user_agent_trims_only_ascii_spaces_after_validation() {
        assert_eq!(
            validate_user_agent("  Sentinel ops@example.org  ").unwrap(),
            "Sentinel ops@example.org"
        );
        let req = GatewayRequest::new("sec", "https://example.invalid/x")
            .unwrap()
            .with_user_agent(" Sentinel ops@example.org")
            .unwrap();
        assert_eq!(req.user_agent(), Some("Sentinel ops@example.org"));
        assert!(GatewayRequest::new("sec", "https://example.invalid/x")
            .unwrap()
            .with_user_agent("\tSentinel")
            .is_err());
    }

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn retry_after_accepts_delay_seconds() {
        let now = at("2026-12-07T12:00:00Z");
        assert_eq!(
            parse_retry_after("120", now),
            Some(Duration::from_secs(120))
        );
        assert_eq!(parse_retry_after(" 0 ", now), Some(Duration::ZERO));
        assert_eq!(
            parse_retry_after("99999999999999999999999", now),
            Some(MAX_RETRY_AFTER),
            "absurd values saturate instead of overflowing"
        );
        for bad in ["", "-5", "1.5", "soon", "12 s"] {
            assert_eq!(parse_retry_after(bad, now), None, "{bad:?}");
        }
    }

    #[test]
    fn retry_after_accepts_every_http_date_form_against_the_clock() {
        let now = at("2026-12-07T12:00:00Z"); // a Monday
        let two_min = Some(Duration::from_secs(120));
        // IMF-fixdate.
        assert_eq!(
            parse_retry_after("Mon, 07 Dec 2026 12:02:00 GMT", now),
            two_min
        );
        // Obsolete RFC 850 (two-digit year).
        assert_eq!(
            parse_retry_after("Monday, 07-Dec-26 12:02:00 GMT", now),
            two_min
        );
        // asctime (space-padded day).
        assert_eq!(parse_retry_after("Mon Dec  7 12:02:00 2026", now), two_min);
        // In the past: no wait beyond the limiter's own backoff.
        assert_eq!(
            parse_retry_after("Mon, 07 Dec 2026 11:00:00 GMT", now),
            Some(Duration::ZERO)
        );
        assert_eq!(
            parse_retry_after("Sunday, 06-Nov-94 08:49:37 GMT", now),
            Some(Duration::ZERO),
            "94 is 1994, not 2094 (50-year rule)"
        );
        // Wrong weekday or zone: not an HTTP-date.
        assert_eq!(
            parse_retry_after("Tue, 07 Dec 2026 12:02:00 GMT", now),
            None
        );
        assert_eq!(
            parse_retry_after("Mon, 07 Dec 2026 12:02:00 +0000", now),
            None
        );
    }

    #[derive(Default)]
    struct CountingBudget(AtomicU32);

    impl RequestBudget for CountingBudget {
        fn charge(&self) -> Result<(), ProviderError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    /// h2c loopback server: on every connection the first stream is refused with
    /// `REFUSED_STREAM`, later streams get `200`. Counts every stream (wire request).
    async fn refusing_h2_server() -> (std::net::SocketAddr, Arc<AtomicU32>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let streams = Arc::new(AtomicU32::new(0));
        let seen = Arc::clone(&streams);
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let seen = Arc::clone(&seen);
                tokio::spawn(async move {
                    let Ok(mut conn) = h2::server::handshake(sock).await else {
                        return;
                    };
                    let mut on_this_connection = 0u32;
                    while let Some(Ok((_req, mut respond))) = conn.accept().await {
                        seen.fetch_add(1, Ordering::SeqCst);
                        if on_this_connection == 0 {
                            respond.send_reset(h2::Reason::REFUSED_STREAM);
                        } else {
                            let _ = respond.send_response(http::Response::new(()), true);
                        }
                        on_this_connection += 1;
                    }
                });
            }
        });
        (addr, streams)
    }

    #[tokio::test]
    async fn refused_stream_is_never_retried_inside_the_client() {
        let (addr, streams) = refusing_h2_server().await;
        let url = format!("http://{addr}/obs");

        // Control: reqwest's default policy silently re-sends a refused stream, i.e.
        // two wire requests for one call (the reviewer's probe).
        let default_client = reqwest::Client::builder()
            .http2_prior_knowledge()
            .build()
            .unwrap();
        assert_eq!(default_client.get(&url).send().await.unwrap().status(), 200);
        assert_eq!(
            streams.swap(0, Ordering::SeqCst),
            2,
            "control must reproduce the hidden retry"
        );

        // Production configuration (h2c only to avoid test certificates).
        let transport = ReqwestTransport::from_builder(
            client_builder(Duration::from_secs(5)).http2_prior_knowledge(),
        )
        .unwrap();
        let budget = Arc::new(CountingBudget::default());
        let gw = HttpGateway::with_transport(
            Arc::new(transport),
            RateLimiter::token_bucket(10, 10.0).unwrap(),
        )
        .with_retry_policy(crate::http::RetryPolicy {
            max_retries_throttled: 0,
            max_retries_transient: 0,
            ..crate::http::RetryPolicy::default()
        });
        let req = GatewayRequest::new("loopback", &url)
            .unwrap()
            .with_budget(Arc::clone(&budget) as Arc<dyn RequestBudget>);

        // One gateway call, one budget charge, exactly one wire request.
        let err = gw.get(&req).await.unwrap_err();
        assert!(matches!(err, ProviderError::Transport(_)), "{err:?}");
        assert_eq!(err.transport_kind(), Some(TransportKind::Reset), "{err:?}");
        assert_eq!(budget.0.load(Ordering::SeqCst), 1);
        assert_eq!(streams.load(Ordering::SeqCst), 1, "no hidden client retry");

        // Re-issuing goes through the gateway again: second charge, second wire request.
        assert_eq!(gw.get(&req).await.unwrap().status, 200);
        assert_eq!(budget.0.load(Ordering::SeqCst), 2);
        assert_eq!(
            streams.load(Ordering::SeqCst),
            2,
            "one wire request per budget charge"
        );
    }

    /// HTTP/1.1 loopback server: reads one request per connection (head, then a
    /// `content-length` body), answers `200 ok`, and returns the raw bytes it read.
    async fn echo_server(
        connections: usize,
    ) -> (String, tokio::task::JoinHandle<Vec<(String, Vec<u8>)>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let mut seen = Vec::new();
            for _ in 0..connections {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let head_end = loop {
                    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    let n = sock.read(&mut buf).await.unwrap();
                    assert!(n > 0, "connection closed before the head ended");
                    raw.extend_from_slice(&buf[..n]);
                };
                let head = String::from_utf8(raw[..head_end].to_vec()).unwrap();
                let len = head
                    .lines()
                    .find_map(|l| {
                        let (name, value) = l.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                while raw.len() < head_end + len {
                    let n = sock.read(&mut buf).await.unwrap();
                    assert!(n > 0, "connection closed before the body ended");
                    raw.extend_from_slice(&buf[..n]);
                }
                sock.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                )
                .await
                .unwrap();
                let _ = sock.shutdown().await;
                seen.push((head, raw[head_end..head_end + len].to_vec()));
            }
            seen
        });
        (base, handle)
    }

    fn header<'h>(head: &'h str, name: &str) -> Option<&'h str> {
        head.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }

    #[tokio::test]
    async fn reqwest_sends_a_json_post_only_when_the_request_has_a_body() {
        let (base, server) = echo_server(2).await;
        let transport = ReqwestTransport::new(Duration::from_secs(5)).unwrap();
        let body = br#"{"seriesid":["CUUR0000SA0"],"startyear":"2024"}"#;
        let post = GatewayRequest::new("loopback", &format!("{base}/v1/timeseries/data/"))
            .unwrap()
            .with_json_body(body.to_vec());
        let get = GatewayRequest::new("loopback", &format!("{base}/v1/x")).unwrap();
        assert_eq!(transport.execute(&post).await.unwrap().body, b"ok");
        assert_eq!(transport.execute(&get).await.unwrap().body, b"ok");
        let seen = server.await.unwrap();

        let (head, wire_body) = &seen[0];
        assert!(
            head.starts_with("POST /v1/timeseries/data/ HTTP/1.1\r\n"),
            "{head}"
        );
        assert_eq!(
            header(head, "content-type"),
            Some("application/json"),
            "{head}"
        );
        assert_eq!(wire_body.as_slice(), &body[..], "the exact body bytes");

        let (head, wire_body) = &seen[1];
        assert!(head.starts_with("GET /v1/x HTTP/1.1\r\n"), "{head}");
        assert_eq!(header(head, "content-type"), None, "{head}");
        assert!(wire_body.is_empty());
    }
}
