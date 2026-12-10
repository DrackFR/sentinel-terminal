//! ECB euro foreign exchange reference rates (PersonalBB parity batch T: the official
//! fixing contributor of `ALLQ` for FX pairs): the keyless daily file
//! `https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml` (units of currency per
//! euro, set around 14:10 CET and published around 16:00 CET). A rate is known from
//! 16:00 Frankfurt time of its date (Rule D3).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id.
pub const ECB: &str = "ecb";
/// The daily file.
pub const ECB_DAILY: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";

/// One day's reference rates (currency → units per EUR; EUR itself is 1).
#[derive(Debug, Clone, PartialEq)]
pub struct EcbRates {
    pub date: Date,
    pub rates: BTreeMap<String, f64>,
}

impl EcbRates {
    /// The ECB cross of `base`/`quote` (units of `quote` per `base`).
    #[must_use]
    pub fn cross(&self, base: &str, quote: &str) -> Option<f64> {
        let per_eur = |c: &str| {
            if c == "EUR" {
                Some(1.0)
            } else {
                self.rates.get(c).copied()
            }
        };
        let (b, q) = (per_eur(base)?, per_eur(quote)?);
        (b > 0.0).then(|| q / b).filter(|x| x.is_finite())
    }

    /// When the day's rates became public (16:00 Europe/Berlin).
    #[must_use]
    pub fn known_at(&self) -> Option<Timestamp> {
        let tz = jiff::tz::TimeZone::get("Europe/Berlin").ok()?;
        tz.to_ambiguous_timestamp(self.date.at(16, 0, 0, 0))
            .compatible()
            .ok()
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    for q in ['\'', '"'] {
        let key = format!("{name}={q}");
        if let Some(at) = tag.find(&key) {
            let rest = &tag[at + key.len()..];
            return rest.find(q).map(|end| &rest[..end]);
        }
    }
    None
}

/// Parses the daily file.
///
/// # Errors
/// [`ProviderError::Parse`] when no dated cube is present.
pub fn parse_ecb(body: &[u8]) -> Result<EcbRates, ProviderError> {
    let text = String::from_utf8_lossy(body);
    let mut date = None;
    let mut rates = BTreeMap::new();
    for tag in text.split('<').filter(|t| t.starts_with("Cube")) {
        if let Some(t) = attr(tag, "time") {
            date = t.parse::<Date>().ok();
        }
        if let (Some(c), Some(r)) = (attr(tag, "currency"), attr(tag, "rate")) {
            if let Ok(v) = r.parse::<f64>() {
                if v > 0.0 && c.len() == 3 {
                    rates.insert(c.to_owned(), v);
                }
            }
        }
    }
    let date = date.ok_or_else(|| ProviderError::parse(ECB, "no dated cube"))?;
    Ok(EcbRates { date, rates })
}

/// The client.
#[derive(Debug, Clone)]
pub struct EcbFx {
    gateway: Arc<HttpGateway>,
    url: String,
}

impl EcbFx {
    /// Client over `gateway`; `url` is [`ECB_DAILY`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, url: &str) -> Self {
        Self {
            gateway,
            url: url.to_owned(),
        }
    }

    /// The latest day's rates.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn daily(&self) -> Result<EcbRates, ProviderError> {
        let req = GatewayRequest::new(ECB, &self.url)?.with_idempotent(true);
        parse_ecb(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn daily_file_and_crosses() {
        let xml = br#"<gesmes:Envelope><Cube><Cube time='2026-12-09'><Cube currency='USD' rate='1.1000'/><Cube currency='BRL' rate='6.0500'/></Cube></Cube></gesmes:Envelope>"#;
        let r = parse_ecb(xml).unwrap();
        assert_eq!(r.date, Date::constant(2026, 12, 9));
        assert_eq!(r.cross("EUR", "USD"), Some(1.1));
        assert!((r.cross("USD", "BRL").unwrap() - 5.5).abs() < 1e-12);
        assert!(r.known_at().is_some());
        assert!(parse_ecb(b"<x/>").is_err());
    }
}
