//! SPEC-0028 §4.9 nightly canary, shared by `tests/canary.rs` (offline) and
//! `tests/canary_live.rs` (`#[ignore]`, network only with `SENTINEL_CANARY=1`):
//! the checks of `checks.toml`, the structural fingerprint and drift, the outcome
//! classifier and the runner that writes `target/canary/report.json`.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use jiff::ToSpan;
use sentinel_providers::http::{
    redact_text, Auth, GatewayRequest, HttpGateway, HttpTransport, SecretString,
};
use sentinel_providers::official::bcb::{ptax_url, selic_auction_url, Currency, OLINDA_BASE_URL};
use sentinel_providers::{ProviderError, RateLimiter};
use serde::Deserialize;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

/// The env var that arms the live runner.
pub const ARM_VAR: &str = "SENTINEL_CANARY";

/// One `[[check]]` of `checks.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    /// Check id (also the `expected/<id>.json` name).
    pub id: String,
    /// Policy row id of the provider.
    pub provider: String,
    /// Fixture (under `tests/fixtures/`) whose fingerprint is the expected shape.
    pub fixture: String,
    /// The request, as a builder call (`ptax_url(...)`) or a literal URL.
    pub request: String,
    /// Env var holding the check's secret; the check is skipped when it is unset.
    #[serde(default)]
    pub secret: Option<String>,
    /// How the secret is sent: `query:<name>` or `user_agent`.
    #[serde(default)]
    pub secret_use: Option<String>,
    /// JSON path of the observation dates used for staleness (none: not checked).
    #[serde(default)]
    pub date_path: Option<String>,
    /// Object keys whose children are data, not schema (e.g. SIDRA period codes).
    #[serde(default)]
    pub dynamic_keys: Vec<String>,
    /// Maximum age of the newest observation.
    pub max_staleness_days: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checks {
    check: Vec<Check>,
}

/// `crates/sentinel-providers/tests`.
pub fn tests_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")
}

/// All checks of `tests/canary/checks.toml`.
pub fn checks() -> Vec<Check> {
    let text = std::fs::read_to_string(tests_dir().join("canary/checks.toml")).unwrap();
    toml::from_str::<Checks>(&text).unwrap().check
}

/// The stored expected fingerprint of a check.
pub fn expected(id: &str) -> BTreeSet<String> {
    let path = tests_dir().join(format!("canary/expected/{id}.json"));
    let text = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    sonic_rs::from_slice::<Vec<String>>(&text)
        .unwrap()
        .into_iter()
        .collect()
}

// ------------------------------------------------------------------ fingerprint

fn walk(v: &Value, path: &str, dynamic: &[String], collapse: bool, out: &mut BTreeSet<String>) {
    if v.is_null() {
        return; // null carries no type: an all-null column is not a shape change
    }
    if let Some(obj) = v.as_object() {
        out.insert(format!("{path}:object"));
        for (k, child) in obj.iter() {
            let key = if collapse { "*" } else { k };
            let next = format!("{path}.{key}");
            walk(child, &next, dynamic, dynamic.iter().any(|d| d == k), out);
        }
    } else if let Some(arr) = v.as_array() {
        out.insert(format!("{path}:array"));
        for child in arr.iter() {
            walk(child, &format!("{path}[]"), dynamic, false, out);
        }
    } else if v.is_str() {
        out.insert(format!("{path}:string"));
    } else if v.is_number() {
        out.insert(format!("{path}:number"));
    } else if v.is_boolean() {
        out.insert(format!("{path}:bool"));
    }
}

/// JSON paths with type tags; array indices collapse to `[]`, keys are sorted (the
/// set orders them), the children of a `dynamic` key collapse to `*`.
/// Example: `$.value[].cotacaoCompra:number`.
pub fn fingerprint(body: &[u8], dynamic: &[String]) -> Result<BTreeSet<String>, String> {
    let v: Value = sonic_rs::from_slice(body).map_err(|e| format!("not JSON: {e}"))?;
    let mut out = BTreeSet::new();
    walk(&v, "$", dynamic, false, &mut out);
    Ok(out)
}

/// Drift of a live fingerprint against the expected one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Drift {
    /// Expected paths missing from the live response (or whose type changed).
    pub breaking: Vec<String>,
    /// Live paths the expected set does not have.
    pub additive: Vec<String>,
}

