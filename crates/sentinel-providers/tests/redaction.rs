//! Rule S5: BYOK secrets never reach logs. A single test owns the process-global
//! `tracing` subscriber so callsite interest caching cannot make it flaky.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use sentinel_core::{DataHubTopic, DataProvider, Figi, ProviderRequest, SeriesId};
use sentinel_providers::brapi::{Brapi, BrapiConfig, BrapiInterval};
use sentinel_providers::http::{RawResponse, ScriptedTransport, SecretString};
use sentinel_providers::official::fred_alfred::FredAlfred;
use tracing_subscriber::fmt::MakeWriter;

const BRAPI_TOKEN: &str = "BRAPI-TOKEN-do-not-leak-7731";
const FRED_KEY: &str = "FRED-KEY-do-not-leak-9917";

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Capture;
    fn make_writer(&'a self) -> Capture {
        self.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn logs_captured_during_real_fetches_never_contain_secrets() {
    let cap = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(cap.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    // Brapi (Bearer header) with a 429 to exercise the warn path.
    let figi = Figi::parse(FIGI_PETR4).unwrap();
    let t = ScriptedTransport::new();
    t.push(RawResponse {
        status: 429,
        retry_after: None,
        body: vec![],
    });
    t.push(RawResponse::ok(fixture("brapi_petr4_1d.json")));
    let mut symbols = HashMap::new();
    symbols.insert(figi.clone(), "PETR4".to_owned());
    let brapi = Brapi::new(
        gateway(&t),
        SecretString::new(BRAPI_TOKEN),
        BrapiConfig {
            base_url: "https://example.invalid/api/quote".into(),
            interval: BrapiInterval::Day1,
            monthly_budget: 10,
        },
        symbols,
    )
    .unwrap();
    let resolver = StubResolver::default().with("brapi", "PETR4", FIGI_PETR4);
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: None,
        end: None,
    };
    brapi.fetch(&req, &resolver).await.unwrap();

    // FRED (query-string api_key).
    let t2 = ScriptedTransport::new();
    t2.push(RawResponse::ok(fixture("fred_cpiaucsl_alfred.json")));
    let fred = FredAlfred::with_url(
        gateway(&t2),
        SecretString::new(FRED_KEY),
        "https://example.invalid/fred/series/observations",
    )
    .unwrap();
    let fred_req = ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new("fred.CPIAUCSL").unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: None,
        end: None,
    };
    let q = fred.transform_query(&fred_req).unwrap();
    fred.extract_raw(&q).await.unwrap();

    // Both tokens did reach their transports...
    assert!(t2.requests()[0].url.as_str().contains(FRED_KEY));
    assert!(matches!(
        &t.requests()[0].auth,
        sentinel_providers::http::Auth::Bearer(_)
    ));

    // ...but never the logs.
    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("http response"),
        "expected debug logs: {logs}"
    );
    assert!(logs.contains("429"), "expected the 429 warning: {logs}");
    assert!(
        logs.contains("brapi") && logs.contains("fred_alfred"),
        "{logs}"
    );
    for secret in [BRAPI_TOKEN, FRED_KEY] {
        assert!(!logs.contains(secret), "secret leaked into logs: {logs}");
    }
    assert!(!logs.contains("api_key"), "query key leaked: {logs}");
    assert!(
        !logs.to_lowercase().contains("bearer"),
        "auth header leaked: {logs}"
    );
}

// ------------------------------------------------------------------ SPEC-0028 §4.2.9

mod vectors {
    use std::time::Duration;

    use sentinel_core::{CoreError, ProviderId};
    use sentinel_providers::http::{
        redact_text, redact_url, Auth, GatewayRequest, SecretString, TransportKind, REDACTED,
    };
    use sentinel_providers::{FetchMode, ProviderError};

    /// §4.2.9 normative secret.
    const S: &str = "S3cr3tT0kenValue";

    #[test]
    fn redact_keyed_params_masked() {
        // Row 1.
        for n in [
            "token",
            "apikey",
            "api_key",
            "key",
            "access_token",
            "password",
            "secret",
            "sig",
            "UserID",
            "registrationkey",
            "X-Amz-Signature",
            "client_secret",
            "APIKEY",
            "Token",
        ] {
            assert_eq!(
                redact_url(&format!("https://x.test/v1/data?series=GDP&{n}={S}&n=2")),
                format!("https://x.test/v1/data?series=GDP&{n}={REDACTED}&n=2"),
                "{n}"
            );
        }
    }

