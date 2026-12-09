//! `sec_press`: U.S. SEC press releases, RSS 2.0 (SPEC-0032 §4.1, §4.12.2).
//!
//! **OptInBlocked (PF-6).** Terms verified (public information, cite the SEC; Fair
//! Access: declared User-Agent, at most 10 requests per second). `dc:creator` is never
//! read. Once unblocked, requests carry the host-supplied declared User-Agent checked by
//! [`validate_sec_user_agent`]; without one, no request is built.

use crate::global::sec_edgar::validate_sec_user_agent;
use crate::http::GatewayRequest;
use crate::news::descriptor::{
    NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate, SourceStatus, MIN_POLL_INTERVAL,
    OFFICIAL_MAX_ITEM_AGE, OFFICIAL_POLL_INTERVAL,
};
use crate::news::error::NewsError;
use crate::news::rss::rss_candidates;
use sentinel_core::news::{NewsCategory, NewsExportClass, NewsLang, NewsRegion, NewsSourceClass};

/// Descriptor of `sec_press`.
pub const DESCRIPTOR: NewsSourceDescriptor = NewsSourceDescriptor {
    id: "sec_press",
    display_source: "U.S. SEC",
    source_class: NewsSourceClass::Pr,
    channel: "general",
    category: NewsCategory::General,
    region: Some(NewsRegion::Americas),
    default_lang: NewsLang::En,
    endpoints: &["https://www.sec.gov/news/pressreleases.rss"],
    link_hosts: &["www.sec.gov"],
    guid_stable: true,
    lead_allowed: false,
    html_description: false,
    max_item_age: OFFICIAL_MAX_ITEM_AGE,
    poll_interval: OFFICIAL_POLL_INTERVAL,
    min_interval: MIN_POLL_INTERVAL,
    export_class: NewsExportClass::AttributionRequired,
    attribution: Some("Source: U.S. Securities and Exchange Commission"),
    status: SourceStatus::OptInBlocked { reason: "PF-6" },
    requires_declared_user_agent: true,
    byok: false,
    source_tz: None,
};

/// The `sec_press` source. Holds the validated declared User-Agent, if any.
#[derive(Debug, Clone, Default)]
pub struct SecPress {
    user_agent: Option<String>,
}

impl SecPress {
    /// Source without a declared User-Agent: it never builds requests.
    #[must_use]
    pub fn without_user_agent() -> Self {
        Self { user_agent: None }
    }

    /// Source with the host-supplied declared User-Agent (the value the host also passes
    /// to SPEC-0010's `SecEdgar::new`). An empty or invalid value is refused.
    pub fn new(user_agent: &str) -> Result<Self, NewsError> {
        let ua = validate_sec_user_agent(user_agent)
            .map_err(|_| NewsError::Config("sec declared user agent"))?;
        Ok(Self {
            user_agent: Some(ua),
        })
    }
}

impl NewsSource for SecPress {
    fn descriptor(&self) -> &NewsSourceDescriptor {
        &DESCRIPTOR
    }

    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError> {
        // Status gate first: Blocked whatever the User-Agent.
        let plain = DESCRIPTOR.plain_requests()?;
        let ua = self
            .user_agent
            .as_deref()
            .ok_or(NewsError::Config("sec declared user agent"))?;
        plain
            .into_iter()
            .map(|r| {
                r.with_user_agent(ua)
                    .map_err(|_| NewsError::Config("sec declared user agent"))
            })
            .collect()
    }

    fn parse(
        &self,
        endpoint_index: usize,
        body: &[u8],
        ctx: &ParseContext,
    ) -> Result<Vec<RawCandidate>, NewsError> {
        if endpoint_index >= DESCRIPTOR.endpoints.len() {
            return Err(NewsError::Endpoint(endpoint_index));
        }
        rss_candidates(&DESCRIPTOR, body, None, ctx)
    }
}
