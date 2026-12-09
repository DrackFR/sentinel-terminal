//! SEC EDGAR connector (SPEC-0010 §4.3): Submissions JSON, CompanyFacts XBRL JSON and
//! Form 8-K Exhibit 99.1 earnings releases.
//!
//! # Fair-access compliance
//!
//! * Every request carries a validated descriptive `User-Agent`
//!   (`"<AppName> <ContactEmail>"`, see [`validate_sec_user_agent`]); construction
//!   fails with [`ProviderError::InvalidConfig`] otherwise.
//! * The connector owns its [`HttpGateway`], built from the bundled manifest's GCRA
//!   profile (10 requests / second, burst 1), so callers cannot bypass the cap.
//!   `data.sec.gov` and `www.sec.gov` share the one limiter, as SEC's policy is per
//!   client.
//!
//! # Point-in-time (Rule D3)
//!
//! For Submissions and Form 8-K exhibits, `known_at` is the later of a valid acceptance
//! and 06:00 `America/New_York` on the EDGAR-assigned `filingDate` (SPEC-0010 A2).
//! The floor accounts for filings deferred to the next EDGAR business day.
//! `acceptanceDateTime` accepts strict `YYYY-MM-DDTHH:MM:SS[.frac][Z]` New York wall time
//! (`.later()` on DST fall-back) or full RFC 3339 with an explicit numeric offset
//! (`HH <= 23`, `MM <= 59`, `abs(offset) <= 14:00`).
//!
//! Acceptance is implausible if its New York date is more than 7 calendar days before
//! `filingDate`. Acceptance after `filingDate` remains valid, for example under Reg S-T
//! Rule 13(b) or during backlogs. Missing, malformed and implausible acceptances fall
//! back to the start of `filingDate + 1` in New York. Malformed and implausible values
//! emit a warning and increment `malformed_acceptance_count` on [`SecSubmissions`]
//! and [`SecSubmissionsPage`].
//!
//! For CompanyFacts XBRL, [`SecSubmissions::acceptance_map`] supplies
//! the filing's `known_at`, keeping the later timestamp on duplicate accessions.
//! The map covers every parsed Submissions row regardless of `as_of`. CompanyFacts
//! applies its own `known_at <= as_of` filter. Accessions absent from Submissions fall
//! back to the start of `filed + 1` in `America/New_York`. `end` becomes
//! `observation_date`, `accn` becomes `vintage_id`, and `fy`/`fp` are anchored to the
//! earliest visible filing for each period end (`observation_date` + duration class).
//! Anything known after `as_of_date` is excluded at parse time.
//!
//! # TET mapping
//!
//! [`DataProvider`] serves CompanyFacts on `macro:pit:sec.<cik>[.<taxonomy>.<concept>
//! [.<unit>[.<period>]]]` as bitemporal [`sentinel_core::MacroObservation`]s. The
//! CIK accepts 1-10 digits and is normalized to the canonical 10-digit [`SecCik`]
//! (Rule D1). Filings metadata and exhibits are served by the typed methods.

mod companyfacts;
mod submissions;
mod tickers;
mod user_agent;

use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, SecCik,
};

pub use companyfacts::{
    parse_company_facts, parse_company_facts_with_acceptances, FactFilter, FactPeriod,
    SecCompanyFacts, XbrlFact,
};
pub use submissions::{
    exhibit_99_priority, hex, is_exhibit_99_1, parse_filing_index, parse_submissions,
    parse_submissions_page, sha256, EarningsReleaseExhibit, SecFilingRecord, SecProfile,
    SecSubmissions, SecSubmissionsFile, SecSubmissionsPage, ITEM_RESULTS_OF_OPERATIONS,
};
pub use tickers::{
    parse_company_tickers_exchange, SecCompanyTickers, SecTickerRow, US_LISTING_EXCHANGES,
};
pub use user_agent::{sec_user_agent_rejection, validate_sec_user_agent};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway, HttpTransport, ReqwestTransport};
use crate::manifest::parse_manifest;
use crate::official::common::provider_id;
use crate::rate_limit::RateLimiter;

/// `sec_edgar` manifest source.
pub const SEC_EDGAR_TOML: &str = include_str!("provider.toml");