    #[test]
    fn redact_first_param_semicolon_fragment() {
        // Rows 2-3.
        assert_eq!(
            redact_url(&format!("https://x.test/?token={S}")),
            format!("https://x.test/?token={REDACTED}")
        );
        assert_eq!(
            redact_url(&format!("https://x.test/?a=1;api_key={S}#frag")),
            format!("https://x.test/?a=1;api_key={REDACTED}#frag")
        );
        // Extension: a keyed fragment parameter is masked too.
        assert_eq!(
            redact_url(&format!("https://x.test/cb#access_token={S}&state=ok")),
            format!("https://x.test/cb#access_token={REDACTED}&state=ok")
        );
    }

    #[test]
    fn redact_every_occurrence() {
        // Row 4.
        let out = redact_url(&format!("https://x.test/?token={S}&apikey={S}2&token={S}3"));
        assert!(!out.contains(S), "{out}");
        assert_eq!(out.matches(REDACTED).count(), 3, "{out}");
    }

    #[test]
    fn redact_lookalikes_kept() {
        // Row 5.
        for s in [
            "https://x.test/a?monkey=1&keyword=2&tokens=3&n=4",
            "https://x.test/path/token/key",
            "plain text",
            "https://x.test/a?series_key_id=7",
            "",
        ] {
            assert_eq!(redact_url(s), s);
            assert_eq!(redact_text(s, &[]), s);
        }
    }

    #[test]
    fn redact_userinfo_password() {
        // Rows 6-7.
        assert_eq!(
            redact_url(&format!("https://user:{S}@x.test/a?n=1")),
            format!("https://user:{REDACTED}@x.test/a?n=1")
        );
        assert_eq!(redact_url("https://x.test:8443/a"), "https://x.test:8443/a");
    }

    #[test]
    fn redact_request_line() {
        // Rows 8 and 13.
        assert_eq!(
            redact_text(
                &format!("GET /api/x?symbol=PETR4&api_key={S} HTTP/1.1"),
                &[]
            ),
            format!("GET /api/x?symbol=PETR4&api_key={REDACTED} HTTP/1.1")
        );
        assert_eq!(
            redact_text(&format!("GET /x?UserID={S}&n=1"), &[]),
            format!("GET /x?UserID={REDACTED}&n=1")
        );
        // Header lines.
        let block = format!(
            "Host: x.test
X-Api-Key: {S}
Cookie: sid={S}
"
        );
        let out = redact_text(&block, &[]);
        assert!(!out.contains(S) && out.contains("Host: x.test"), "{out}");
    }

    #[test]
    fn redact_jwt_and_bearer() {
        // Rows 9-11.
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        assert_eq!(
            redact_text(&format!("session {jwt} ok"), &[]),
            format!("session {REDACTED} ok")
        );
        let out = redact_text(&format!("Authorization: Bearer {S}"), &[]);
        assert!(!out.contains(S), "{out}");
        assert_eq!(
            redact_text(&format!("bearer {S}"), &[]),
            format!("bearer {REDACTED}")
        );
        // The other §4.2.9 patterns.
        assert_eq!(
            redact_text("0123456789abcdef0123456789abcdef", &[]),
            REDACTED
        );
        assert_eq!(
            redact_text("key sb_publishable_abcdefgh end", &[]),
            format!("key {REDACTED} end")
        );
        let opaque = "Zq".repeat(20);
        assert_eq!(
            redact_text(&format!("t {opaque} u"), &[]),
            format!("t {REDACTED} u")
        );
        assert_eq!(
            redact_text(&format!("/{opaque}"), &[]),
            format!("/{opaque}")
        );
    }

