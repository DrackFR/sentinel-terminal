use super::{redact_text, redact_url, SecretString, KEYED_PARAMS, REDACTED};

const S: &str = "S3cr3tT0kenValue";
const JWT: &str =
    "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";

fn assert_equivalent(input: &str, known: &[&SecretString]) {
    assert_eq!(
        redact_text(input, known),
        reference_impl::redact_text(input, known),
        "redact_text input {input:?} known {:?}",
        known.iter().map(|k| k.expose()).collect::<Vec<_>>()
    );
    assert_eq!(
        redact_url(input),
        reference_impl::redact_url(input),
        "redact_url input {input:?}"
    );
}

#[test]
#[allow(clippy::expect_used)]
fn matches_reference_on_existing_vectors() {
    use crate::http::{Auth, GatewayRequest};

    // SPEC-0028 §4.2.9 integration vectors in tests/redaction.rs.
    for key in KEYED_PARAMS
        .into_iter()
        .chain(["UserID", "X-Amz-Signature", "APIKEY", "Token"])
    {
        assert_equivalent(
            &format!("https://x.test/v1/data?series=GDP&{key}={S}&n=2"),
            &[],
        );
    }
    for input in [
        "",
        "https://x.test/a?monkey=1&keyword=2&tokens=3&n=4",
        "https://x.test/path/token/key",
        "plain text",
        "https://x.test/a?series_key_id=7",
        "https://x.test:8443/a",
        "0123456789abcdef0123456789abcdef",
        "key sb_publishable_abcdefgh end",
        "https://x.test/?token=abc&n=1 Bearer tok",
        "São Paulo ?token=ação&x=1 café",
    ] {
        assert_equivalent(input, &[]);
    }
    let opaque = "Zq".repeat(20);
    for input in [
        format!("https://x.test/?token={S}"),
        format!("https://x.test/?a=1;api_key={S}#frag"),
        format!("https://x.test/cb#access_token={S}&state=ok"),
        format!("https://x.test/?token={S}&apikey={S}2&token={S}3"),
        format!("https://user:{S}@x.test/a?n=1"),
        format!("GET /api/x?symbol=PETR4&api_key={S} HTTP/1.1"),
        format!("GET /x?UserID={S}&n=1"),
        format!("Host: x.test\nX-Api-Key: {S}\nCookie: sid={S}\n"),
        format!("session {JWT} ok"),
        format!("Authorization: Bearer {S}"),
        format!("bearer {S}"),
        format!("t {opaque} u"),
        format!("/{opaque}"),
        format!(r#"{{"client_secret": "{S}", "n": 1}}"#),
        format!("https://u:{S}@x.test/?token={S} Bearer {S}"),
        format!("[connect] https://u:{S}@x.test/?token={S} Bearer {S}"),
        format!("invalid topic: https://u:{S}@x.test/?token={S} Bearer {S}"),
    ] {
        assert_equivalent(&input, &[]);
    }
    assert_equivalent(&format!("saw {S} here"), &[&SecretString::new(S)]);
    assert_equivalent(
        "nothing to hide",
        &[&SecretString::new(""), &SecretString::new("zz")],
    );
    let request = GatewayRequest::new("demo", &format!("https://u:{S}@x.test/p?apikey={S}#frag"))
        .expect("valid test URL")
        .with_auth(Auth::Query {
            name: "api_key",
            value: SecretString::new(S),
        });
    assert_equivalent(request.resolved_url().as_str(), &[]);
    let once = reference_impl::redact_text("https://x.test/?token=abc&n=1 Bearer tok", &[]);
    assert_equivalent(&once, &[]);

    // The exact shape `providers_bench::redact_4k` measures (many ':' that are not
    // header names, the hot path of the colon scan), cut at several odd lengths.
    let mut bench = String::new();
    for i in 0..40 {
        bench.push_str(&format!(
            "attempt {i}: GET https://x.test/v1/data?series=GDP&api_key={S}              failed: connection reset; Authorization: Bearer abc{i}
"
        ));
    }
    let secret = SecretString::new(S);
    for len in [4096, 4095, 2049, 777, 151, 1] {
        let cut = bench.get(..len).unwrap_or(&bench);
        assert_equivalent(cut, &[&secret]);
        assert_equivalent(cut, &[]);
    }
}

#[test]
fn matches_reference_on_generated_inputs() {
    let fragments = [
        "",
        "é 中 🛰️",
        "https://user:ação@x.test",
        "http://:pw@x.test:8443/",
        "https://user:[REDACTED]@x.test/",
        "GET /api?a=1",
        "?monkey=ok&tokens=visible",
        "https://x.test/path/key",
        "AuThOrIzAtIoN:\tBearer session-value",
        "X-Api-Key:  active Cookie: inner\r\n",
        "Set-Cookie: a=b\n",
        "ApiKey: [REDACTED]\n",
        "_cookie: visible",
        "bearer  abcd,",
        "Basic dGVzdDp0ZXN0;",
        "Bearer [REDACTED]",
        "Basic\tvisible",
        "Bearer Bearer second",
        r#"{"PaSsWoRd" : "éé", "token":"a\"b"}"#,
        r#""token"token":"shared-quote""#,
        r#""token"password":"shared-quote""#,
        r#""secret":"unfinished\"#,
        r#""api_key":""#,
        r#""apikey":"[REDACTED]""#,
        r#""client_secret"
: "secret""#,
        JWT,
        "eyJx.y.",
        "eyJx.eyJy.zz.tail",
        "sb_publishable_abcdefgh",
        "sb_1234567",
        "-sb_abcdefgh",
        "abcdef0123456789abcdef01",
        "abcdef0123456789abcdef0",
        "ZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZq",
        "/ZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZqZq",
        REDACTED,
        "abcabc",
        S,
    ];
    let boundaries = ["", " ", "\r\n", "é", "中", "🙂", ".", ":", "\"", "\0", "/"];
    let separators = ['?', '&', ';', '#'];
    let values = ["v", "méu🙂", "", REDACTED, "user:pw@example.test", S];
    let secrets = [
        "", S, "abc", "abcabc", "é", "中", "REDACTED", REDACTED, ": ",
    ]
    .map(SecretString::new);
    let mut seed = 0x28_4a_13_u64;
    let mut choose = |count: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % count as u64) as usize
    };
    for _ in 0..20_000 {
        let mut input = String::new();
        for i in 0..choose(19) {
            if i > 0 {
                input.push_str(boundaries[choose(boundaries.len())]);
            }
            if choose(4) == 0 {
                let key = KEYED_PARAMS[choose(KEYED_PARAMS.len())];
                input.push(separators[choose(separators.len())]);
                if choose(2) == 0 {
                    input.push_str(&key.to_ascii_uppercase());
                } else {
                    input.push_str(key);
                }
                input.push('=');
                input.push_str(values[choose(values.len())]);
            } else {
                input.push_str(fragments[choose(fragments.len())]);
            }
        }
        let known: Vec<_> = (0..choose(5))
            .map(|_| &secrets[choose(secrets.len())])
            .collect();
        assert_equivalent(&input, &known);
        // The two rewritten passes, compared directly on the raw input: inside
        // `redact_text` earlier passes rewrite much of what they would see.
        assert_eq!(
            super::mask_header_lines(&input),
            reference_impl::mask_header_lines(&input),
            "mask_header_lines input {input:?}"
        );
        assert_eq!(
            super::mask_json_values(&input),
            reference_impl::mask_json_values(&input),
            "mask_json_values input {input:?}"
        );
    }
}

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

// Pre-optimization implementation (origin/main before PR #61), kept permanently as
// an independent differential oracle for the S5-critical redaction passes. It is
// frozen: a perf-only change to redact.rs must keep matching it byte for byte. An
// intentional change to redaction behaviour (a SPEC-0028 amendment) must update
// this copy in the same PR, in the same way, and say so in the PR body. Never
// edit only this copy to make a failing comparison pass.
mod reference_impl {
    use super::{SecretString, REDACTED};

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

    pub(super) fn mask_header_lines(s: &str) -> String {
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

    pub(super) fn mask_json_values(s: &str) -> String {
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
}
