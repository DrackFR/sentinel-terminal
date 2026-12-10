//! BrasilAPI's CNPJ lookup (`CNPJ`, PersonalBB parity batch M): one company of the
//! Receita Federal open CNPJ registry (`/api/cnpj/v1/{cnpj}`), served keyless by the
//! public BrasilAPI mirror. The connector only moves bytes; the host maps the fields and
//! drops partner tax numbers.

use std::sync::Arc;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// API root.
pub const BRASILAPI: &str = "https://brasilapi.com.br/api";
/// Provider id used in errors and provenance.
pub const BRASILAPI_ID: &str = "brasilapi";

/// The CNPJ client.
#[derive(Debug, Clone)]
pub struct BrasilApi {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl BrasilApi {
    /// A client over `gateway` rooted at `base` ([`BRASILAPI`]).
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// The registry record of a 14-digit CNPJ.
    ///
    /// # Errors
    /// [`ProviderError::Unsupported`] for a malformed CNPJ, else the gateway's error
    /// (`Status { 404 }` when the registry has no such CNPJ).
    pub async fn cnpj(&self, cnpj: &str) -> Result<Vec<u8>, ProviderError> {
        if cnpj.len() != 14 || !cnpj.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ProviderError::Unsupported(
                "cnpj must have 14 digits".to_owned(),
            ));
        }
        let url = format!("{}/cnpj/v1/{cnpj}", self.base);
        let req = GatewayRequest::new(BRASILAPI_ID, &url)?;
        Ok(self.gateway.get(&req).await?.body)
    }
}
