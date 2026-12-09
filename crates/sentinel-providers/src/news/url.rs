//! Link validation, display URL, canonical URL and `UrlKey` (SPEC-0032 §4.4.2, §4.7.4).
//!
//! A link is accepted only if it is `https`, has no userinfo, names a DNS host listed
//! in the descriptor's `link_hosts` (exact, case-insensitive), uses no port other than
//! 443, and serializes to at most 2048 bytes. `http://` links are never upgraded.
//! Links are only ever stored; Sentinel never requests them (§4.7.5).

use reqwest::Url;
use sentinel_core::news::{UrlKey, URL_MAX_BYTES};

use super::error::{ItemReject, NewsError};
use super::identity::{hex_prefix, sha256};

/// Domain prefix of the `UrlKey` hash.
pub const URL_KEY_DOMAIN: &str = "sentinel-news-url/v1";

/// A link that passed §4.7.4.
#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedLink {
    /// The stored link: validated, fragment removed, serialized by `Url`.
    pub display: String,
    /// Identity form (§4.4.2), never displayed.
    pub canonical: String,
}

impl std::fmt::Debug for ValidatedLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Item URLs are never logged (§4.7.6).
        f.write_str("ValidatedLink(..)")
    }
}

/// Validates a candidate link against `link_hosts`.
pub fn validate_link(raw: &str, link_hosts: &[&str]) -> Result<ValidatedLink, ItemReject> {
    let raw = raw.trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'));
    if raw.is_empty() {
        return Err(ItemReject::MissingLink);
    }
    // Cheap bound before parsing; the exact limit applies to the serialization below.
    if raw.len() > 4 * URL_MAX_BYTES {
        return Err(ItemReject::LinkTooLong);
    }
    let mut url = Url::parse(raw).map_err(|_| ItemReject::InsecureLink)?;
    if url.scheme() != "https" {
        return Err(ItemReject::InsecureLink);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ItemReject::ForeignHost);
    }
    // `domain()` is `None` for IPv4 and IPv6 literals (including WHATWG forms such
    // as `0x7f.1`), so an IP host never matches.
    let host_ok = url.domain().is_some_and(|domain| {
        link_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(domain))
    });
    if !host_ok {
        return Err(ItemReject::ForeignHost);
    }
    if url.port().is_some_and(|p| p != 443) {
        return Err(ItemReject::ForeignHost);
    }
    url.set_fragment(None);
    let display = url.as_str().to_owned();
    if display.len() > URL_MAX_BYTES {
        return Err(ItemReject::LinkTooLong);
    }
    let canonical = canonical_url(&url);
    Ok(ValidatedLink { display, canonical })
}

/// Canonical URL (§4.4.2) of an already validated display URL: doubled slashes
/// collapsed, trailing `/` removed (unless the path is `/`), empty and `utm_*` query
/// pairs dropped, remaining pairs sorted by `(name, value)` raw (still percent-encoded).
#[must_use]
pub fn canonical_url(url: &Url) -> String {
    let mut path = String::with_capacity(url.path().len());
    let mut prev_slash = false;
    for c in url.path().chars() {
        if c == '/' {
            if prev_slash {
                continue;
            }
            prev_slash = true;
        } else {
            prev_slash = false;
        }
        path.push(c);
    }
    if path.len() > 1 && path.ends_with('/') {
        path.pop();
    }
    if path.is_empty() {
        path.push('/');
    }
    let mut out = format!("{}://{}", url.scheme(), url.host_str().unwrap_or(""));
    if let Some(port) = url.port() {
        out.push(':');
        out.push_str(&port.to_string());
    }
    out.push_str(&path);
    if let Some(query) = url.query() {
        let mut pairs: Vec<(&str, &str, &str)> = query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| match p.split_once('=') {
                Some((name, value)) => (name, value, p),
                None => (p, "", p),
            })
            .filter(|(name, _, _)| {
                !(name.len() >= 4 && name.as_bytes()[..4].eq_ignore_ascii_case(b"utm_"))
            })
            .collect();
        pairs.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
        if !pairs.is_empty() {
            out.push('?');
            for (i, (_, _, pair)) in pairs.iter().enumerate() {
                if i > 0 {
                    out.push('&');
                }
                out.push_str(pair);
            }
        }
    }
    out
}

/// `UrlKey = lowercase_hex(SHA-256("sentinel-news-url/v1" 0x1F canonical))[0..32]`.
pub fn url_key(canonical: &str) -> Result<UrlKey, NewsError> {
    let digest = sha256(&[URL_KEY_DOMAIN.as_bytes(), canonical.as_bytes()]);
    UrlKey::new(hex_prefix(&digest, 16)).map_err(|_| NewsError::Invalid("url_key"))
}
