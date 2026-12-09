//! Secret-aware redaction of URLs and free text (SPEC-0028 §4.2.9, Rule S5).
//!
//! Pure, allocation-light scanners over ASCII delimiters (no regex dependency). Every
//! pass only cuts the input at ASCII byte positions, so multi-byte UTF-8 text is never
//! split.
//!
//! * [`redact_url`] masks keyed query/fragment parameters and the userinfo password.
//! * [`redact_text`] applies the registered secret values, then [`redact_url`], then the
//!   credential patterns (bearer/basic tokens, auth header lines, JSON-ish keys, JWTs,
//!   `sb_` keys, long hex runs and long opaque runs that are not path segments).
//!
//! `loggable_url` (strip the whole query) stays the stricter default for tracing;
//! these functions guard every `ProviderError` `Display` and every report string.

use super::secret::{SecretString, REDACTED};

/// Query/fragment parameter names whose value is masked (case-insensitive, whole name).
pub const KEYED_PARAMS: [&str; 32] = [
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "auth",
    "auth_token",
    "authtoken",
    "session",
    "sessionid",
    "session_id",
    "jwt",
    "apikey",
    "api_key",
    "api-key",
    "x-api-key",
    "key",
    "app_key",
    "appkey",
    "appid",
    "client_secret",
    "password",
    "passwd",
    "pwd",
    "pass",
    "secret",
    "sig",
    "signature",
    "x-amz-signature",
    "x-amz-credential",
    "x-amz-security-token",
    "userid",
    "registrationkey",
];

/// Header names whose whole value is masked on a `name: value` line.
const HEADER_NAMES: [&str; 5] = [
    "set-cookie",
    "authorization",
    "x-api-key",
    "apikey",
    "cookie",
];

/// JSON-ish keys whose string value is masked.
const JSON_KEYS: [&str; 6] = [
    "api_key",
    "apikey",
    "token",
    "secret",
    "password",
    "client_secret",
];

/// Minimum length of a masked hex run.
const HEX_RUN: usize = 24;
/// Minimum length of a masked opaque run.
const OPAQUE_RUN: usize = 40;
/// Minimum characters after `sb_` for a masked key.
const SB_KEY_MIN: usize = 8;

/// Masks keyed query/fragment parameters and the userinfo password of every URL in `s`.
#[must_use]
pub fn redact_url(s: &str) -> String {
    let s = mask_userinfo(s);
    mask_keyed_params(&s)
}

/// [`redact_url`] plus the credential patterns and every registered secret value.
/// An empty secret masks nothing.
#[must_use]
pub fn redact_text(s: &str, known: &[&SecretString]) -> String {
    let mut out = mask_known(s, known);
    out = redact_url(&out);
    out = mask_header_lines(&out);
    out = mask_scheme_tokens(&out);
    out = mask_json_values(&out);
    out = mask_jwts(&out);
    out = mask_sb_keys(&out);
    out = mask_runs(&out, is_hex, HEX_RUN, false);
    mask_runs(&out, is_opaque, OPAQUE_RUN, true)
}

/// Replaces the given sorted, non-overlapping byte ranges with [`REDACTED`].
fn splice(s: &str, ranges: &[(usize, usize)]) -> String {
    if ranges.is_empty() {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len() + ranges.len() * REDACTED.len());
    let mut at = 0;
    for &(start, end) in ranges {
        if start < at || end < start || end > s.len() {
            continue;
        }
        out.push_str(s.get(at..start).unwrap_or_default());
        out.push_str(REDACTED);
        at = end;
    }
    out.push_str(s.get(at..).unwrap_or_default());
    out
}

fn mask_known(s: &str, known: &[&SecretString]) -> String {
    let mut out = s.to_owned();
    for secret in known {
        let value = secret.expose();
        if !value.is_empty() && out.contains(value) {
            out = out.replace(value, REDACTED);
        }
    }
    out
}

