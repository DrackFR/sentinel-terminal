//! `fed_press`: Federal Reserve Board press releases, RSS 2.0 (SPEC-0032 §4.1, §4.12.2).
//!
//! **Enabled.** Terms: <https://www.federalreserve.gov/disclaimer.htm> (public domain,
//! cite the Board). The feed starts with a BOM, wraps `pubDate` in CDATA with trailing
//! whitespace, and carries HTML entities inside CDATA descriptions (lead allowed).

use crate::http::GatewayRequest;
use crate::news::descriptor::{
    NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate, SourceStatus, MIN_POLL_INTERVAL,
    OFFICIAL_MAX_ITEM_AGE, OFFICIAL_POLL_INTERVAL,
};
use crate::news::error::NewsError;
use crate::news::rss::rss_candidates;
use sentinel_core::news::{NewsCategory, NewsExportClass, NewsLang, NewsRegion, NewsSourceClass};

/// Descriptor of `fed_press`.
pub const DESCRIPTOR: NewsSourceDescriptor = NewsSourceDescriptor {
    id: "fed_press",
    display_source: "Federal Reserve Board",
    source_class: NewsSourceClass::CentralBank,
    channel: "cb.fed",
    category: NewsCategory::CentralBanks,
    region: Some(NewsRegion::Americas),
    default_lang: NewsLang::En,
    endpoints: &["https://www.federalreserve.gov/feeds/press_all.xml"],
    link_hosts: &["www.federalreserve.gov"],
    guid_stable: true,
    lead_allowed: true,
    html_description: true,
    max_item_age: OFFICIAL_MAX_ITEM_AGE,
    poll_interval: OFFICIAL_POLL_INTERVAL,
    min_interval: MIN_POLL_INTERVAL,
    export_class: NewsExportClass::AttributionRequired,
    attribution: Some("Source: Board of Governors of the Federal Reserve System"),
    status: SourceStatus::Enabled,
    requires_declared_user_agent: false,
    byok: false,
    source_tz: None,
};

/// The `fed_press` source.
#[derive(Debug, Clone, Copy, Default)]
pub struct FedPress;

impl NewsSource for FedPress {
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