/// Compares the expected and live fingerprints.
pub fn drift(expected: &BTreeSet<String>, live: &BTreeSet<String>) -> Drift {
    Drift {
        breaking: expected.difference(live).cloned().collect(),
        additive: live.difference(expected).cloned().collect(),
    }
}

// ------------------------------------------------------------------ classification

/// Canary failure classes of §4.9.3 (in evaluation order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanaryClass {
    ProviderDown,
    RateLimit,
    Auth,
    Blocked,
    Moved,
    Network,
    Format,
    Shape,
    Stale,
    Unknown,
}

impl CanaryClass {
    /// Report name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProviderDown => "provider_down",
            Self::RateLimit => "rate_limit",
            Self::Auth => "auth",
            Self::Blocked => "blocked",
            Self::Moved => "moved",
            Self::Network => "network",
            Self::Format => "format",
            Self::Shape => "shape",
            Self::Stale => "stale",
            Self::Unknown => "unknown",
        }
    }
}

/// Pure classifier of §4.9.3: first match wins; `None` means ok.
pub fn classify(
    fetch: Result<(), &ProviderError>,
    drift_breaking: bool,
    stale: bool,
) -> Option<CanaryClass> {
    match fetch {
        Err(ProviderError::Status { status, .. }) if (500..600).contains(status) => {
            Some(CanaryClass::ProviderDown)
        }
        Err(ProviderError::CircuitOpen { .. }) => Some(CanaryClass::ProviderDown),
        Err(ProviderError::Status { status: 429, .. } | ProviderError::Throttled { .. }) => {
            Some(CanaryClass::RateLimit)
        }
        Err(ProviderError::Status {
            status: 401 | 403, ..
        }) => Some(CanaryClass::Auth),
        Err(ProviderError::Status { status: 451, .. }) => Some(CanaryClass::Blocked),
        Err(ProviderError::Status {
            status: 404 | 410, ..
        }) => Some(CanaryClass::Moved),
        Err(ProviderError::Transport(_)) => Some(CanaryClass::Network),
        Err(ProviderError::Parse { .. }) => Some(CanaryClass::Format),
        Err(_) => Some(CanaryClass::Unknown),
        Ok(()) if drift_breaking => Some(CanaryClass::Shape),
        Ok(()) if stale => Some(CanaryClass::Stale),
        Ok(()) => None,
    }
}

// ------------------------------------------------------------------ staleness

fn collect<'a>(v: &'a Value, segs: &[&str], out: &mut Vec<&'a Value>) {
    let Some((head, rest)) = segs.split_first() else {
        out.push(v);
        return;
    };
    if *head == "[]" {
        if let Some(arr) = v.as_array() {
            for child in arr.iter() {
                collect(child, rest, out);
            }
        }
    } else if let Some(child) = v.get(*head) {
        collect(child, rest, out);
    }
}

fn segments(path: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for part in path.trim_start_matches('$').split('.') {
        let key = part.trim_end_matches("[]");
        if !key.is_empty() {
            out.push(key);
        }
        for _ in 0..(part.len() - key.len()) / 2 {
            out.push("[]");
        }
    }
    out
}

/// A date from `dd/mm/yyyy…` or `yyyy-mm-dd…`.
pub fn parse_day(s: &str) -> Option<Date> {
    let head = s.get(..10)?;
    if let Ok(d) = head.parse::<Date>() {
        return Some(d);
    }
    let mut it = head.split('/');
    let (d, m, y) = (it.next()?, it.next()?, it.next()?);
    Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).ok()
}

/// The newest date found at `date_path` in `body`.
pub fn newest(body: &[u8], date_path: &str) -> Option<Date> {
    let v: Value = sonic_rs::from_slice(body).ok()?;
    let mut found = Vec::new();
    collect(&v, &segments(date_path), &mut found);
    found.iter().filter_map(|x| x.as_str()).filter_map(parse_day).max()
}

/// Whether the newest observation is older than `max_days` on `today`.
pub fn is_stale(newest: Option<Date>, today: Date, max_days: i64) -> bool {
    match newest {
        None => true,
        Some(d) => d.checked_add(max_days.days()).is_ok_and(|limit| limit < today),
    }
}

// ------------------------------------------------------------------ requests

/// The check's request URL on `today` (builder calls use the providers' own URL
/// builders).
pub fn request_url(check: &Check, today: Date) -> String {
    let back = |n: i64| today.checked_sub(n.days()).unwrap();
    match check.request.as_str() {
        "ptax_url(USD, today-7, today)" => {
            ptax_url(OLINDA_BASE_URL, Currency::Usd, back(7), today, false)
        }
        "selic_auction_url(today-30, today)" => selic_auction_url(OLINDA_BASE_URL, back(30), today),
        literal => {
            assert!(literal.starts_with("https://"), "{}: bad request", check.id);
            literal.to_owned()
        }
    }
}