pub(crate) const PROVIDER: &str = "sec_edgar";
/// Submissions / XBRL API host.
pub const DEFAULT_DATA_URL: &str = "https://data.sec.gov";
/// EDGAR archives root (filing folders and documents).
pub const DEFAULT_ARCHIVES_URL: &str = "https://www.sec.gov/Archives/edgar/data";
/// Root of SEC's published files (`company_tickers_exchange.json`).
pub const DEFAULT_FILES_URL: &str = "https://www.sec.gov/files";
/// SEC fair-access ceiling.
pub const MAX_REQUESTS_PER_SECOND: u32 = 10;

/// Fast strict `YYYY-MM-DD` parser.
pub(crate) fn ymd(s: &str) -> Result<Date, ProviderError> {
    let b = s.as_bytes();
    let bad = || ProviderError::parse(PROVIDER, format!("bad date `{s}`"));
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return Err(bad());
    }
    let num = |r: std::ops::Range<usize>| -> Result<i16, ProviderError> {
        let mut n = 0i16;
        for &c in &b[r] {
            if !c.is_ascii_digit() {
                return Err(bad());
            }
            n = n * 10 + i16::from(c - b'0');
        }
        Ok(n)
    };
    let month = i8::try_from(num(5..7)?).map_err(|_| bad())?;
    let day = i8::try_from(num(8..10)?).map_err(|_| bad())?;
    Date::new(num(0..4)?, month, day).map_err(|_| bad())
}

/// Endpoint roots (overridable for loopback tests / mirrors).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecEndpoints {
    /// `https://data.sec.gov`.
    pub data: String,
    /// `https://www.sec.gov/Archives/edgar/data`.
    pub archives: String,
    /// `https://www.sec.gov/files`.
    pub files: String,
}

impl Default for SecEndpoints {
    fn default() -> Self {
        Self {
            data: DEFAULT_DATA_URL.to_owned(),
            archives: DEFAULT_ARCHIVES_URL.to_owned(),
            files: DEFAULT_FILES_URL.to_owned(),
        }
    }
}

/// The SEC fair-access limiter (`<= 10` requests per second, burst 1), built only from
/// the bundled manifest. Clones share one budget, so a long-lived owner (the composition
/// host) can build a [`SecEdgar`] per job with [`SecEdgar::with_limiter`] and keep every
/// job of the process under the one cap.
#[derive(Debug, Clone)]
pub struct SecLimiter(RateLimiter);

impl SecLimiter {
    /// The manifest's limiter, refused if the manifest ever allowed more than 10 req/s.
    pub fn new() -> Result<Self, ProviderError> {
        let manifest = parse_manifest(SEC_EDGAR_TOML)?;
        let rl = manifest.rate_limit;
        // requests / per_seconds <= 10 and no burst above one second of budget.
        if u64::from(rl.requests) > u64::from(MAX_REQUESTS_PER_SECOND) * u64::from(rl.per_seconds)
            || rl.burst.unwrap_or(1) > MAX_REQUESTS_PER_SECOND
        {
            return Err(ProviderError::InvalidConfig(
                "sec_edgar rate limit exceeds 10 requests per second".into(),
            ));
        }
        Ok(Self(RateLimiter::from_profile(&rl)?))
    }

    /// The shared limiter.
    #[must_use]
    pub fn limiter(&self) -> &RateLimiter {
        &self.0
    }
}

/// Raw downloaded document with its SHA-256 (Rule D5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDocument {
    /// Response body.
    pub body: Vec<u8>,
    /// SHA-256 of `body`.
    pub sha256: [u8; 32],
}

impl RawDocument {
    fn new(body: Vec<u8>) -> Self {
        let sha256 = sha256(&body);
        Self { body, sha256 }
    }
}

/// Vendor query of the TET cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecFactsQuery {
    /// Normalized filer.
    pub cik: SecCik,
    /// Narrowing (taxonomy / concept / unit / period / observation range).
    pub filter: FactFilter,
    /// Knowledge cutoff.
    pub as_of: Timestamp,
}

/// Raw CompanyFacts payload.
#[derive(Debug, Clone)]
pub struct SecFactsPayload {
    /// Downloaded document.
    pub document: RawDocument,
    /// Originating query.
    pub query: SecFactsQuery,
}

/// SEC EDGAR provider.
#[derive(Debug, Clone)]
pub struct SecEdgar {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    user_agent: String,
    endpoints: SecEndpoints,
}

