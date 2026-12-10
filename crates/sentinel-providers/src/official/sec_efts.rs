//! SEC EDGAR full-text search (`MNA`; PersonalBB `mna.py`):
//! `https://efts.sec.gov/LATEST/search-index?q=&forms=&dateRange=custom&startdt=&enddt=&from=`,
//! keyless but requiring the user's declared SEC User-Agent (passed per call, never
//! logged). One hit per matching document; hits are merged into filings by accession.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, iso_date, num, text};

/// Provider id.
pub const SEC_EFTS: &str = "sec_efts";
/// Search URL.
pub const EFTS_URL: &str = "https://efts.sec.gov/LATEST/search-index";
/// Hits per page.
pub const EFTS_PAGE: usize = 100;

/// One entity of a filing (`NAME (TICKER) (CIK 0000000000)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    pub name: String,
    pub tickers: Vec<String>,
    pub cik: Option<u64>,
}

/// One filing (hits merged by accession number).
#[derive(Debug, Clone, PartialEq)]
pub struct Filing {
    pub adsh: String,
    pub form: String,
    /// The form without `/A`.
    pub root: String,
    pub filed: Option<Date>,
    pub entities: Vec<Entity>,
    pub items: Vec<String>,
    /// `file name → file type`.
    pub docs: BTreeMap<String, String>,
    pub tags: Vec<String>,
}

/// `SOUNDTHINKING, INC.  (SSTI)  (CIK 0001351636)` → entity.
#[must_use]
pub fn parse_display_name(s: &str) -> Entity {
    let s = s.trim();
    let Some(open) = s.rfind("(CIK ") else {
        return Entity {
            name: s.to_owned(),
            tickers: Vec::new(),
            cik: None,
        };
    };
    let cik = s[open + 5..]
        .trim_end_matches(')')
        .trim()
        .parse::<u64>()
        .ok();
    let mut head = s[..open].trim_end();
    let mut tickers = Vec::new();
    if head.ends_with(')') {
        if let Some(o) = head.rfind('(') {
            let inner = &head[o + 1..head.len() - 1];
            if inner
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b",.- ".contains(&b))
            {
                tickers = inner
                    .split(',')
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect();
                head = head[..o].trim_end();
            }
        }
    }
    Entity {
        name: head.to_owned(),
        tickers,
        cik,
    }
}

/// The form without its `/A` suffix, upper-cased.
#[must_use]
pub fn root_form(form: &str) -> String {
    let f = form.trim().to_ascii_uppercase();
    f.strip_suffix("/A").map_or(f.clone(), str::to_owned)
}

