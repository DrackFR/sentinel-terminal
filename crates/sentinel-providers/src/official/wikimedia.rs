//! Wikimedia Pageviews (`ATTN`, `ALTD`; PersonalBB `sources/wikimedia.py`): daily human
//! (`agent=user`) Wikipedia article views, keyless,
//! `https://wikimedia.org/api/rest_v1/metrics/pageviews/per-article/{project}/all-access/user/{article}/daily/{start}/{end}`.
//!
//! The ticker → article mapping is always explicit (a caller's article, or the reviewed
//! curated tables below); an unmapped ticker is never guessed. Requests carry a
//! descriptive User-Agent without personal data (Wikimedia API policy).

use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num};

/// Provider id.
pub const WIKIMEDIA: &str = "wikimedia";
/// API root.
pub const WIKIMEDIA_API: &str = "https://wikimedia.org/api/rest_v1/metrics/pageviews/per-article";
/// Descriptive User-Agent (no personal data).
pub const WIKIMEDIA_UA: &str = "Sentinel/0.1 (personal research terminal)";
/// Projects served.
pub const PROJECTS: [&str; 2] = ["en.wikipedia", "pt.wikipedia"];

/// Reviewed ticker → English Wikipedia article.
pub const CURATED_EN: &[(&str, &str)] = &[
    ("PETR", "Petrobras"),
    ("VALE", "Vale_(company)"),
    ("ITUB", "Itaú_Unibanco"),
    ("BBDC", "Banco_Bradesco"),
    ("BBAS", "Banco_do_Brasil"),
    ("ABEV", "Ambev"),
    ("WEGE", "WEG_Industries"),
    ("B3SA", "B3_(stock_exchange)"),
    ("ELET", "Eletrobras"),
    ("SUZB", "Suzano_Papel_e_Celulose"),
    ("JBSS", "JBS_S.A."),
    ("EMBR", "Embraer"),
    ("RENT", "Localiza"),
    ("MGLU", "Magazine_Luiza"),
    ("RADL", "Raia_Drogasil"),
    ("VIVT", "Telefônica_Brasil"),
    ("SBSP", "Sabesp"),
    ("GGBR", "Gerdau"),
    ("CSNA", "Companhia_Siderúrgica_Nacional"),
    ("RDOR", "Rede_D'Or_São_Luiz"),
    ("NU", "Nubank"),
    ("ROXO34", "Nubank"),
    ("MELI", "Mercado_Libre"),
    ("MELI34", "Mercado_Libre"),
    ("AAPL", "Apple_Inc."),
    ("MSFT", "Microsoft"),
    ("NVDA", "Nvidia"),
    ("GOOGL", "Alphabet_Inc."),
    ("GOOG", "Alphabet_Inc."),
    ("AMZN", "Amazon_(company)"),
    ("META", "Meta_Platforms"),
    ("TSLA", "Tesla,_Inc."),
    ("BRK.B", "Berkshire_Hathaway"),
    ("BRK-B", "Berkshire_Hathaway"),
    ("JPM", "JPMorgan_Chase"),
    ("BAC", "Bank_of_America"),
    ("GS", "Goldman_Sachs"),
    ("V", "Visa_Inc."),
    ("MA", "Mastercard"),
    ("WMT", "Walmart"),
    ("JNJ", "Johnson_&_Johnson"),
    ("LLY", "Eli_Lilly_and_Company"),
    ("PFE", "Pfizer"),
    ("XOM", "ExxonMobil"),
    ("CVX", "Chevron_Corporation"),
    ("AVGO", "Broadcom"),
    ("AMD", "AMD"),
    ("INTC", "Intel"),
    ("TSM", "TSMC"),
    ("NFLX", "Netflix"),
    ("DIS", "The_Walt_Disney_Company"),
    ("BA", "Boeing"),
    ("KO", "The_Coca-Cola_Company"),
    ("PEP", "PepsiCo"),
    ("MCD", "McDonald's"),
    ("ORCL", "Oracle_Corporation"),
    ("CRM", "Salesforce"),
    ("PLTR", "Palantir_Technologies"),
    ("BTC", "Bitcoin"),
    ("ETH", "Ethereum"),
    ("SOL", "Solana_(blockchain_platform)"),
];

/// Reviewed ticker → Portuguese Wikipedia article.
pub const CURATED_PT: &[(&str, &str)] = &[
    ("PETR", "Petrobras"),
    ("VALE", "Vale_S.A."),
    ("ITUB", "Itaú_Unibanco"),
    ("BBDC", "Banco_Bradesco"),
    ("BBAS", "Banco_do_Brasil"),
    ("ABEV", "Ambev"),
    ("WEGE", "WEG"),
    ("B3SA", "B3_(bolsa_de_valores)"),
    ("ELET", "Eletrobras"),
    ("SUZB", "Suzano_S.A."),
    ("JBSS", "JBS"),
    ("EMBR", "Embraer"),
    ("RENT", "Localiza"),
    ("MGLU", "Magazine_Luiza"),
    ("RADL", "Raia_Drogasil"),
    ("SBSP", "Sabesp"),
    ("GGBR", "Gerdau"),
    ("CSNA", "Companhia_Siderúrgica_Nacional"),
    ("NU", "Nubank"),
    ("ROXO34", "Nubank"),
    ("MELI", "Mercado_Livre"),
    ("MELI34", "Mercado_Livre"),
    ("AAPL", "Apple"),
    ("MSFT", "Microsoft"),
    ("NVDA", "Nvidia"),
    ("TSLA", "Tesla,_Inc."),
    ("AMZN", "Amazon"),
    ("GOOGL", "Alphabet_Inc."),
    ("META", "Meta_Platforms"),
    ("BTC", "Bitcoin"),
    ("ETH", "Ethereum"),
];

