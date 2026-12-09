//! Resilient HTTP gateway: shared HTTP/2 client, mandatory rate-limit permit,
//! redacted auth injection and latency telemetry (SPEC-0004 section 4.2), plus the
//! SPEC-0028 §4.2 resilience layers: retry policy, circuit breaker, single-flight,
//! download admission and secret-aware redaction.

pub mod admission;
pub mod breaker;
mod gateway;
pub mod redact;
pub mod retry;
mod secret;
mod single_flight;
mod transport;

pub use crate::error::TransportKind;
pub use admission::{Admission, ADMISSION_GLOBAL, ADMISSION_PER_HOST, ADMISSION_WAIT};
pub use breaker::{
    BreakerSnapshot, BreakerState, CircuitBreaker, BREAKER_COOLDOWN, BREAKER_THRESHOLD,
};
pub use gateway::HttpGateway;
pub use redact::{redact_text, redact_url};
pub use retry::{RequestOptions, RetryPolicy, DEFAULT_MAX_RETRIES};
pub use secret::{SecretString, REDACTED};
pub(crate) use transport::user_agent_fault;
pub use transport::{
    parse_retry_after, validate_user_agent, Auth, BoxFuture, GatewayRequest, HeadObserver,
    HttpTransport, RawResponse, RecordedRequest, RequestBudget, ReqwestTransport, ResponseHead,
    ScriptedTransport, ACCEPT_ALLOWLIST, MAX_USER_AGENT_LEN, TRANSPORT_LOG_DIRECTIVES,
};
