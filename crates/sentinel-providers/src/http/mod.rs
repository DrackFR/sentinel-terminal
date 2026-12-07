//! Resilient HTTP gateway: shared HTTP/2 client, mandatory rate-limit permit,
//! redacted auth injection and latency telemetry (SPEC-0004 section 4.2).

mod gateway;
mod secret;
mod transport;

pub use gateway::HttpGateway;
pub use secret::{SecretString, REDACTED};
pub use transport::{
    parse_retry_after, validate_user_agent, Auth, BoxFuture, GatewayRequest, HeadObserver,
    HttpTransport, RawResponse, RecordedRequest, RequestBudget, ReqwestTransport, ResponseHead,
    ScriptedTransport, MAX_USER_AGENT_LEN, TRANSPORT_LOG_DIRECTIVES,
};