/// Parses one page into `filings` (merged by accession), returning `(hits on the page, total)`.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_hits(
    body: &[u8],
    tag: &str,
    filings: &mut BTreeMap<String, Filing>,
) -> Result<(usize, Option<f64>), ProviderError> {
    let d = doc(body, SEC_EFTS)?;
    let hits = d
        .get("hits")
        .ok_or_else(|| ProviderError::parse(SEC_EFTS, "no hits"))?;
    let total = num(hits.get("total").and_then(|t| t.get("value")));
    let list = hits
        .get("hits")
        .and_then(|h| h.as_array())
        .ok_or_else(|| ProviderError::parse(SEC_EFTS, "no hit list"))?;
    for h in list.iter() {
        let Some(s) = h.get("_source") else { continue };
        let id = text(h.get("_id")).unwrap_or_default();
        let Some(adsh) = text(s.get("adsh")).or_else(|| {
            id.split(':')
                .next()
                .map(str::to_owned)
                .filter(|a| !a.is_empty())
        }) else {
            continue;
        };
        let fname = id.split_once(':').map(|(_, f)| f.to_owned());
        let strings = |k: &str| -> Vec<String> {
            s.get(k)
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut ents: Vec<Entity> = strings("display_names")
            .iter()
            .map(|n| parse_display_name(n))
            .collect();
        if ents.is_empty() {
            ents = strings("ciks")
                .iter()
                .filter_map(|c| c.parse::<u64>().ok())
                .map(|c| Entity {
                    name: String::new(),
                    tickers: Vec::new(),
                    cik: Some(c),
                })
                .collect();
        }
        let form = text(s.get("form"))
            .or_else(|| strings("root_forms").into_iter().next())
            .unwrap_or_default();
        let root = root_form(
            &strings("root_forms")
                .into_iter()
                .next()
                .unwrap_or_else(|| form.clone()),
        );
        let f = filings.entry(adsh.clone()).or_insert_with(|| Filing {
            adsh: adsh.clone(),
            form: form.clone(),
            root,
            filed: iso_date(s.get("file_date")),
            entities: Vec::new(),
            items: Vec::new(),
            docs: BTreeMap::new(),
            tags: Vec::new(),
        });
        if ents.len() > f.entities.len() {
            f.entities = ents;
        }
        for it in strings("items") {
            if !f.items.contains(&it) {
                f.items.push(it);
            }
        }
        if !f.tags.iter().any(|t| t == tag) {
            f.tags.push(tag.to_owned());
        }
        if let Some(n) = fname {
            f.docs
                .insert(n, text(s.get("file_type")).unwrap_or_default());
        }
    }
    Ok((list.len(), total))
}

/// The client.
#[derive(Debug, Clone)]
pub struct SecEfts {
    gateway: Arc<HttpGateway>,
    url: String,
}

impl SecEfts {
    /// Client over `gateway`; `url` is [`EFTS_URL`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, url: &str) -> Self {
        Self {
            gateway,
            url: url.to_owned(),
        }
    }

    /// Runs one query over `start..=end` (up to `max_pages` pages) into `filings`.
    ///
    /// # Errors
    /// Gateway or parse errors, or `InvalidConfig` for a rejected User-Agent.
    #[allow(clippy::too_many_arguments)]
    pub async fn search(
        &self,
        user_agent: &str,
        tag: &str,
        q: &str,
        forms: &str,
        start: Date,
        end: Date,
        max_pages: usize,
        filings: &mut BTreeMap<String, Filing>,
    ) -> Result<(), ProviderError> {
        for page in 0..max_pages {
            let mut req = GatewayRequest::new(SEC_EFTS, &self.url)?
                .with_user_agent(user_agent)?
                .with_query("dateRange", "custom")
                .with_query("startdt", start.to_string())
                .with_query("enddt", end.to_string())
                .with_query("forms", forms)
                .with_idempotent(true);
            if !q.is_empty() {
                req = req.with_query("q", q);
            }
            if page > 0 {
                req = req.with_query("from", (page * EFTS_PAGE).to_string());
            }
            let (n, total) = parse_hits(&self.gateway.get(&req).await?.body, tag, filings)?;
            if n < EFTS_PAGE || total.is_some_and(|t| ((page + 1) * EFTS_PAGE) as f64 >= t) {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn display_names_and_hits() {
        let e = parse_display_name("SOUNDTHINKING, INC.  (SSTI)  (CIK 0001351636)");
        assert_eq!(e.name, "SOUNDTHINKING, INC.");
        assert_eq!(e.tickers, ["SSTI"]);
        assert_eq!(e.cik, Some(1_351_636));
        assert_eq!(
            parse_display_name("Acme Holdings (CIK 12)").tickers.len(),
            0
        );
        let mut f = BTreeMap::new();
        let (n, t) = parse_hits(
            br#"{"hits":{"total":{"value":2},"hits":[
            {"_id":"0001-26-000001:d1.htm","_source":{"adsh":"0001-26-000001","form":"8-K","root_forms":["8-K"],"file_date":"2026-12-01","items":["1.01"],"display_names":["A INC (AAA) (CIK 0000000001)"],"file_type":"8-K"}},
            {"_id":"0001-26-000001:ex991.htm","_source":{"adsh":"0001-26-000001","form":"8-K","root_forms":["8-K"],"file_date":"2026-12-01","items":["1.01","9.01"],"display_names":["A INC (AAA) (CIK 0000000001)"],"file_type":"EX-99.1"}}]}}"#,
            "merger",
            &mut f,
        )
        .unwrap();
        assert_eq!((n, t), (2, Some(2.0)));
        let one = &f["0001-26-000001"];
        assert_eq!(one.docs.len(), 2);
        assert_eq!(one.items, ["1.01", "9.01"]);
        assert_eq!(root_form("SC 14D9/A"), "SC 14D9");
    }
}
