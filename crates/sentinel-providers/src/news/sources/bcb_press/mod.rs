//! `bcb_press`: Banco Central do Brasil press notes and Copom statements, Atom 1.0
//! (SPEC-0032 §4.1, §4.12.2).
//!
//! **OptInBlocked (PF-6).** Terms not verified. Both endpoints are polled sequentially
//! in one cycle. Entries of `comunicadoscopom` (index 1) carry `severity_hint = 3`
//! (Copom rate-decision statements). The `content` element holds the full note text and
//! is never read while `lead_allowed` is false.

use crate::http::GatewayRequest;
use crate::news::atom::atom_candidates;
use crate::news::descriptor::{
    NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate, SourceStatus, MIN_POLL_INTERVAL,
    OFFICIAL_MAX_ITEM_AGE, OFFICIAL_POLL_INTERVAL,
};
use crate::news::error::NewsError;
use sentinel_core::news::{NewsCategory, NewsExportClass, NewsLang, NewsRegion, NewsSourceClass};

/// Index of the `comunicadoscopom` endpoint.
pub const COPOM_ENDPOINT: usize = 1;
/// Structural severity of Copom statements.
pub const COPOM_SEVERITY: u8 = 3;

/// Descriptor of `bcb_press`.
pub const DESCRIPTOR: NewsSourceDescriptor = NewsSourceDescriptor {
    id: "bcb_press",
    display_source: "Banco Central do Brasil",
    source_class: NewsSourceClass::CentralBank,
    channel: "cb.bcb",
    category: NewsCategory::CentralBanks,
    region: Some(NewsRegion::Brazil),
    default_lang: NewsLang::Pt,
    endpoints: &[
        "https://www.bcb.gov.br/api/feed/sitebcb/sitefeeds/notasImprensa",
        "https://www.bcb.gov.br/api/feed/sitebcb/sitefeeds/comunicadoscopom",
    ],
    link_hosts: &["www.bcb.gov.br"],
    guid_stable: true,
    lead_allowed: false,
    html_description: false,
    max_item_age: OFFICIAL_MAX_ITEM_AGE,
    poll_interval: OFFICIAL_POLL_INTERVAL,
    min_interval: MIN_POLL_INTERVAL,
    export_class: NewsExportClass::PersonalUse,
    attribution: None,
    status: SourceStatus::OptInBlocked { reason: "PF-6" },
    requires_declared_user_agent: false,
    byok: false,
    source_tz: None,
};

/// The `bcb_press` source.
#[derive(Debug, Clone, Copy, Default)]
pub struct BcbPress;

impl NewsSource for BcbPress {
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
        atom_candidates(
            &DESCRIPTOR,
            body,
            (endpoint_index == COPOM_ENDPOINT).then_some(COPOM_SEVERITY),
            ctx,
        )
    }
}
