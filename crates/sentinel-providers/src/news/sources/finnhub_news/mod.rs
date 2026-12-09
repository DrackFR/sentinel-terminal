//! `finnhub_news` (BYOK): Finnhub headlines (SPEC-0032 §4.1, §4.12.2).
//!
//! **Descriptor-only, OptInBlocked (PF-7).** The response format is not verified, so no
//! parser and no fixture exist: `requests` and `parse` return `NewsError::Blocked`
//! unconditionally. No endpoint is listed until the PF-7 amendment records it with
//! dates. After PF-7 this feed label shares the `finnhub` credential slot and
//! rate-limit scope; it is not a second vendor identity.

use crate::http::GatewayRequest;
use crate::news::descriptor::{
    NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate, SourceStatus, BYOK_MAX_ITEM_AGE,
    BYOK_POLL_INTERVAL, MIN_POLL_INTERVAL,
};
use crate::news::error::NewsError;
use sentinel_core::news::{NewsCategory, NewsExportClass, NewsLang, NewsSourceClass};

/// Descriptor of `finnhub_news`.
pub const DESCRIPTOR: NewsSourceDescriptor = NewsSourceDescriptor {
    id: "finnhub_news",
    display_source: "Finnhub",
    source_class: NewsSourceClass::Wire,
    channel: "general",
    category: NewsCategory::General,
    region: None,
    default_lang: NewsLang::En,
    endpoints: &[],
    link_hosts: &[],
    guid_stable: false,
    lead_allowed: false,
    html_description: false,
    max_item_age: BYOK_MAX_ITEM_AGE,
    poll_interval: BYOK_POLL_INTERVAL,
    min_interval: MIN_POLL_INTERVAL,
    export_class: NewsExportClass::PersonalUse,
    attribution: None,
    status: SourceStatus::DescriptorOnly { reason: "PF-7" },
    requires_declared_user_agent: false,
    byok: true,
    source_tz: None,
};

/// The `finnhub_news` descriptor-only source.
#[derive(Debug, Clone, Copy, Default)]
pub struct FinnhubNews;

impl NewsSource for FinnhubNews {
    fn descriptor(&self) -> &NewsSourceDescriptor {
        &DESCRIPTOR
    }

    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError> {
        DESCRIPTOR.plain_requests()
    }

    fn parse(
        &self,
        _endpoint_index: usize,
        _body: &[u8],
        _ctx: &ParseContext,
    ) -> Result<Vec<RawCandidate>, NewsError> {
        Err(NewsError::Blocked {
            provider: DESCRIPTOR.id,
            reason: "PF-7",
        })
    }
}
