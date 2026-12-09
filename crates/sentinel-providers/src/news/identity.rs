//! Item identity and content hash (SPEC-0032 §4.4.1, §4.5.1).
//!
//! ```text
//! key_kind = "guid" if descriptor.guid_stable and the trimmed native key is 1..=512 bytes
//!            "url"  otherwise (canonical URL)
//! NewsItemId  = hex(SHA-256("sentinel-news-id/v1" 0x1F provider 0x1F key_kind 0x1F key))[0..32]
//! ContentHash = hex(SHA-256(headline 0x1F summary 0x1F url 0x1F publication 0x1F basis
//!                           0x1F category 0x1F region 0x1F lang 0x1F severity 0x1F figis 0x1F source))
//! ```

use std::fmt::Write as _;

use sentinel_core::news::{
    ContentHash, NewsCategory, NewsItemId, NewsLang, NewsRegion, PublishedBasis,
};
use sentinel_core::Figi;
use sha2::{Digest, Sha256};

use super::error::NewsError;

/// Domain prefix of the item-id hash.
pub const ITEM_ID_DOMAIN: &str = "sentinel-news-id/v1";
/// Separator between hashed fields.
pub const UNIT_SEPARATOR: u8 = 0x1F;
/// Largest native key (bytes, after trimming) used as a `guid` key.
pub const MAX_NATIVE_KEY_BYTES: usize = 512;

/// SHA-256 of `parts` joined by `0x1F`.
#[must_use]
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            hasher.update([UNIT_SEPARATOR]);
        }
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// Lowercase hex of the first `bytes` bytes of `digest`.
#[must_use]
pub fn hex_prefix(digest: &[u8], bytes: usize) -> String {
    let mut out = String::with_capacity(bytes * 2);
    for b in digest.iter().take(bytes) {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Lowercase hex SHA-256 of a whole body (cursor and log field).
#[must_use]
pub fn body_sha256(body: &[u8]) -> String {
    hex_prefix(&Sha256::digest(body), 32)
}

/// Trims XML whitespace (U+0020, U+0009, U+000D, U+000A) only.
#[must_use]
pub fn trim_xml_ws(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
}

/// Which key the id hashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    /// The native key (RSS `guid`, Atom `id`, IBGE `id`).
    Guid,
    /// The canonical URL.
    Url,
}

impl KeyKind {
    /// `"guid"` or `"url"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Guid => "guid",
            Self::Url => "url",
        }
    }
}

/// Derives the item id (§4.4.1).
pub fn item_id(
    provider: &str,
    guid_stable: bool,
    native_key: Option<&str>,
    canonical_url: &str,
) -> Result<(NewsItemId, KeyKind), NewsError> {
    let native = native_key
        .map(trim_xml_ws)
        .filter(|k| !k.is_empty() && k.len() <= MAX_NATIVE_KEY_BYTES);
    let (kind, key) = match native {
        Some(k) if guid_stable => (KeyKind::Guid, k),
        _ => (KeyKind::Url, canonical_url),
    };
    let digest = sha256(&[
        ITEM_ID_DOMAIN.as_bytes(),
        provider.as_bytes(),
        kind.as_str().as_bytes(),
        key.as_bytes(),
    ]);
    let id = NewsItemId::new(hex_prefix(&digest, 16)).map_err(|_| NewsError::Invalid("id"))?;
    Ok((id, kind))
}

/// The hashed content of one item (§4.5.1). Excluded: `received_ns`, `version`,
/// `content_hash`, `url_key`.
#[derive(Clone, Copy)]
pub struct ContentFields<'a> {
    /// Sanitized headline.
    pub headline: &'a str,
    /// Sanitized lead.
    pub summary: Option<&'a str>,
    /// Display URL.
    pub url: &'a str,
    /// Normalized publication instant (ignored for `Capture`).
    pub published_ns: i64,
    /// Publication basis.
    pub basis: PublishedBasis,
    /// Category.
    pub category: NewsCategory,
    /// Region.
    pub region: Option<NewsRegion>,
    /// Language.
    pub lang: NewsLang,
    /// Severity hint.
    pub severity_hint: Option<u8>,
    /// Resolved FIGIs, sorted.
    pub figis: &'a [Figi],
    /// Display publisher.
    pub source: &'a str,
}

/// `ContentHash` of §4.5.1.
pub fn content_hash(f: &ContentFields<'_>) -> Result<ContentHash, NewsError> {
    let publication = match f.basis {
        PublishedBasis::Source => f.published_ns.to_string(),
        PublishedBasis::Capture => "capture".to_owned(),
    };
    let severity = f.severity_hint.map(|s| s.to_string()).unwrap_or_default();
    let figis = f
        .figis
        .iter()
        .map(|x| x.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let digest = sha256(&[
        f.headline.as_bytes(),
        f.summary.unwrap_or("").as_bytes(),
        f.url.as_bytes(),
        publication.as_bytes(),
        f.basis.as_str().as_bytes(),
        f.category.as_str().as_bytes(),
        f.region.map_or("", NewsRegion::as_str).as_bytes(),
        f.lang.as_str().as_bytes(),
        severity.as_bytes(),
        figis.as_bytes(),
        f.source.as_bytes(),
    ]);
    ContentHash::new(hex_prefix(&digest, 32)).map_err(|_| NewsError::Invalid("content_hash"))
}