fn mask_userinfo(s: &str) -> String {
    let b = s.as_bytes();
    let mut ranges = Vec::new();
    let mut from = 0;
    while let Some(pos) = s.get(from..).and_then(|t| t.find("://")) {
        let auth_start = from + pos + 3;
        let auth_end = b
            .iter()
            .skip(auth_start)
            .position(|&c| matches!(c, b'/' | b'?' | b'#') || c.is_ascii_whitespace())
            .map_or(b.len(), |p| auth_start + p);
        if let Some(at) = s.get(auth_start..auth_end).and_then(|a| a.rfind('@')) {
            let userinfo_end = auth_start + at;
            if let Some(colon) = s.get(auth_start..userinfo_end).and_then(|u| u.find(':')) {
                let pw_start = auth_start + colon + 1;
                if pw_start < userinfo_end && s.get(pw_start..userinfo_end) != Some(REDACTED) {
                    ranges.push((pw_start, userinfo_end));
                }
            }
        }
        from = auth_end.max(auth_start);
    }
    splice(s, &ranges)
}

fn is_value_end(c: u8) -> bool {
    matches!(c, b'&' | b';' | b'#') || c.is_ascii_whitespace()
}

fn mask_keyed_params(s: &str) -> String {
    let b = s.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < b.len() {
        // `?`, `&` and `;` per §4.2.9; `#` too, so fragment parameters
        // (`#access_token=`) are masked as well.
        if !matches!(b[i], b'?' | b'&' | b';' | b'#') {
            i += 1;
            continue;
        }
        let name_start = i + 1;
        let mut j = name_start;
        while j < b.len() && b[j] != b'=' && !is_value_end(b[j]) && b[j] != b'?' {
            j += 1;
        }
        if j >= b.len() || b[j] != b'=' {
            i = j.max(i + 1);
            continue;
        }
        let name = s.get(name_start..j).unwrap_or_default();
        let value_start = j + 1;
        let mut k = value_start;
        while k < b.len() && !is_value_end(b[k]) {
            k += 1;
        }
        if KEYED_PARAMS.iter().any(|p| p.eq_ignore_ascii_case(name))
            && k > value_start
            && s.get(value_start..k) != Some(REDACTED)
        {
            ranges.push((value_start, k));
        }
        i = k;
    }
    splice(s, &ranges)
}

/// Case-insensitive ASCII search starting at `from`.
fn find_ci(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len())
        .find(|&i| hay[i..i + needle.len()].eq_ignore_ascii_case(needle))
}

fn word_boundary_before(b: &[u8], i: usize) -> bool {
    i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b'_')
}

fn mask_header_lines(s: &str) -> String {
    let b = s.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for name in HEADER_NAMES {
        let needle = format!("{name}:");
        let mut from = 0;
        while let Some(i) = find_ci(b, needle.as_bytes(), from) {
            from = i + needle.len();
            if !word_boundary_before(b, i) {
                continue;
            }
            let mut v = from;
            while v < b.len() && (b[v] == b' ' || b[v] == b'\t') {
                v += 1;
            }
            let end = b
                .iter()
                .skip(v)
                .position(|&c| c == b'\r' || c == b'\n')
                .map_or(b.len(), |p| v + p);
            if end > v && s.get(v..end) != Some(REDACTED) {
                ranges.push((v, end));
            }
        }
    }
    merge(&mut ranges);
    splice(s, &ranges)
}

fn is_token_end(c: u8) -> bool {
    c.is_ascii_whitespace() || matches!(c, b'"' | b'\'' | b',' | b';')
}

fn mask_scheme_tokens(s: &str) -> String {
    let b = s.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for scheme in ["bearer", "basic"] {
        let mut from = 0;
        while let Some(i) = find_ci(b, scheme.as_bytes(), from) {
            from = i + scheme.len();
            if !word_boundary_before(b, i) {
                continue;
            }
            let mut v = from;
            let spaces = b.iter().skip(v).take_while(|&&c| c == b' ').count();
            if spaces == 0 {
                continue;
            }
            v += spaces;
            let end = b
                .iter()
                .skip(v)
                .position(|&c| is_token_end(c))
                .map_or(b.len(), |p| v + p);
            if end > v && s.get(v..end) != Some(REDACTED) {
                ranges.push((v, end));
            }
        }
    }
    merge(&mut ranges);
    splice(s, &ranges)
}

