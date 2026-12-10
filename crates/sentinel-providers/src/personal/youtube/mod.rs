//! What a YouTube channel is broadcasting now (`TV`; PersonalBB `livetv.py`) — personal
//! use only (owner decision 2026-12-09).
//!
//! - **Personal-use compliance:** `provider.toml` declares `use_class = "personal_use"`;
//!   `providers.toml` enforces `fetch_mode = "opt_in_download"` and
//!   `default_enabled = false`, so the fetch gate refuses every request (zero transport
//!   calls) while the setting is off.
//! - **How:** `GET https://www.youtube.com/<channel>/live`. While the channel is live (or
//!   has a stream scheduled) that page is the watch page of the stream and its canonical
//!   link names the video; otherwise it is the channel page. No API key. Only
//!   `www.youtube.com` is fetched, and only for a reference that parses as one of the
//!   channel forms of [`channel_path`] (the reference never reaches a URL unchecked).
//! - Display references only (never stored).

use std::sync::Arc;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id.
pub const YOUTUBE: &str = "youtube";
/// Manifest source.
pub const YOUTUBE_TOML: &str = include_str!("provider.toml");
/// Site base.
pub const YOUTUBE_BASE: &str = "https://www.youtube.com";

/// Live state of a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveStatus {
    Live,
    Upcoming,
    Offline,
}

impl LiveStatus {
    /// `live`, `upcoming` or `offline`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Upcoming => "upcoming",
            Self::Offline => "offline",
        }
    }
}

/// What a channel's `/live` page says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePage {
    pub status: LiveStatus,
    /// The 11-character id of the live (or scheduled) video.
    pub video_id: Option<String>,
    pub title: Option<String>,
    pub channel: Option<String>,
}

fn is_handle(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('@') else {
        return false;
    };
    (3..=100).contains(&rest.chars().count())
        && rest
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn is_name(s: &str) -> bool {
    (1..=100).contains(&s.chars().count())
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn is_uc(s: &str) -> bool {
    s.len() == 24
        && s.starts_with("UC")
        && s[2..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_video_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `@handle`, `channel/UC…`, `c/name` or `user/name` from what the user typed (a handle,
/// with or without `@`, or a channel page link); `None` otherwise.
#[must_use]
pub fn channel_path(reference: &str) -> Option<String> {
    let s = reference.trim();
    if s.is_empty() || s.len() > 300 {
        return None;
    }
    let looks_like_link = s.contains('/') || s.split('@').next().is_some_and(|h| h.contains('.'));
    let path = if looks_like_link {
        let rest = s
            .strip_prefix("https://")
            .or_else(|| s.strip_prefix("http://"))
            .unwrap_or(s);
        let (host, tail) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.to_ascii_lowercase();
        if !matches!(
            host.as_str(),
            "youtube.com" | "www.youtube.com" | "m.youtube.com"
        ) {
            return None;
        }
        let tail = tail.split(['?', '#']).next().unwrap_or("");
        let parts: Vec<&str> = tail.split('/').filter(|p| !p.is_empty()).collect();
        let first = *parts.first()?;
        if first.starts_with('@') {
            first.to_owned()
        } else {
            parts.iter().take(2).copied().collect::<Vec<_>>().join("/")
        }
    } else if s.starts_with('@') {
        s.to_owned()
    } else {
        format!("@{s}")
    };
    is_channel_path(&path).then_some(path)
}

/// `true` for a normalized channel path (`@handle`, `channel/UC…`, `c/name`, `user/name`).
#[must_use]
pub fn is_channel_path(path: &str) -> bool {
    if is_handle(path) {
        return true;
    }
    match path.split_once('/') {
        Some(("channel", id)) => is_uc(id),
        Some(("c" | "user", name)) => is_name(name),
        _ => false,
    }
}

/// The text of the first `before…"` match.
fn between<'a>(text: &'a str, before: &str) -> Option<&'a str> {
    let start = text.find(before)? + before.len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// A JSON string body (`before` ends with the opening quote) with its escapes undone.
fn json_string(text: &str, before: &str) -> Option<String> {
    let start = text.find(before)? + before.len();
    let mut out = String::new();
    let mut chars = text[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(
                        char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('\u{fffd}'),
                    );
                }
                'n' => out.push(' '),
                other => out.push(other),
            },
            c => out.push(c),
        }
        if out.len() > 512 {
            return None;
        }
    }
    None
}

fn unescape_html(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty() && t.len() <= 300)
}

