//! brapi v2 company data (PersonalBB parity batch M): the keyed JSON endpoints behind
//! `COMP`, `FDMT`, `SEGM`, `OWNN`, `INS` and `FHLD` (`/api/v2/stocks/{quote,statistics,
//! financial-data,profile,insider-transactions,ownership-network}`, `/api/v2/revenue-sources`,
//! `/api/v2/funds/holders`, `/api/quote/list`).
//!
//! The connector only moves bytes: it sends the BYOK token as `Authorization: Bearer`
//! (never in the URL, never logged) through the provider's registry gateway (manifest
//! limiter and breaker) and returns the body; the host maps the documented fields.

use std::sync::Arc;

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};

/// API root of brapi.
pub const BRAPI_API: &str = "https://brapi.dev/api";
const PROVIDER: &str = "brapi";

/// A brapi v2 JSON client.
#[derive(Clone)]
pub struct BrapiV2 {
    gateway: Arc<HttpGateway>,
    token: SecretString,
    base: String,
}

impl std::fmt::Debug for BrapiV2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrapiV2")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl BrapiV2 {
    /// A client over `gateway` with the user's token, rooted at `base` ([`BRAPI_API`]).
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, token: SecretString, base: &str) -> Self {
        Self {
            gateway,
            token,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// `GET {base}/{path}?{query}` with the bearer token; the body of a 2xx answer.
    ///
    /// # Errors
    /// The gateway's [`ProviderError`] (status, rate limit, transport).
    pub async fn get(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Vec<u8>, ProviderError> {
        let url = format!("{}/{}", self.base, path.trim_start_matches('/'));
        let mut req =
            GatewayRequest::new(PROVIDER, &url)?.with_auth(Auth::Bearer(self.token.clone()));
        for (k, v) in query {
            req = req.with_query(k, v.clone());
        }
        Ok(self.gateway.get(&req).await?.body)
    }
}