/// The default ranking basket.
pub const DEFAULT_BASKET: [&str; 12] = [
    "PETR4", "VALE3", "ITUB4", "BBAS3", "WEGE3", "EMBR3", "NU", "AAPL", "NVDA", "MSFT", "TSLA",
    "BTC",
];

/// A ticker without venue suffixes (`PETR4.SA` → `PETR4`, `BTC-USD` → `BTC`).
#[must_use]
pub fn norm_ticker(ticker: &str) -> String {
    let s = ticker.trim().to_ascii_uppercase();
    for suf in [
        "-USD.CRYPTO",
        "-USDT.CRYPTO",
        ".CRYPTO",
        "-USD",
        ".US",
        ".YF",
        ".SA",
        ".BZ",
    ] {
        if let Some(stem) = s.strip_suffix(suf) {
            return stem.to_owned();
        }
    }
    s
}

/// The curated article of a ticker on `project`, or `None` (never guessed).
#[must_use]
pub fn curated_article(ticker: &str, project: &str) -> Option<&'static str> {
    let sym = norm_ticker(ticker);
    let b = sym.as_bytes();
    // B3 share classes (`PETR4`, `TAEE11`) map through their 4-letter stem.
    let stem = (b.len() >= 5
        && b.len() <= 6
        && b[..4].iter().all(u8::is_ascii_uppercase)
        && b[4..].iter().all(u8::is_ascii_digit))
    .then(|| sym[..4].to_owned());
    let table = if project == "pt.wikipedia" {
        CURATED_PT
    } else {
        CURATED_EN
    };
    let find = |k: &str| table.iter().find(|(t, _)| *t == k).map(|(_, a)| *a);
    find(&sym).or_else(|| stem.as_deref().and_then(find))
}

/// Percent-encodes a URL path segment (UTF-8 bytes; unreserved characters kept).
#[must_use]
pub fn encode_segment(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len() + 8);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// One day's views.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DayViews {
    pub date: Date,
    pub views: f64,
}

/// Parses a pageviews answer, ascending by date (one value per day).
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_pageviews(body: &[u8]) -> Result<Vec<DayViews>, ProviderError> {
    let d = doc(body, WIKIMEDIA)?;
    let items = d
        .get("items")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::parse(WIKIMEDIA, "no items"))?;
    let mut out: Vec<DayViews> = items
        .iter()
        .filter_map(|it| {
            let ts = it.get("timestamp").and_then(|v| v.as_str())?;
            let date = format!("{}-{}-{}", ts.get(..4)?, ts.get(4..6)?, ts.get(6..8)?)
                .parse::<Date>()
                .ok()?;
            let views = num(it.get("views")).filter(|v| *v >= 0.0)?;
            Some(DayViews { date, views })
        })
        .collect();
    out.sort_by_key(|p| p.date);
    out.dedup_by_key(|p| p.date);
    Ok(out)
}

/// The client.
#[derive(Debug, Clone)]
pub struct Wikimedia {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl Wikimedia {
    /// Client over `gateway`; `base` is [`WIKIMEDIA_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// Daily human views of `article` on `project` over `start..=end`.
    ///
    /// # Errors
    /// Gateway or parse errors (`NotFound`-like statuses come back as gateway errors).
    pub async fn daily(
        &self,
        project: &str,
        article: &str,
        start: Date,
        end: Date,
    ) -> Result<Vec<DayViews>, ProviderError> {
        if !PROJECTS.contains(&project) {
            return Err(ProviderError::Unsupported("wikimedia project".into()));
        }
        let art = article.trim().replace(' ', "_");
        let enc = encode_segment(&art);
        let stamp = |d: Date| format!("{:04}{:02}{:02}00", d.year(), d.month(), d.day());
        let url = format!(
            "{}/{project}/all-access/user/{enc}/daily/{}/{}",
            self.base,
            stamp(start),
            stamp(end)
        );
        let req = GatewayRequest::new(WIKIMEDIA, &url)?
            .with_user_agent(WIKIMEDIA_UA)?
            .with_idempotent(true);
        parse_pageviews(&self.gateway.get(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn views_parse_and_tickers_map_explicitly() {
        let p = parse_pageviews(
            br#"{"items":[{"timestamp":"2026120900","views":12},{"timestamp":"2026120800","views":10},{"timestamp":"bad","views":1}]}"#,
        )
        .unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].views, 10.0);
        assert_eq!(
            curated_article("PETR4.SA", "en.wikipedia"),
            Some("Petrobras")
        );
        assert_eq!(curated_article("VALE3", "pt.wikipedia"), Some("Vale_S.A."));
        assert_eq!(curated_article("AAPL", "en.wikipedia"), Some("Apple_Inc."));
        assert_eq!(curated_article("ZZZZ3", "en.wikipedia"), None);
        assert_eq!(norm_ticker("btc-usd"), "BTC");
    }
}