/// Status, video, title and channel name from the HTML of `<channel>/live` (pure).
#[must_use]
pub fn parse_live_page(html: &str) -> LivePage {
    let canonical = between(html, "<link rel=\"canonical\" href=\"").unwrap_or("");
    let video = canonical
        .split_once("v=")
        .map(|(_, v)| v.chars().take(11).collect::<String>())
        .filter(|v| is_video_id(v));
    let og_title =
        clean(between(html, "<meta property=\"og:title\" content=\"").map(unescape_html));
    let Some(video) = video else {
        return LivePage {
            status: LiveStatus::Offline,
            video_id: None,
            title: None,
            channel: og_title,
        };
    };
    let live = html.contains("\"isLiveNow\":true") || html.contains("\"isLive\":true");
    let upcoming = html.contains("\"isUpcoming\":true");
    let status = if live {
        LiveStatus::Live
    } else if upcoming {
        LiveStatus::Upcoming
    } else {
        LiveStatus::Offline
    };
    let title =
        clean(between(html, "<meta name=\"title\" content=\"").map(unescape_html)).or(og_title);
    let channel = clean(json_string(html, "\"ownerChannelName\":\""))
        .or_else(|| clean(between(html, "<link itemprop=\"name\" content=\"").map(unescape_html)));
    LivePage {
        video_id: (status != LiveStatus::Offline).then_some(video),
        status,
        title,
        channel,
    }
}

/// The live-page client (browser `User-Agent`).
#[derive(Debug, Clone)]
pub struct YouTubeLive {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl YouTubeLive {
    /// Client over the provider's registry gateway; `base` is [`YOUTUBE_BASE`] in
    /// production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// What the channel at `path` (a [`channel_path`] answer) is broadcasting now.
    ///
    /// # Errors
    /// [`ProviderError::InvalidConfig`] for a path that is not a channel form; gateway
    /// errors (`OptInRequired` while personal use is off).
    pub async fn live(&self, path: &str) -> Result<LivePage, ProviderError> {
        if !is_channel_path(path) {
            return Err(ProviderError::InvalidConfig("not a YouTube channel".into()));
        }
        let encoded: String = path
            .split('/')
            .map(|p| urlencoding_segment(p))
            .collect::<Vec<_>>()
            .join("/");
        let req = GatewayRequest::new(YOUTUBE, &format!("{}/{encoded}/live", self.base))?
            .with_user_agent(crate::personal::yahoo::BROWSER_USER_AGENT)?
            .with_idempotent(true);
        let body = self.gateway.get(&req).await?.body;
        Ok(parse_live_page(&String::from_utf8_lossy(&body)))
    }
}

/// Percent-encodes a path segment except `@` and the unreserved characters.
fn urlencoding_segment(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'@' | b'.' | b'_' | b'-' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn channel_forms() {
        assert_eq!(channel_path("@SkyNews").as_deref(), Some("@SkyNews"));
        assert_eq!(channel_path("SkyNews").as_deref(), Some("@SkyNews"));
        assert_eq!(
            channel_path("https://www.youtube.com/@SkyNews/streams").as_deref(),
            Some("@SkyNews")
        );
        assert_eq!(
            channel_path("youtube.com/channel/UCoMdktPbSTixAyNGwb-UYkQ").as_deref(),
            Some("channel/UCoMdktPbSTixAyNGwb-UYkQ")
        );
        assert_eq!(
            channel_path("https://m.youtube.com/c/Foo").as_deref(),
            Some("c/Foo")
        );
        assert_eq!(channel_path("https://evil.example/@x"), None);
        assert_eq!(channel_path("@a"), None);
        assert_eq!(
            channel_path("https://www.youtube.com/watch?v=abcdefghijk"),
            None
        );
        assert_eq!(channel_path("@a/../b"), None);
        assert!(is_channel_path("channel/UCoMdktPbSTixAyNGwb-UYkQ"));
        assert!(!is_channel_path("c/../x"));
    }

    #[test]
    fn live_and_offline_pages() {
        // Synthetic shapes (never a vendor capture).
        let live = r#"<html><link rel="canonical" href="https://www.youtube.com/watch?v=Ab3_dEf-hIj">
          <meta name="title" content="Sky News Live &amp; more">
          <script>{"isLiveNow":true,"ownerChannelName":"Sky News é"}</script>"#;
        let p = parse_live_page(live);
        assert_eq!(p.status, LiveStatus::Live);
        assert_eq!(p.video_id.as_deref(), Some("Ab3_dEf-hIj"));
        assert_eq!(p.title.as_deref(), Some("Sky News Live & more"));
        assert_eq!(p.channel.as_deref(), Some("Sky News é"));
        let off = r#"<link rel="canonical" href="https://www.youtube.com/@SkyNews"><meta property="og:title" content="Sky News">"#;
        let p = parse_live_page(off);
        assert_eq!(p.status, LiveStatus::Offline);
        assert_eq!(p.video_id, None);
        assert_eq!(p.channel.as_deref(), Some("Sky News"));
        let ended = r#"<link rel="canonical" href="https://www.youtube.com/watch?v=Ab3_dEf-hIj">"#;
        assert_eq!(parse_live_page(ended).video_id, None);
    }
}
