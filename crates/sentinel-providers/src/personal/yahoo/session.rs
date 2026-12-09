//! Anonymous Yahoo Finance cookie + crumb session (ported from PersonalBB `yahoo.py`).
//!
//! - Fetches an anonymous `A3=...` cookie from `https://fc.yahoo.com/` (which normally
//!   answers HTTP 404 with a `Set-Cookie: A3=...` header).
//! - Exchanges that cookie for a session crumb at `/v1/test/getcrumb`.
//! - Holds `(cookie, crumb, fetched_at)` in memory only for [`CRUMB_TTL_SECS`] (1 hour),
//!   never persisted to disk and never logged (Rule S5).
//! - All requests flow through [`HttpGateway`], so opt-in gating (`FetchGate`), rate
//!   limiting, timeouts, admission caps and circuit breaking (SPEC-0028) apply uniformly.

use std::sync::Arc;

use jiff::Timestamp;
use tokio::sync::Mutex;

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::official::clock::Clock;

const PROVIDER: &str = "yahoo";

/// In-memory session lifetime in seconds (matching PersonalBB's `CRUMB_TTL = 3600`).
pub const CRUMB_TTL_SECS: i64 = 3_600;

/// Maximum accepted crumb length (PersonalBB guard: reject HTML/error pages).
const MAX_CRUMB_LEN: usize = 64;

/// Default cookie bootstrap URL.
pub const DEFAULT_COOKIE_URL: &str = "https://fc.yahoo.com/";

/// Cached anonymous session. Never serialized or logged.
#[derive(Clone)]
pub struct YahooSession {
    /// Anonymous `A3=...` cookie pair (sent via `Cookie` header).
    pub(crate) cookie: SecretString,
    /// Session crumb token (sent as `crumb` query parameter).
    pub(crate) crumb: String,
    /// When the session was acquired (injectable clock).
    pub(crate) fetched_at: Timestamp,
}

impl std::fmt::Debug for YahooSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YahooSession")
            .field("cookie", &"[REDACTED]")
            .field("crumb", &"[REDACTED]")
            .field("fetched_at", &self.fetched_at)
            .finish()
    }
}

/// Manages the in-memory anonymous cookie + crumb session behind an async mutex.
pub(crate) struct SessionManager {
    cookie_url: String,
    crumb_url: String,
    user_agent: String,
    state: Mutex<Option<YahooSession>>,
}

impl SessionManager {
    pub(crate) fn new(cookie_url: String, base_url: &str, user_agent: String) -> Self {
        let crumb_url = format!("{}/v1/test/getcrumb", base_url.trim_end_matches('/'));
        Self {
            cookie_url,
            crumb_url,
            user_agent,
            state: Mutex::new(None),
        }
    }

    /// Returns a valid cached session, or fetches a fresh one if absent, expired, or `force_refresh`.
    pub(crate) async fn get_or_refresh(
        &self,
        gateway: &HttpGateway,
        clock: &Arc<dyn Clock>,
        force_refresh: bool,
    ) -> Result<YahooSession, ProviderError> {
        let mut guard = self.state.lock().await;
        let now = clock.now();
        if !force_refresh {
            if let Some(sess) = guard.as_ref() {
                let age = now.as_second().saturating_sub(sess.fetched_at.as_second());
                if (0..=CRUMB_TTL_SECS).contains(&age) {
                    return Ok(sess.clone());
                }
            }
        }
        let fresh = self.fetch_session(gateway, clock).await?;
        *guard = Some(fresh.clone());
        Ok(fresh)
    }

    /// Clears the cached session (e.g. on explicit reset).
    pub(crate) async fn invalidate(&self) {
        let mut guard = self.state.lock().await;
        *guard = None;
    }

    async fn fetch_session(
        &self,
        gateway: &HttpGateway,
        clock: &Arc<dyn Clock>,
    ) -> Result<YahooSession, ProviderError> {
        let cookie_req =
            GatewayRequest::new(PROVIDER, &self.cookie_url)?.with_user_agent(&self.user_agent)?;
        // fc.yahoo.com normally answers 404 with `Set-Cookie: A3=...`.
        let (_resp, set_cookies) = gateway.get_with_cookies(&cookie_req, &[200, 404]).await?;
        let cookie = extract_a3_cookie(&set_cookies).ok_or_else(|| {
            ProviderError::parse(
                PROVIDER,
                "yahoo did not issue an A3 session cookie — endpoint may have changed",
            )
        })?;

        let crumb_req = GatewayRequest::new(PROVIDER, &self.crumb_url)?
            .with_user_agent(&self.user_agent)?
            .with_auth(Auth::Header {
                name: "Cookie",
                value: SecretString::new(&cookie),
            })
            .with_idempotent(false);
        let crumb_resp = gateway.get(&crumb_req).await?;
        let crumb = parse_crumb(&crumb_resp.body)?;
        Ok(YahooSession {
            cookie: SecretString::new(cookie),
            crumb,
            fetched_at: clock.now(),
        })
    }
}

/// Extracts the `A3=...` cookie pair (before the first `;`) from `Set-Cookie` headers.
pub(crate) fn extract_a3_cookie(headers: &[String]) -> Option<String> {
    for raw in headers {
        let pair = raw.split(';').next().unwrap_or("").trim();
        if pair.starts_with("A3=") && pair.len() > 3 {
            return Some(pair.to_owned());
        }
    }
    None
}

/// Validates a plain-text crumb response (non-empty, <= 64 ASCII non-whitespace chars, no `<`).
pub(crate) fn parse_crumb(body: &[u8]) -> Result<String, ProviderError> {
    let text = std::str::from_utf8(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "yahoo crumb is not valid UTF-8"))?
        .trim();
    if text.is_empty()
        || text.len() > MAX_CRUMB_LEN
        || text.contains('<')
        || text.bytes().any(|b| !(0x21..=0x7e).contains(&b))
    {
        return Err(ProviderError::parse(
            PROVIDER,
            "yahoo returned an invalid session crumb — endpoint may have changed",
        ));
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn extracts_a3_cookie_and_validates_crumb() {
        let headers = vec![
            "B=abc123; Domain=.yahoo.com; Path=/".to_owned(),
            "A3=d=AQABBBCCDD; Expires=Wed, 01 Jan 2028 00:00:00 GMT; Path=/".to_owned(),
        ];
        assert_eq!(
            extract_a3_cookie(&headers).as_deref(),
            Some("A3=d=AQABBBCCDD")
        );
        assert_eq!(extract_a3_cookie(&["B=1".to_owned()]), None);

        assert_eq!(parse_crumb(b"abcDEF123.xyz\n").unwrap(), "abcDEF123.xyz");
        assert!(parse_crumb(b"").is_err());
        assert!(parse_crumb(b"<html>blocked</html>").is_err());
        assert!(parse_crumb(b"bad crumb with spaces").is_err());
        assert!(parse_crumb("a".repeat(65).as_bytes()).is_err());
    }
}