impl SecEdgar {
    /// Production connector (shared HTTP/2 client, public endpoints).
    pub fn new(user_agent: &str) -> Result<Self, ProviderError> {
        // Validate before building any client.
        validate_sec_user_agent(user_agent)?;
        let transport = ReqwestTransport::new(Duration::from_secs(60))?;
        Self::with_transport(Arc::new(transport), user_agent, SecEndpoints::default())
    }

    /// Connector over any transport (scripted / loopback tests, mirrors). The gateway
    /// is always built here with the manifest's `<= 10 req/s` limiter and the
    /// validated `User-Agent`.
    pub fn with_transport(
        transport: Arc<dyn HttpTransport>,
        user_agent: &str,
        endpoints: SecEndpoints,
    ) -> Result<Self, ProviderError> {
        let user_agent = validate_sec_user_agent(user_agent)?;
        let limiter = SecLimiter::new()?;
        Self::with_limiter(transport, &limiter, &user_agent, endpoints)
    }

    /// Connector over any transport that shares `limiter` with every other connector
    /// built from it (one `<= 10 req/s` budget per process).
    pub fn with_limiter(
        transport: Arc<dyn HttpTransport>,
        limiter: &SecLimiter,
        user_agent: &str,
        endpoints: SecEndpoints,
    ) -> Result<Self, ProviderError> {
        let user_agent = validate_sec_user_agent(user_agent)?;
        let manifest = parse_manifest(SEC_EDGAR_TOML)?;
        for root in [&endpoints.data, &endpoints.archives, &endpoints.files] {
            GatewayRequest::new(PROVIDER, root).map_err(|_| {
                ProviderError::InvalidConfig("sec_edgar endpoint is not a valid URL".into())
            })?;
        }
        let gateway = HttpGateway::with_transport(transport, limiter.limiter().clone())
            .with_user_agent(&user_agent)?;
        Ok(Self {
            manifest,
            id: provider_id(PROVIDER)?,
            gateway: Arc::new(gateway),
            user_agent,
            endpoints,
        })
    }

    /// The validated `User-Agent` sent on every request.
    #[must_use]
    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    /// The limiter guarding every SEC request.
    #[must_use]
    pub fn limiter(&self) -> &RateLimiter {
        self.gateway.limiter()
    }

    /// Endpoint roots.
    #[must_use]
    pub fn endpoints(&self) -> &SecEndpoints {
        &self.endpoints
    }

    fn data_root(&self) -> &str {
        self.endpoints.data.trim_end_matches('/')
    }

    /// `<data>/submissions/CIK##########.json`.
    #[must_use]
    pub fn submissions_url(&self, cik: &SecCik) -> String {
        format!("{}/submissions/CIK{cik}.json", self.data_root())
    }

    /// `<files>/company_tickers_exchange.json`.
    #[must_use]
    pub fn company_tickers_exchange_url(&self) -> String {
        format!(
            "{}/company_tickers_exchange.json",
            self.endpoints.files.trim_end_matches('/')
        )
    }

    /// `<data>/api/xbrl/companyfacts/CIK##########.json`.
    #[must_use]
    pub fn company_facts_url(&self, cik: &SecCik) -> String {
        format!("{}/api/xbrl/companyfacts/CIK{cik}.json", self.data_root())
    }

    async fn get(&self, url: &str) -> Result<RawDocument, ProviderError> {
        let req = GatewayRequest::new(PROVIDER, url)?;
        Ok(RawDocument::new(self.gateway.get(&req).await?.body))
    }

    /// Downloads the raw ticker → CIK association file.
    pub async fn fetch_company_tickers_exchange_raw(&self) -> Result<RawDocument, ProviderError> {
        self.get(&self.company_tickers_exchange_url()).await
    }

    /// Downloads and parses the ticker → CIK association file.
    pub async fn fetch_company_tickers_exchange(&self) -> Result<SecCompanyTickers, ProviderError> {
        let raw = self.fetch_company_tickers_exchange_raw().await?;
        parse_company_tickers_exchange(&raw.body)
    }

    /// Downloads the raw Submissions JSON.
    pub async fn fetch_submissions_raw(&self, cik: &SecCik) -> Result<RawDocument, ProviderError> {
        self.get(&self.submissions_url(cik)).await
    }

