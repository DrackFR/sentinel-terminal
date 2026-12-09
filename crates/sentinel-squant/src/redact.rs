//! Secret redaction for worker log lines and `Debug` output (Rule S5).

use std::fmt;

/// Maximum length of one forwarded log line (`JobEvent::Log`).
pub const MAX_LOG_LINE_BYTES: usize = 4 * 1024;
const REDACTED: &str = "[REDACTED]";

/// A secret string whose `Debug`/`Display` print `[REDACTED]`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    /// Wraps a secret.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Exposes the secret for the single call that must use it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

/// Keywords whose following `=`/`:` value is replaced (case-insensitive).
const KEYWORDS: [&str; 8] = [
    "api_key",
    "apikey",
    "api-key",
    "token",
    "secret",
    "password",
    "authorization",
    "bearer",
];

/// Redacts known secrets and `keyword=value` / `Bearer value` patterns, then truncates the
/// line to [`MAX_LOG_LINE_BYTES`] on a character boundary.
#[must_use]
pub fn redact_line(line: &str, known_secrets: &[&str]) -> String {
    let mut out = line.to_owned();
    for secret in known_secrets {
        if secret.len() >= 8 && out.contains(secret) {
            out = out.replace(secret, REDACTED);
        }
    }
    out = redact_keywords(&out);
    truncate(out, MAX_LOG_LINE_BYTES)
}

fn redact_keywords(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let bytes = line.as_bytes();
    let mut cut: Vec<(usize, usize)> = Vec::new();
    for keyword in KEYWORDS {
        let mut from = 0;
        while let Some(pos) = lower.get(from..).and_then(|s| s.find(keyword)) {
            let mut i = from + pos + keyword.len();
            from = i;
            // Skip separators: spaces, quotes, `=` or `:`.
            let mut saw_sep = keyword == "bearer";
            while i < bytes.len() && matches!(bytes[i], b' ' | b'"' | b'\'' | b'=' | b':') {
                saw_sep |= matches!(bytes[i], b'=' | b':') || keyword == "bearer";
                i += 1;
            }
            if !saw_sep {
                continue;
            }
            let start = i;
            while i < bytes.len()
                && !matches!(bytes[i], b' ' | b'"' | b'\'' | b',' | b';' | b'&' | b'}')
            {
                i += 1;
            }
            if i > start {
                cut.push((start, i));
            }
            from = i.max(from);
        }
    }
    if cut.is_empty() {
        return line.to_owned();
    }
    cut.sort_unstable();
    let mut out = String::with_capacity(line.len());
    let mut last = 0;
    for (start, end) in cut {
        if start < last {
            continue;
        }
        out.push_str(line.get(last..start).unwrap_or(""));
        out.push_str(REDACTED);
        last = end;
    }
    out.push_str(line.get(last..).unwrap_or(""));
    out
}

fn truncate(mut s: String, max: usize) -> String {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_keywords_are_redacted() {
        let nonce = "a".repeat(64);
        let line = format!("nonce {nonce} API_KEY=sk-live-123 token: abc Bearer xyz ok");
        let out = redact_line(&line, &[&nonce]);
        assert!(!out.contains(&nonce));
        assert!(!out.contains("sk-live-123"));
        assert!(!out.contains("abc"));
        assert!(!out.contains("xyz"));
        assert!(out.ends_with(" ok"));
        assert_eq!(format!("{:?}", SecretString::new("s3cr3t")), "[REDACTED]");
    }

    #[test]
    fn plain_lines_and_truncation() {
        assert_eq!(redact_line("tokenizer ready", &[]), "tokenizer ready");
        let long = "é".repeat(5_000);
        let out = redact_line(&long, &[]);
        assert!(out.len() <= MAX_LOG_LINE_BYTES);
    }
}
