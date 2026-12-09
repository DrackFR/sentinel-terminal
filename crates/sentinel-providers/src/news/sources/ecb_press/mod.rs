//! `ecb_press`: European Central Bank press releases, RSS 2.0 (SPEC-0032 §4.1, §4.12.2).
//!
//! **OptInBlocked (PF-6).** Terms verified with conditions (attribution, named-author
//! exception, no framing). Links are observed with a doubled slash and some point to
//! `.pdf`; they are accepted as links and never fetched. No lead is kept.

use crate::http::GatewayRequest;
use crate::news::descriptor::{
    NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate, SourceStatus, MIN_POLL_INTERVAL,
    OFFICIAL_MAX_ITEM_AGE, OFFICIAL_POLL_INTERVAL,
};
use crate::news::error::NewsError;
use crate::news::rss::rss_candidates;
use sentinel_core::news::{NewsCategory, NewsExportClass, NewsLang, NewsRegion, NewsSourceClass};

/// Descriptor of `ecb_press`.
pub const DESCRIPTOR: NewsSourceDescriptor = NewsSourceDescriptor {
    id: "ecb_press",
    display_source: "European Central Bank",
    source_class: NewsSourceClass::CentralBank,
    channel: "cb.ecb",
    category: NewsCategory::CentralBanks,
    region: Some(NewsRegion::Emea),
    default_lang: NewsLang::En,
    endpoints: &["https://www.ecb.europa.eu/rss/press.html"],
    link_hosts: &["www.ecb.europa.eu"],
    guid_stable: true,
    lead_allowed: false,
    html_description: false,
    max_item_age: OFFICIAL_MAX_ITEM_AGE,
    poll_interval: OFFICIAL_POLL_INTERVAL,
    min_interval: MIN_POLL_INTERVAL,
    export_class: NewsExportClass::AttributionRequired,
    attribution: Some("Source: European Central Bank"),
    status: SourceStatus::OptInBlocked { reason: "PF-6" },
    requires_declared_user_agent: false,
    byok: false,
    source_tz: None,
};

/// The `ecb_press` source.
#[derive(Debug, Clone, Copy, Default)]
pub struct EcbPress;

impl NewsSource for EcbPress {
    fn descriptor(&self) -> &NewsSourceDescriptor {
        &DESCRIPTOR
    }

    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError> {
        DESCRIPTOR.plain_requests()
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