    /// Downloads and parses the Submissions JSON (filings known by `as_of` only).
    pub async fn fetch_submissions(
        &self,
        cik: &SecCik,
        as_of: Timestamp,
    ) -> Result<SecSubmissions, ProviderError> {
        let raw = self.fetch_submissions_raw(cik).await?;
        parse_submissions(&raw.body, cik, as_of, &self.endpoints.archives)
    }

    /// Downloads the older submissions pages listed in `subs.history_files`
    /// (sequentially, through the limiter) and returns their filings known by `as_of`
    /// along with the aggregated `malformed_acceptance_count`.
    pub async fn fetch_submissions_history(
        &self,
        subs: &SecSubmissions,
        as_of: Timestamp,
    ) -> Result<SecSubmissionsPage, ProviderError> {
        let mut history = SecSubmissionsPage {
            filings: Vec::new(),
            malformed_acceptance_count: 0,
            acceptances: std::collections::HashMap::new(),
        };
        for file in &subs.history_files {
            let name = file.name.as_str();
            let safe = name.starts_with("CIK")
                && name.ends_with(".json")
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
            if !safe || name.contains("..") {
                return Err(ProviderError::parse(
                    PROVIDER,
                    "unsafe submissions page name",
                ));
            }
            let url = format!("{}/submissions/{name}", self.data_root());
            let raw = self.get(&url).await?;
            let page =
                parse_submissions_page(&raw.body, &subs.cik, as_of, &self.endpoints.archives)?;
            history.absorb(page);
        }
        Ok(history)
    }

    /// Locates Exhibit 99.1 in `filing`'s folder and downloads it, stamping the
    /// exhibit's SHA-256. `Ok(None)` when the filing has no Exhibit 99.1.
    pub async fn fetch_earnings_exhibit(
        &self,
        filing: &SecFilingRecord,
    ) -> Result<Option<EarningsReleaseExhibit>, ProviderError> {
        let index = self.get(&filing.index_url()).await?;
        let Some(mut exhibit) = parse_filing_index(&index.body, filing)? else {
            return Ok(None);
        };
        let doc = self.get(&exhibit.url).await?;
        exhibit.sha256 = Some(doc.sha256);
        Ok(Some(exhibit))
    }

    /// Every Form 8-K Item 2.02 earnings release (Exhibit 99.1) known by `as_of`,
    /// newest first, each with its SHA-256 for the KPI audit trail.
    pub async fn fetch_earnings_releases(
        &self,
        cik: &SecCik,
        as_of: Timestamp,
    ) -> Result<Vec<EarningsReleaseExhibit>, ProviderError> {
        let subs = self.fetch_submissions(cik, as_of).await?;
        let mut out = Vec::new();
        for filing in subs.earnings_8ks() {
            if let Some(exhibit) = self.fetch_earnings_exhibit(filing).await? {
                out.push(exhibit);
            }
        }
        Ok(out)
    }

    /// Downloads the raw CompanyFacts XBRL JSON.
    pub async fn fetch_company_facts_raw(
        &self,
        cik: &SecCik,
    ) -> Result<RawDocument, ProviderError> {
        self.get(&self.company_facts_url(cik)).await
    }

    /// Downloads and parses CompanyFacts (facts known by `as_of` only).
    pub async fn fetch_company_facts(
        &self,
        cik: &SecCik,
        as_of: Timestamp,
        filter: &FactFilter,
    ) -> Result<SecCompanyFacts, ProviderError> {
        let raw = self.fetch_company_facts_raw(cik).await?;
        parse_company_facts(&raw.body, Some(cik), as_of, filter)
    }

    /// Downloads and parses CompanyFacts aligned with a previously fetched [`SecSubmissions`]
    /// so every joined accession receives its Submissions `known_at` (`SPEC-0010` A2).
    pub async fn fetch_company_facts_with_submissions(
        &self,
        cik: &SecCik,
        as_of: Timestamp,
        filter: &FactFilter,
        subs: &SecSubmissions,
    ) -> Result<SecCompanyFacts, ProviderError> {
        let raw = self.fetch_company_facts_raw(cik).await?;
        let acceptances = subs.acceptance_map();
        parse_company_facts_with_acceptances(
            &raw.body,
            Some(cik),
            as_of,
            filter,
            Some(&acceptances),
        )
    }
}

fn unsupported(series: &str) -> ProviderError {
    ProviderError::Unsupported(format!("unknown SEC EDGAR series `{series}`"))
}