/// Result of one canary check.
#[derive(Debug, Clone)]
pub struct Report {
    /// Check id.
    pub id: String,
    /// `ok`, `skipped` or a failure class.
    pub class: String,
    /// Breaking drift paths.
    pub breaking: Vec<String>,
    /// Additive drift paths.
    pub additive: Vec<String>,
    /// Redacted error message.
    pub message: Option<String>,
}

impl Report {
    fn to_json(&self) -> String {
        let q = |s: &str| sonic_rs::to_string(s).unwrap();
        let list = |v: &[String]| format!("[{}]", v.iter().map(|s| q(s)).collect::<Vec<_>>().join(","));
        format!(
            "{{\"id\":{},\"class\":{},\"drift_breaking\":{},\"drift_additive\":{},\"message\":{}}}",
            q(&self.id),
            q(&self.class),
            list(&self.breaking),
            list(&self.additive),
            self.message.as_deref().map_or_else(|| "null".to_owned(), q)
        )
    }
}

/// Whether the live runner is armed.
pub fn armed() -> bool {
    std::env::var(ARM_VAR).is_ok_and(|v| v == "1")
}

/// Runs one check over `transport`. Returns `None` (no network call) unless armed.
pub async fn run_check(
    check: &Check,
    transport: Arc<dyn HttpTransport>,
    today: Date,
) -> Option<Report> {
    if !armed() {
        return None;
    }
    let mut report = Report {
        id: check.id.clone(),
        class: "skipped".into(),
        breaking: Vec::new(),
        additive: Vec::new(),
        message: None,
    };
    let secret = match &check.secret {
        Some(var) => match std::env::var(var) {
            Ok(v) if !v.trim().is_empty() => Some(SecretString::new(v.trim())),
            _ => {
                report.message = Some(format!("{var} unset"));
                return Some(report);
            }
        },
        None => None,
    };
    let limiter = RateLimiter::token_bucket(1, 1.0).unwrap();
    let gateway = HttpGateway::with_transport(transport, limiter);
    let mut req = GatewayRequest::new("canary", &request_url(check, today)).unwrap();
    match (check.secret_use.as_deref(), &secret) {
        (Some("user_agent"), Some(ua)) => {
            req = req.with_user_agent(ua.expose()).unwrap();
        }
        (Some("query:api_key"), Some(value)) => {
            req = req.with_auth(Auth::Query {
                name: "api_key",
                value: value.clone(),
            });
        }
        (None, None) => {}
        other => panic!("{}: bad secret_use {other:?}", check.id),
    }
    let known: Vec<&SecretString> = secret.iter().collect();
    let fetched = tokio::time::timeout(Duration::from_secs(60), gateway.get(&req))
        .await
        .unwrap_or_else(|_| Err(ProviderError::Transport("timeout".into())));
    let class = match &fetched {
        Err(e) => {
            report.message = Some(redact_text(&e.to_string(), &known));
            classify(Err(e), false, false)
        }
        Ok(resp) => match fingerprint(&resp.body, &check.dynamic_keys) {
            Err(e) => {
                report.message = Some(redact_text(&e, &known));
                Some(CanaryClass::Format)
            }
            Ok(live) => {
                let d = drift(&expected(&check.id), &live);
                let stale = check
                    .date_path
                    .as_deref()
                    .is_some_and(|p| is_stale(newest(&resp.body, p), today, check.max_staleness_days));
                let class = classify(Ok(()), !d.breaking.is_empty(), stale);
                report.breaking = d.breaking;
                report.additive = d.additive;
                class
            }
        },
    };
    report.class = class.map_or("ok", CanaryClass::as_str).to_owned();
    Some(report)
}

/// Merges `report` into `target/canary/report.json` (one entry per check id).
pub fn write_report(report: &Report) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/canary");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("report.json");
    let mut entries: Vec<String> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| sonic_rs::from_str::<Vec<Value>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v.get("id").and_then(|i| i.as_str()) != Some(report.id.as_str()))
        .map(|v| sonic_rs::to_string(&v).unwrap())
        .collect();
    entries.push(report.to_json());
    std::fs::write(&path, format!("[{}]\n", entries.join(",\n"))).unwrap();
}
