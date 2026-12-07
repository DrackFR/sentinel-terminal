//! Resilient HTTP gateway: shared HTTP/2 client, mandatory rate-limit permit,
//! redacted auth injection and latency telemetry (SPEC-0004 section 4.2).

mod gateway;
mod secret;
mod transport;

pub use gateway::HttpGateway;
pub use secret::{SecretString, REDACTED};
pub use transport::{
    Auth, BoxFuture, GatewayRequest, HttpTransport, RawResponse, RecordedRequest,
    ReqwestTransport, ScriptedTransport,
};
