//! SPEC-0028 §4.9 canary, offline: checks are clean, expected shapes equal the
//! fixtures, the classifier covers every class, and the live runner makes no network
//! call unless armed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod canary;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use canary::*;
use jiff::civil::date;
use sentinel_core::ProviderId;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::policy::{policy, FetchMode, TosClass};
use sentinel_providers::ProviderError;

#[test]
fn canary_has_the_nine_checks_of_the_spec() {
    let ids: Vec<String> = checks().into_iter().map(|c| c.id).collect();
    assert_eq!(
        ids,
        [
            "bcb_sgs",
            "bcb_ptax",
            "bcb_focus",
            "bcb_selic_auctions",
            "ibge_agregados",
            "ibge_calendario",
            "fred_series",
            "sec_edgar",
            "cvm",
        ]
    );
    let secrets: Vec<(String, Option<String>)> = checks()
        .into_iter()
        .filter(|c| c.secret.is_some())
        .map(|c| (c.id, c.secret))
        .collect();
    assert_eq!(
        secrets,
        [
            (
                "fred_series".to_owned(),
                Some("SENTINEL_CANARY_FRED_API_KEY".to_owned())
            ),
            (
                "sec_edgar".to_owned(),
                Some("SENTINEL_CANARY_SEC_UA".to_owned())
            ),
        ]
    );
}

#[test]
fn canary_checks_are_clean() {
    let pf = policy().unwrap();
    for check in checks() {
        let row = pf
            .row(&check.provider)
            .unwrap_or_else(|| panic!("{}: no policy row `{}`", check.id, check.provider));
        assert_eq!(row.fetch_mode, FetchMode::Automatic, "{}", check.id);
        assert!(
            !matches!(
                row.tos_class,
                TosClass::ByokVendor
                    | TosClass::ProhibitedAutomated
                    | TosClass::PersonalData
                    | TosClass::PersonalUse
            ),
            "{}: tos_class {:?}",
            check.id,
            row.tos_class
        );
        // The provider's row names a canary instead of a canary gap.
        assert!(
            row.canary.is_some() && row.canary_gap.is_none(),
            "{}",
            check.provider
        );
    }
    // Rows that name a canary have at least one check.
    let providers: BTreeSet<String> = checks().into_iter().map(|c| c.provider).collect();
    for (id, row) in pf.rows() {
        if let Some(canary) = &row.canary {
            assert!(providers.contains(id), "{id}: canary `{canary}` has no check");
            assert!(
                checks().iter().any(|c| &c.id == canary),
                "{id}: canary `{canary}` is not a check id"
            );
        }
    }
}

#[test]
fn canary_expected_matches_fixtures() {
    for check in checks() {
        let body = std::fs::read(tests_dir().join("fixtures").join(&check.fixture)).unwrap();
        let fp = fingerprint(&body, &check.dynamic_keys).unwrap();
        assert_eq!(fp, expected(&check.id), "{}", check.id);
        assert!(!fp.is_empty());
    }
}