impl DataProvider for SecEdgar {
    type VendorQuery = SecFactsQuery;
    type RawPayload = SecFactsPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MacroPit(series_id) = &req.topic else {
            return Err(ProviderError::Unsupported(
                "sec_edgar serves macro:pit:sec.<cik>[.<taxonomy>.<concept>[.<unit>[.<period>]]] only"
                    .into(),
            )
            .into());
        };
        let raw = series_id.as_str();
        let rest = raw.strip_prefix("sec.").ok_or_else(|| unsupported(raw))?;
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() == 2 || parts.len() > 5 || parts.iter().any(|p| p.is_empty()) {
            return Err(unsupported(raw).into());
        }
        let cik = SecCik::parse(parts[0])?;
        let part = |i: usize| parts.get(i).map(|s| (*s).to_owned());
        Ok(SecFactsQuery {
            cik,
            filter: FactFilter {
                taxonomy: part(1),
                concept: part(2),
                unit: part(3),
                period: part(4),
                start: req.start,
                end: req.end,
            },
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let document = self.fetch_company_facts_raw(&query.cik).await?;
        Ok(SecFactsPayload {
            document,
            query: query.clone(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let facts = parse_company_facts(
            &raw.document.body,
            Some(&raw.query.cik),
            raw.query.as_of,
            &raw.query.filter,
        )?;
        Ok(ProviderOutput::MacroObservations(
            facts.to_observations(&self.id)?,
        ))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::http::ScriptedTransport;

    const UA: &str = "SentinelTerminal research-ops@sentinel-terminal.dev";

    #[test]
    fn bundled_manifest_parses() {
        let m = parse_manifest(SEC_EDGAR_TOML).unwrap();
        assert_eq!(m.id.as_str(), "sec_edgar");
        assert!(m.pit_vintages && !m.byok_required && m.commercial_redistribution_allowed);
        assert_eq!((m.rate_limit.requests, m.rate_limit.per_seconds), (10, 1));
    }

    #[test]
    fn ymd_is_strict() {
        assert_eq!(ymd("2024-11-01").unwrap(), jiff::civil::date(2024, 11, 1));
        for bad in [
            "2024-13-01",
            "2024-1-01",
            "20241101",
            "2024-02-30",
            "abcd-ef-gh",
        ] {
            assert!(ymd(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn construction_requires_a_descriptive_user_agent() {
        let t = Arc::new(ScriptedTransport::new());
        assert!(matches!(
            SecEdgar::with_transport(t.clone(), "", SecEndpoints::default()),
            Err(ProviderError::InvalidConfig(_))
        ));
        let p = SecEdgar::with_transport(t, UA, SecEndpoints::default()).unwrap();
        assert_eq!(p.user_agent(), UA);
        let cik = SecCik::parse("320193").unwrap();
        assert_eq!(
            p.submissions_url(&cik),
            "https://data.sec.gov/submissions/CIK0000320193.json"
        );
        assert_eq!(
            p.company_facts_url(&cik),
            "https://data.sec.gov/api/xbrl/companyfacts/CIK0000320193.json"
        );
    }

    #[test]
    fn series_grammar() {
        let t = Arc::new(ScriptedTransport::new());
        let p = SecEdgar::with_transport(t, UA, SecEndpoints::default()).unwrap();
        let req = |s: &str| ProviderRequest {
            topic: DataHubTopic::MacroPit(sentinel_core::SeriesId::new(s).unwrap()),
            as_of_date: "2025-01-01T00:00:00Z".parse().unwrap(),
            start: None,
            end: None,
        };
        let q = p.transform_query(&req("sec.320193")).unwrap();
        assert_eq!(q.cik.as_str(), "0000320193");
        assert_eq!(q.filter, FactFilter::default());
        let q = p
            .transform_query(&req("sec.0000320193.us-gaap.Revenues.USD.12M"))
            .unwrap();
        assert_eq!(q.filter.concept.as_deref(), Some("Revenues"));
        assert_eq!(q.filter.period.as_deref(), Some("12M"));
        for bad in [
            "fred.CPIAUCSL",
            "sec.320193.us-gaap",
            "sec.12345678901",
            "sec.0",
            "sec.320193..Revenues",
            "sec.1.a.b.c.d.e",
        ] {
            assert!(p.transform_query(&req(bad)).is_err(), "{bad}");
        }
    }
}