    #[test]
    fn redact_known_values_and_query() {
        // Rows 12 and 14.
        let secret = SecretString::new(S);
        assert_eq!(
            redact_text(&format!("saw {S} here"), &[&secret]),
            format!("saw {REDACTED} here")
        );
        let (empty, zz) = (SecretString::new(""), SecretString::new("zz"));
        assert_eq!(
            redact_text("nothing to hide", &[&empty, &zz]),
            "nothing to hide"
        );
        // JSON-ish keys.
        let out = redact_text(&format!(r#"{{"client_secret": "{S}", "n": 1}}"#), &[]);
        assert!(!out.contains(S), "{out}");
    }

    #[test]
    fn redact_display_of_every_error_variant() {
        let leak = format!("https://u:{S}@x.test/?token={S} Bearer {S}");
        let id = ProviderId::new("demo").unwrap();
        let errors = vec![
            ProviderError::Manifest(leak.clone()),
            ProviderError::RateLimit(leak.clone()),
            ProviderError::BudgetExhausted(leak.clone()),
            ProviderError::Transport(leak.clone()),
            ProviderError::transport(TransportKind::Connect, &leak),
            ProviderError::Status {
                status: 500,
                host: leak.clone(),
            },
            ProviderError::Throttled {
                host: leak.clone(),
                retry_after: Duration::from_secs(1),
            },
            ProviderError::Parse {
                provider: "demo",
                reason: leak.clone(),
            },
            ProviderError::Unresolved {
                provider: "demo",
                symbol: leak.clone(),
            },
            ProviderError::Unsupported(leak.clone()),
            ProviderError::InvalidConfig(leak.clone()),
            ProviderError::CircuitOpen {
                provider: id.clone(),
                retry_after: Duration::from_secs(1),
            },
            ProviderError::Saturated {
                host: leak.clone(),
                waited: Duration::from_secs(20),
            },
            ProviderError::OptInRequired {
                provider: id,
                fetch_mode: FetchMode::OptInDownload,
            },
            ProviderError::Policy(leak.clone()),
            ProviderError::Core(CoreError::InvalidTopic(leak.clone())),
        ];
        for err in errors {
            let shown = err.to_string();
            assert!(!shown.contains(S), "{shown}");
            let debug = format!("{err:?}");
            assert!(!debug.contains(S), "{debug}");
            assert_eq!(debug, format!("ProviderError({shown:?})"));
        }
    }

    #[test]
    fn loggable_url_never_contains_secret() {
        let req = GatewayRequest::new("demo", &format!("https://u:{S}@x.test/p?apikey={S}#frag"))
            .unwrap()
            .with_auth(Auth::Query {
                name: "api_key",
                value: SecretString::new(S),
            });
        let logged = req.loggable_url();
        assert!(!logged.contains(S), "{logged}");
        assert!(
            logged.starts_with("https://") && logged.contains("x.test/p"),
            "{logged}"
        );
        // The resolved URL carries the key for the transport; `redact_url` hides it.
        let resolved = req.resolved_url();
        assert!(resolved.as_str().contains(S));
        let redacted = redact_url(resolved.as_str());
        assert!(!redacted.contains(S), "{redacted}");
        let debug = format!("{req:?}");
        assert!(!debug.contains(S), "{debug}");
    }
}

// ------------------------------------------------------------------ SPEC-0028 §4.2.7

mod registry_debug {
    use sentinel_core::ProviderId;
    use sentinel_providers::policy::limits::CredentialState;
    use sentinel_providers::{ProviderRegistry, SecretString};
    use sha2::{Digest, Sha256};

    const KEY: &str = "FRED-KEY-fingerprint-probe-4410";

    /// Longest run of consecutive ASCII hex digits in `s`.
    fn longest_hex_run(s: &str) -> usize {
        let (mut best, mut cur) = (0, 0);
        for c in s.chars() {
            if c.is_ascii_hexdigit() {
                cur += 1;
                best = best.max(cur);
            } else {
                cur = 0;
            }
        }
        best
    }

    #[tokio::test(start_paused = true)]
    async fn registry_debug_never_prints_the_credential_fingerprint() {
        let reg = ProviderRegistry::bundled().unwrap();
        let id = ProviderId::new("fred_alfred").unwrap();
        let key = SecretString::new(KEY);
        reg.limiter_for_credential(&id, CredentialState::Key, Some(&key))
            .unwrap();

        let debug = format!("{reg:?}");
        assert!(debug.contains("CredentialLimiter"), "{debug}");
        assert!(debug.contains("[REDACTED]"), "{debug}");

        let digest: [u8; 32] = Sha256::digest(KEY.as_bytes()).into();
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let decimal_prefix = format!("{:?}", &digest[..4]);
        let decimal_prefix = &decimal_prefix[1..decimal_prefix.len() - 1];
        assert!(!debug.contains(KEY), "key leaked: {debug}");
        assert!(!debug.contains(&hex), "hex fingerprint leaked: {debug}");
        assert!(
            !debug.contains(&hex.to_uppercase()),
            "hex fingerprint leaked: {debug}"
        );
        assert!(
            !debug.contains(decimal_prefix),
            "byte-array fingerprint leaked ({decimal_prefix}): {debug}"
        );
        assert!(
            longest_hex_run(&debug) < 64,
            "a 64-hex-char run appeared: {debug}"
        );

        // Without a credential the field reads `None`.
        let reg = ProviderRegistry::bundled().unwrap();
        reg.limiter_for_credential(&id, CredentialState::None, None)
            .unwrap();
        let debug = format!("{reg:?}");
        assert!(debug.contains("fingerprint: None"), "{debug}");
    }
}