#[test]
fn canary_fingerprint_shape() {
    let body = br#"{"value":[{"b":1,"a":"x","n":null},{"b":2.5,"a":"y","c":true}],"serie":{"202610":"1"}}"#;
    let fp = fingerprint(body, &["serie".to_owned()]).unwrap();
    let want: BTreeSet<String> = [
        "$:object",
        "$.value:array",
        "$.value[]:object",
        "$.value[].a:string",
        "$.value[].b:number",
        "$.value[].c:bool",
        "$.serie:object",
        "$.serie.*:string",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(fp, want);
    assert!(fingerprint(b"<html>", &[]).is_err());
}

#[test]
fn canary_drift_breaking_and_additive() {
    let set = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<BTreeSet<_>>();
    let expected = set(&["$:object", "$.a:number", "$.b:string"]);
    assert_eq!(drift(&expected, &expected), Drift::default());
    let typed = drift(&expected, &set(&["$:object", "$.a:string", "$.b:string"]));
    assert_eq!(typed.breaking, ["$.a:number"]);
    assert_eq!(typed.additive, ["$.a:string"]);
    let added = drift(&expected, &set(&["$:object", "$.a:number", "$.b:string", "$.c:bool"]));
    assert!(added.breaking.is_empty());
    assert_eq!(added.additive, ["$.c:bool"]);
}

fn status(status: u16) -> ProviderError {
    ProviderError::Status {
        status,
        host: "example.invalid".into(),
    }
}

#[test]
fn canary_classify_provider_down() {
    assert_eq!(classify(Err(&status(503)), false, false), Some(CanaryClass::ProviderDown));
    assert_eq!(classify(Err(&status(500)), true, true), Some(CanaryClass::ProviderDown));
    let open = ProviderError::CircuitOpen {
        provider: ProviderId::new("bcb").unwrap(),
        retry_after: Duration::from_secs(1),
    };
    assert_eq!(classify(Err(&open), false, false), Some(CanaryClass::ProviderDown));
}

#[test]
fn canary_classify_rate_limit() {
    assert_eq!(classify(Err(&status(429)), false, false), Some(CanaryClass::RateLimit));
    let throttled = ProviderError::Throttled {
        host: "example.invalid".into(),
        retry_after: Duration::from_secs(60),
    };
    assert_eq!(classify(Err(&throttled), false, false), Some(CanaryClass::RateLimit));
}

#[test]
fn canary_classify_auth() {
    for s in [401, 403] {
        assert_eq!(classify(Err(&status(s)), false, false), Some(CanaryClass::Auth));
    }
}

#[test]
fn canary_classify_blocked() {
    assert_eq!(classify(Err(&status(451)), false, false), Some(CanaryClass::Blocked));
}

#[test]
fn canary_classify_moved() {
    for s in [404, 410] {
        assert_eq!(classify(Err(&status(s)), false, false), Some(CanaryClass::Moved));
    }
}

#[test]
fn canary_classify_network() {
    let e = ProviderError::Transport("connect failed".into());
    assert_eq!(classify(Err(&e), false, false), Some(CanaryClass::Network));
}

#[test]
fn canary_classify_format() {
    let e = ProviderError::Parse {
        provider: "bcb",
        reason: "SGS json: eof".into(),
    };
    assert_eq!(classify(Err(&e), false, false), Some(CanaryClass::Format));
}

#[test]
fn canary_classify_shape() {
    assert_eq!(classify(Ok(()), true, true), Some(CanaryClass::Shape));
}

#[test]
fn canary_classify_stale() {
    assert_eq!(classify(Ok(()), false, true), Some(CanaryClass::Stale));
    assert!(is_stale(Some(date(2026, 11, 1)), date(2026, 12, 10), 10));
    assert!(!is_stale(Some(date(2026, 12, 1)), date(2026, 12, 10), 10));
    assert!(is_stale(None, date(2026, 12, 10), 10));
    let body = br#"{"value":[{"Data":"2026-12-04"},{"Data":"2026-11-27"}],"x":[{"data":"09/12/2026"}]}"#;
    assert_eq!(newest(body, "$.value[].Data"), Some(date(2026, 12, 4)));
    assert_eq!(newest(body, "$.x[].data"), Some(date(2026, 12, 9)));
    assert_eq!(newest(br#"[{"data":"03/12/2026"}]"#, "$[].data"), Some(date(2026, 12, 3)));
    assert_eq!(
        newest(br#"{"f":{"d":["2026-01-02","2026-03-04"]}}"#, "$.f.d[]"),
        Some(date(2026, 3, 4))
    );
}

#[test]
fn canary_classify_unknown() {
    let e = ProviderError::Unsupported("x".into());
    assert_eq!(classify(Err(&e), false, false), Some(CanaryClass::Unknown));
    assert_eq!(classify(Err(&status(400)), false, false), Some(CanaryClass::Unknown));
    assert_eq!(classify(Ok(()), false, false), None);
}

#[test]
fn canary_requests_use_the_provider_url_builders() {
    let today = date(2026, 12, 10);
    let by_id = |id: &str| checks().into_iter().find(|c| c.id == id).unwrap();
    let ptax = request_url(&by_id("bcb_ptax"), today);
    assert!(ptax.starts_with("https://olinda.bcb.gov.br/olinda/servico/PTAX/"), "{ptax}");
    assert!(ptax.contains("'12-03-2026'") && ptax.contains("'12-10-2026'"), "{ptax}");
    let selic = request_url(&by_id("bcb_selic_auctions"), today);
    assert!(selic.contains("2026-11-10") && selic.contains("2026-12-10"), "{selic}");
    for check in checks() {
        let url = request_url(&check, today);
        assert!(GatewayRequest::new("canary", &url).is_ok(), "{}: {url}", check.id);
        assert!(!url.contains("api_key"), "{}: secret in the URL template", check.id);
    }
}

/// A transport that fails the test on any use.
struct PanicTransport;

impl HttpTransport for PanicTransport {
    fn execute<'a>(
        &'a self,
        _req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        panic!("the canary made a network call while unarmed")
    }
}

#[tokio::test(start_paused = true)]
async fn canary_live_unarmed_makes_no_network_call() {
    // Never armed under `cargo test`; arming is the workflow's job.
    assert!(!armed(), "unset {ARM_VAR} before running the offline tests");
    for check in checks() {
        let report = run_check(&check, Arc::new(PanicTransport), date(2026, 12, 10)).await;
        assert!(report.is_none(), "{}", check.id);
    }
}
