//! Personal-use enablement of the PF-6-blocked official press feeds (SPEC-0032
//! Amendment A1, owner decision 2026-12-09: Sentinel is a personal tool and sources
//! whose terms are unverified may run as **personal use**, off by default).
//!
//! [`PersonalUseOfficial`] wraps an `OptInBlocked` official source (`ecb_press`,
//! `bcb_press`, `ibge_news`) and exposes it as `Enabled` with the `personal_use`
//! export class. The host builds the wrapper only while `personal_use_sources_enabled`
//! is on, so with the setting off no request is ever built (zero network calls).
//! Sources that need extra controls stay blocked: a BYOK source, a `DescriptorOnly`
//! source and a source that requires a declared User-Agent (`sec_press`) are refused.
//! Parsing is the wrapped source's own (same sanitization, link allow-list and time
//! rules); only the status and the export class change.

use sentinel_core::news::NewsExportClass;

use super::descriptor::{
    NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate, SourceStatus,
};
use super::error::NewsError;
use crate::http::GatewayRequest;

/// A blocked official source run as personal use.
pub struct PersonalUseOfficial {
    inner: Box<dyn NewsSource>,
    descriptor: NewsSourceDescriptor,
}

impl std::fmt::Debug for PersonalUseOfficial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersonalUseOfficial")
            .field("id", &self.descriptor.id)
            .finish_non_exhaustive()
    }
}

impl PersonalUseOfficial {
    /// Wraps `inner` when it is an `OptInBlocked`, keyless official source without a
    /// declared User-Agent requirement; `None` otherwise.
    #[must_use]
    pub fn wrap(inner: Box<dyn NewsSource>) -> Option<Self> {
        let d = *inner.descriptor();
        let eligible = matches!(d.status, SourceStatus::OptInBlocked { .. })
            && !d.byok
            && !d.requires_declared_user_agent;
        if !eligible {
            return None;
        }
        let descriptor = NewsSourceDescriptor {
            status: SourceStatus::Enabled,
            export_class: NewsExportClass::PersonalUse,
            ..d
        };
        Some(Self { inner, descriptor })
    }
}

impl NewsSource for PersonalUseOfficial {
    fn descriptor(&self) -> &NewsSourceDescriptor {
        &self.descriptor
    }

    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError> {
        self.descriptor.plain_requests()
    }

    fn parse(
        &self,
        endpoint_index: usize,
        body: &[u8],
        ctx: &ParseContext,
    ) -> Result<Vec<RawCandidate>, NewsError> {
        self.inner.parse(endpoint_index, body, ctx)
    }
}

/// The sources the host runs: `fed_press` always (Enabled); when `personal_use` is on,
/// also the personal-use wrappers of the eligible blocked feeds and every personal-use
/// media, regulatory and research feed of [`super::media::MEDIA_FEEDS`].
#[must_use]
pub fn host_news_sources(personal_use: bool) -> Vec<Box<dyn NewsSource>> {
    let mut out: Vec<Box<dyn NewsSource>> = Vec::new();
    for source in super::all_news_sources() {
        let d = *source.descriptor();
        if d.status == SourceStatus::Enabled && !d.byok {
            out.push(source);
        } else if personal_use {
            if let Some(wrapped) = PersonalUseOfficial::wrap(source) {
                out.push(Box::new(wrapped));
            }
        }
    }
    if personal_use {
        out.extend(super::media::media_feeds());
    }
    out
}

/// Every descriptor the host may report on: the seven official sources, then the
/// personal-use media feeds (reported `off` while the setting is off).
#[must_use]
pub fn news_catalogue() -> Vec<NewsSourceDescriptor> {
    super::all_news_sources()
        .iter()
        .map(|s| *s.descriptor())
        .chain(super::media::MEDIA_FEEDS.iter().map(|f| f.descriptor))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn only_fed_runs_by_default_and_personal_use_adds_three_keyless_feeds() {
        let ids = |v: &[Box<dyn NewsSource>]| -> Vec<&'static str> {
            v.iter().map(|s| s.descriptor().id).collect()
        };
        assert_eq!(ids(&host_news_sources(false)), ["fed_press"]);
        let on = host_news_sources(true);
        assert_eq!(
            ids(&on)[..4],
            ["fed_press", "ecb_press", "bcb_press", "ibge_news"]
        );
        assert_eq!(on.len(), 4 + super::super::media::MEDIA_FEEDS.len());
        for s in &on[1..] {
            assert_eq!(s.descriptor().status, SourceStatus::Enabled);
            assert_eq!(s.descriptor().export_class, NewsExportClass::PersonalUse);
            assert!(s.requests().is_ok());
        }
        // The fed feed keeps its own export class.
        assert_eq!(
            on[0].descriptor().export_class,
            NewsExportClass::AttributionRequired
        );
    }
}
