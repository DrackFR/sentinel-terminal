//! Crypto Fear & Greed Index (`FG`; the PersonalBB `DEFI` tile): alternative.me's free,
//! keyless API `https://api.alternative.me/fng/?limit=N`. One value 0–100 per UTC day,
//! stamped at 00:00 UTC of that day (its publication instant, Rule D3).

use std::sync::Arc;

use jiff::Timestamp;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};

/// Provider id.
pub const ALTERNATIVE_ME: &str = "alternative_me";
/// API URL.
pub const FNG_API: &str = "https://api.alternative.me/fng/";
/// Most days asked.
pub const MAX_FNG_DAYS: u32 = 2_000;

/// One daily reading.
#[derive(Debug, Clone, PartialEq)]
pub struct FngPoint {
    pub at: Timestamp,
    pub value: f64,
    pub label: Option<String>,
}

/// The classification alternative.me uses for a value.
#[must_use]
pub fn classify(value: f64) -> &'static str {
    match value {
        v if v < 25.0 => "Extreme Fear",
        v if v < 47.0 => "Fear",
        v if v <= 54.0 => "Neutral",
        v if v <= 75.0 => "Greed",
        _ => "Extreme Greed",
    }
}

/// Parses the answer, ascending by time.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_fng(body: &[u8]) -> Result<Vec<FngPoint>, ProviderError> {
    let d = doc(body, ALTERNATIVE_ME)?;
    let list = d
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(ALTERNATIVE_ME, "no data"))?;
    let mut out: Vec<FngPoint> = list
        .iter()
        .filter_map(|p| {
            let value = num(p.get("value")).filter(|v| (0.0..=100.0).contains(v))?;
            Some(FngPoint {
                at: Timestamp::from_second(num(p.get("timestamp"))? as i64).ok()?,
                value,
                label: text(p.get("value_classification")),
            })
        })
        .collect();
    out.sort_by_key(|p| p.at);
    out.dedup_by_key(|p| p.at);
    Ok(out)
}

/// The client.
#[derive(Debug, Clone)]
pub struct FearGreed {
    gateway: Arc<HttpGateway>,
    url: String,
}

impl FearGreed {
    /// Client over `gateway`; `url` is [`FNG_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, url: &str) -> Self {
        Self {
            gateway,
            url: url.to_owned(),
        }
    }

    /// The last `days` readings.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn history(&self, days: u32) -> Result<Vec<FngPoint>, ProviderError> {
        let req = GatewayRequest::new(ALTERNATIVE_ME, &self.url)?
            .with_query("limit", days.clamp(1, MAX_FNG_DAYS).to_string())
            .with_idempotent(true);
        parse_fng(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn readings_parse_ascending() {
        let p = parse_fng(
            br#"{"data":[{"value":"5","value_classification":"Extreme Fear","timestamp":"1796860800"},
            {"value":"60","timestamp":"1796774400"},{"value":"900","timestamp":"1"}]}"#,
        )
        .unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].value, 60.0);
        assert_eq!(classify(60.0), "Greed");
        assert_eq!(classify(5.0), "Extreme Fear");
    }
}