fn mask_json_values(s: &str) -> String {
    let b = s.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for key in JSON_KEYS {
        let needle = format!("\"{key}\"");
        let mut from = 0;
        while let Some(i) = find_ci(b, needle.as_bytes(), from) {
            from = i + needle.len();
            let mut v = from;
            while v < b.len() && b[v].is_ascii_whitespace() {
                v += 1;
            }
            if v >= b.len() || b[v] != b':' {
                continue;
            }
            v += 1;
            while v < b.len() && b[v].is_ascii_whitespace() {
                v += 1;
            }
            if v >= b.len() || b[v] != b'"' {
                continue;
            }
            let start = v + 1;
            let mut end = start;
            while end < b.len() && b[end] != b'"' {
                end += if b[end] == b'\\' { 2 } else { 1 };
            }
            let end = end.min(b.len());
            if end > start && s.get(start..end) != Some(REDACTED) {
                ranges.push((start, end));
            }
        }
    }
    merge(&mut ranges);
    splice(s, &ranges)
}

fn is_b64url(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

fn mask_jwts(s: &str) -> String {
    let b = s.as_bytes();
    let mut ranges = Vec::new();
    let mut from = 0;
    while let Some(i) = s.get(from..).and_then(|t| t.find("eyJ")).map(|p| from + p) {
        // Three base64url segments separated by dots.
        let mut end = i;
        let mut segments = 0;
        loop {
            let seg = b.iter().skip(end).take_while(|&&c| is_b64url(c)).count();
            if seg == 0 {
                break;
            }
            end += seg;
            segments += 1;
            if segments == 3 || end >= b.len() || b[end] != b'.' {
                break;
            }
            end += 1;
        }
        if segments == 3 {
            ranges.push((i, end));
            from = end;
        } else {
            from = i + 3;
        }
    }
    splice(s, &ranges)
}

fn mask_sb_keys(s: &str) -> String {
    let b = s.as_bytes();
    let mut ranges = Vec::new();
    let mut from = 0;
    while let Some(i) = s.get(from..).and_then(|t| t.find("sb_")).map(|p| from + p) {
        let tail = b.iter().skip(i + 3).take_while(|&&c| is_b64url(c)).count();
        if word_boundary_before(b, i) && tail >= SB_KEY_MIN {
            ranges.push((i, i + 3 + tail));
        }
        from = i + 3 + tail;
    }
    splice(s, &ranges)
}

fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

fn is_opaque(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'+' | b'/' | b'=')
}

/// Masks maximal runs of `class` of at least `min` bytes. With `skip_paths`, a run that
/// starts with `/` or right after `/` is a path segment and is kept.
fn mask_runs(s: &str, class: fn(u8) -> bool, min: usize, skip_paths: bool) -> String {
    let b = s.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !class(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && class(b[i]) {
            i += 1;
        }
        let is_path = skip_paths && (b[start] == b'/' || (start > 0 && b[start - 1] == b'/'));
        if i - start >= min && !is_path {
            ranges.push((start, i));
        }
    }
    splice(s, &ranges)
}

/// Sorts and merges overlapping ranges.
fn merge(ranges: &mut Vec<(usize, usize)>) {
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for &(s, e) in ranges.iter() {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    *ranges = merged;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_marker_is_never_re_masked() {
        let once = redact_text("https://x.test/?token=abc&n=1 Bearer tok", &[]);
        assert_eq!(redact_text(&once, &[]), once);
    }

    #[test]
    fn utf8_text_is_never_split() {
        let s = "São Paulo ?token=ação&x=1 café";
        assert_eq!(redact_url(s), "São Paulo ?token=[REDACTED]&x=1 café");
    }
}
