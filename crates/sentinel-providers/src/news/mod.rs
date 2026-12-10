//! News providers: official RSS/Atom and JSON headline ingestion, offline MVP
//! (SPEC-0032 N1).
//!
//! - [`xml`]: fail-closed guard over `quick-xml`; [`rss`] and [`atom`] readers.
//! - [`sanitize`], [`url`], [`time`], [`identity`]: text, link, publication time (D3)
//!   and identity/content hashing.
//! - [`pipeline`]: `fetch_poll` (async, network only) and `ingest_poll` (sync).
//! - [`schedule`] and [`state`]: deterministic poll timing and restart state.
//! - [`descriptor`] and `sources`: the seven sources of §4.1. Only `fed_press` is
//!   `Enabled`; the others are blocked unconditionally.
//!
//! Only headline, an optional lead (where the terms allow it), a validated link and
//! metadata ever leave a parser. Bodies, images and raw responses are never kept, and
//! no item link is ever requested. Every news provider is `ai_exposure = "never"`.
//! The news module creates no HTTP client: all requests go through `HttpGateway`.
//!
//! Provenance: the lead cut, plain-text cleanup, date parsing with a future-skew
//! guard, encoding handling, age and retention defaults and the IBGE filter are
//! derived from the owner's Soar-Terminal behaviour (SOAR-030, SPEC-0032 §4.14), as a
//! behavioural reference only; every line here is new.

pub mod atom;
pub mod descriptor;
pub mod error;
pub mod identity;
pub mod personal;
pub mod pipeline;
pub mod rss;
pub mod sanitize;
pub mod schedule;
pub mod state;
pub mod time;
pub mod url;
pub mod xml;

/// The seven sources of §4.1 (one module each).
pub mod sources {
    pub mod bcb_press;
    pub mod ecb_press;
    pub mod eodhd_news;
    pub mod fed_press;
    pub mod finnhub_news;
    pub mod ibge_news;
    pub mod sec_press;
}

pub use descriptor::{
    all_news_sources, NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate, SourceStatus,
};
pub use error::{ItemReject, ItemRejectKind, NewsError, XmlError};
pub use personal::{host_news_sources, PersonalUseOfficial};
pub use pipeline::{fetch_poll, ingest_poll, FetchedBody, FetchedPoll, NewsPollStats};
pub use schedule::next_due;
pub use state::{decode_state, encode_state, NewsCursor, NewsState};

use crate::error::ProviderError;
use crate::manifest::parse_manifest;
use crate::registry::ProviderRegistry;

/// Embedded manifests of the five official news sources (SPEC-0032 N2, §4.13.2).
/// `finnhub_news` and `eodhd_news` remain descriptor-only and have no manifest until PF-7.
pub const NEWS_BUNDLED: [(&str, &str); 5] = [
    ("fed_press", include_str!("sources/fed_press/provider.toml")),
    ("ecb_press", include_str!("sources/ecb_press/provider.toml")),
    ("bcb_press", include_str!("sources/bcb_press/provider.toml")),
    ("ibge_news", include_str!("sources/ibge_news/provider.toml")),
    ("sec_press", include_str!("sources/sec_press/provider.toml")),
];

/// Registers the five official news manifests through [`ProviderRegistry::register`]
/// (SPEC-0032 §4.13.2). `ProviderRegistry::bundled()` is unchanged.
pub fn register_news_providers(reg: &mut ProviderRegistry) -> Result<(), ProviderError> {
    for (_, src) in NEWS_BUNDLED {
        reg.register(parse_manifest(src)?)?;
    }
    Ok(())
}
