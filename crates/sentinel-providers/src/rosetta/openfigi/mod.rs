//! OpenFIGI Mapping API v3 connector (SPEC-0025 §4.3.2, Amendment A1.1 & A1.4).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sentinel_core::rosetta::{
    composite_for_exch_code, is_composite_exch_code, mic_for_exch_code, ExchangeToken,
    FigiExchCode, FigiFamily, IdentityLookup, LookupHint, SymbolClass,
};
use sentinel_core::{AssetClass, ExchangeMic, Figi};
use serde::{Deserialize, Serialize};

use crate::error::ProviderError;
use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::rate_limit::RateLimiter;
use crate::rosetta::error::RosettaError;

/// Embedded `openfigi/provider.toml` manifest.
pub const OPENFIGI_MANIFEST_TOML: &str = include_str!("provider.toml");

/// OpenFIGI Mapping API v3 endpoint.
pub const OPENFIGI_MAPPING_URL: &str = "https://api.openfigi.com/v3/mapping";

/// Keyed profile: 25 requests per 6 s (250 req/min), burst 1, 100 jobs/request.
pub const OPENFIGI_KEYED_REQUESTS: u32 = 25;
pub const OPENFIGI_KEYED_PERIOD: Duration = Duration::from_secs(6);
pub const OPENFIGI_KEYED_BURST: u32 = 1;
pub const OPENFIGI_KEYED_MAX_JOBS: usize = 100;

/// Keyless profile: 25 requests per 60 s, burst 1, 10 jobs/request.
pub const OPENFIGI_KEYLESS_REQUESTS: u32 = 25;
pub const OPENFIGI_KEYLESS_PERIOD: Duration = Duration::from_secs(60);
pub const OPENFIGI_KEYLESS_BURST: u32 = 1;
pub const OPENFIGI_KEYLESS_MAX_JOBS: usize = 10;

static UNMAPPED_SECURITY_TYPE_TOTAL: AtomicU64 = AtomicU64::new(0);
static UNSCOPED_ROWS_TOTAL: AtomicU64 = AtomicU64::new(0);
static INVALID_FIGI_ROWS_TOTAL: AtomicU64 = AtomicU64::new(0);

/// Counter `rosetta_unmapped_security_type_total`.
#[must_use]
pub fn unmapped_security_type_total() -> u64 {
    UNMAPPED_SECURITY_TYPE_TOTAL.load(Ordering::Relaxed)
}

/// Counter `rosetta_unscoped_rows_total`.
#[must_use]
pub fn unscoped_rows_total() -> u64 {
    UNSCOPED_ROWS_TOTAL.load(Ordering::Relaxed)
}

/// Counter of OpenFIGI rows dropped because their FIGI failed `Figi::parse`.
#[must_use]
pub fn invalid_figi_rows_total() -> u64 {
    INVALID_FIGI_ROWS_TOTAL.load(Ordering::Relaxed)
}

/// OpenFIGI connector configuration (`api_key` selects keyed vs keyless profile).
#[derive(Clone, Default)]
pub struct OpenFigiConfig {
    pub api_key: Option<SecretString>,
}

impl std::fmt::Debug for OpenFigiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenFigiConfig")
            .field("has_api_key", &self.api_key.is_some())
            .finish()
    }
}

impl OpenFigiConfig {
    /// Maximum jobs permitted per `/v3/mapping` POST request.
    #[must_use]
    pub const fn max_jobs_per_request(&self) -> usize {
        if self.api_key.is_some() {
            OPENFIGI_KEYED_MAX_JOBS
        } else {
            OPENFIGI_KEYLESS_MAX_JOBS
        }
    }

    /// Constructs the matching GCRA rate limiter for this config (keyed 25/6s vs keyless 25/60s).
    pub fn rate_limiter(&self) -> Result<RateLimiter, RosettaError> {
        if self.api_key.is_some() {
            keyed_rate_limiter()
        } else {
            keyless_rate_limiter()
        }
    }
}

/// Keyed OpenFIGI rate limiter: `RateLimiter::gcra_fixed_window(25, 6 s, burst 1)`.
pub fn keyed_rate_limiter() -> Result<RateLimiter, RosettaError> {
    Ok(RateLimiter::gcra_fixed_window(
        OPENFIGI_KEYED_REQUESTS,
        OPENFIGI_KEYED_PERIOD,
        OPENFIGI_KEYED_BURST,
    )?)
}

/// Keyless OpenFIGI rate limiter: `RateLimiter::gcra_fixed_window(25, 60 s, burst 1)`.
pub fn keyless_rate_limiter() -> Result<RateLimiter, RosettaError> {
    Ok(RateLimiter::gcra_fixed_window(
        OPENFIGI_KEYLESS_REQUESTS,
        OPENFIGI_KEYLESS_PERIOD,
        OPENFIGI_KEYLESS_BURST,
    )?)
}

/// Frozen 16-row asset-class classification table (SPEC-0025 §4.3.2, Amendment A1.1).
///
/// First matching rule wins. Returns `None` and increments `rosetta_unmapped_security_type_total`
/// when no rule matches (never guessed).
#[must_use]
pub fn classify_asset_class(
    market_sector: Option<&str>,
    security_type2: Option<&str>,
    security_type: Option<&str>,
) -> Option<AssetClass> {
    let ms = market_sector.unwrap_or("");
    let s2 = security_type2.unwrap_or("");
    let st = security_type.unwrap_or("");

    let class = match (ms, s2, st) {
        // 1. any | Future | * -> FUT
        (_, "Future", _) => Some(AssetClass::Fut),
        // 2. any | Option | * -> OPT
        (_, "Option", _) => Some(AssetClass::Opt),
        // 3. Equity | * | ETP -> ETF (A1.1: above all other Equity rows so none shadow it)
        ("Equity", _, "ETP") => Some(AssetClass::Etf),
        // 4. Equity | Common Stock | * -> EQ
        ("Equity", "Common Stock", _) => Some(AssetClass::Eq),
        // 5. Equity, Pfd | Preference | * -> EQ
        ("Equity" | "Pfd", "Preference", _) => Some(AssetClass::Eq),
        // 6. Pfd | * | * -> EQ
        ("Pfd", _, _) => Some(AssetClass::Eq),
        // 7. Equity | Depositary Receipt | * -> EQ
        ("Equity", "Depositary Receipt", _) => Some(AssetClass::Eq),
        // 8. Equity | * | BDR, ADR, GDR, Receipt -> EQ
        ("Equity", _, "BDR" | "ADR" | "GDR" | "Receipt") => Some(AssetClass::Eq),
        // 9. Equity | * | Unit -> EQ
        ("Equity", _, "Unit") => Some(AssetClass::Eq),
        // 10. Equity | REIT | * -> ETF
        ("Equity", "REIT", _) => Some(AssetClass::Etf),
        // 11. Equity | * | REIT, Closed-End Fund -> ETF
        ("Equity", _, "REIT" | "Closed-End Fund") => Some(AssetClass::Etf),
        // 12. Equity | Mutual Fund | * -> ETF
        ("Equity", "Mutual Fund", _) => Some(AssetClass::Etf),
        // 13. Index | * | * -> IDX
        ("Index", _, _) => Some(AssetClass::Idx),
        // 14. Curncy | * | * -> CUR
        ("Curncy", _, _) => Some(AssetClass::Cur),
        // 15. Comdty | * | * -> CMD
        ("Comdty", _, _) => Some(AssetClass::Cmd),
        // 16. Govt, Corp, Mtge, Muni | * | * -> BND
        ("Govt" | "Corp" | "Mtge" | "Muni", _, _) => Some(AssetClass::Bnd),
        _ => None,
    };
    if class.is_none() {
        UNMAPPED_SECURITY_TYPE_TOTAL.fetch_add(1, Ordering::Relaxed);
    }
    class
}

/// One job element in an OpenFIGI `POST /v3/mapping` request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenFigiJob {
    #[serde(rename = "idType")]
    pub id_type: &'static str,
    #[serde(rename = "idValue")]
    pub id_value: String,
    #[serde(rename = "exchCode", skip_serializing_if = "Option::is_none")]
    pub exch_code: Option<String>,
    #[serde(rename = "micCode", skip_serializing_if = "Option::is_none")]
    pub mic_code: Option<String>,
    #[serde(rename = "marketSecDes", skip_serializing_if = "Option::is_none")]
    pub market_sec_des: Option<&'static str>,
    #[serde(rename = "includeUnlistedEquities")]
    pub include_unlisted_equities: bool,
}

impl OpenFigiJob {
    /// Builds an OpenFIGI mapping job from a normalized [`IdentityLookup`] (§4.3.2).
    ///
    /// Identifier lookups (`ID_ISIN`, `ID_CUSIP`, `ID_SEDOL`) are always sent without an
    /// exchange filter so every composite can be cached under its own scope.
    /// Returns `None` if `lookup` carries `ExchangeToken::Unknown`.
    #[must_use]
    pub fn from_lookup(lookup: &IdentityLookup) -> Option<Self> {
        if lookup.has_unknown_exchange() {
            return None;
        }
        let class = lookup.classify_symbol();
        let id_type = match class {
            SymbolClass::Ticker => "TICKER",
            SymbolClass::Isin => "ID_ISIN",
            SymbolClass::Cusip => "ID_CUSIP",
            SymbolClass::Sedol => "ID_SEDOL",
            SymbolClass::Figi => "ID_BB_GLOBAL",
        };
        let (exch_code, mic_code) = match (class, &lookup.namespace_hint) {
            (
                SymbolClass::Ticker,
                LookupHint::User {
                    exchange: Some(ExchangeToken::Mic(m)),
                },
            ) => (None, Some(m.as_str().to_owned())),
            (
                SymbolClass::Ticker,
                LookupHint::User {
                    exchange: Some(ExchangeToken::FigiExch(c)),
                },
            ) => (Some(c.as_str().to_owned()), None),
            _ => (None, None),
        };
        let market_sec_des = lookup.asset_class.and_then(|ac| match ac {
            AssetClass::Eq | AssetClass::Etf => Some("Equity"),
            AssetClass::Idx => Some("Index"),
            AssetClass::Cur => Some("Curncy"),
            AssetClass::Cmd => Some("Comdty"),
            AssetClass::Bnd => Some("Corp"),
            _ => None,
        });
        Some(Self {
            id_type,
            id_value: lookup.symbol.clone(),
            exch_code,
            mic_code,
            market_sec_des,
            include_unlisted_equities: false,
        })
    }

    /// Builds a ticker job for a vendor-rule `(ticker, ExchangeToken)`.
    #[must_use]
    pub fn for_ticker(ticker: String, exchange: &ExchangeToken) -> Option<Self> {
        let (exch_code, mic_code) = match exchange {
            ExchangeToken::Mic(m) => (None, Some(m.as_str().to_owned())),
            ExchangeToken::FigiExch(c) => (Some(c.as_str().to_owned()), None),
            ExchangeToken::Unknown => return None,
        };
        Some(Self {
            id_type: "TICKER",
            id_value: ticker,
            exch_code,
            mic_code,
            market_sec_des: None,
            include_unlisted_equities: false,
        })
    }

    /// Builds an identifier job (`ID_ISIN`, `ID_CUSIP`, `ID_SEDOL`, `ID_BB_GLOBAL`). It never
    /// carries an exchange filter, so every composite comes back (§4.3.2).
    #[must_use]
    pub fn for_identifier(id_type: &'static str, value: &str) -> Self {
        Self {
            id_type,
            id_value: value.to_owned(),
            exch_code: None,
            mic_code: None,
            market_sec_des: None,
            include_unlisted_equities: false,
        }
    }
}

/// One validated row parsed from an OpenFIGI `data` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFigiRow {
    pub family: FigiFamily,
    pub ticker: Option<String>,
    pub exch_code: Option<FigiExchCode>,
    pub name: Option<String>,
    pub market_sector: Option<String>,
    pub security_type: Option<String>,
    pub security_type2: Option<String>,
    pub asset_class: Option<AssetClass>,
}

/// Rows grouped by CFR canonical FIGI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFigiCandidateGroup {
    pub canonical_figi: Figi,
    pub family: FigiFamily,
    pub composite_scope: Option<FigiExchCode>,
    pub exchange_mic: Option<ExchangeMic>,
    pub name: Option<String>,
    pub security_type: Option<String>,
    pub security_type2: Option<String>,
    pub asset_class: Option<AssetClass>,
    pub rows: Vec<OpenFigiRow>,
}

/// Parsed outcome for one job element in a `/v3/mapping` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenFigiJobOutcome {
    Matched(Vec<OpenFigiCandidateGroup>),
    NotFound,
    UpstreamError,
}

#[derive(Deserialize)]
struct RawElement {
    data: Option<Vec<RawRow>>,
    warning: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct RawRow {
    figi: Option<String>,
    #[serde(rename = "compositeFIGI")]
    composite_figi: Option<String>,
    #[serde(rename = "shareClassFIGI")]
    share_class_figi: Option<String>,
    ticker: Option<String>,
    #[serde(rename = "exchCode")]
    exch_code: Option<String>,
    name: Option<String>,
    #[serde(rename = "marketSector")]
    market_sector: Option<String>,
    #[serde(rename = "securityType")]
    security_type: Option<String>,
    #[serde(rename = "securityType2")]
    security_type2: Option<String>,
}

/// Parses an OpenFIGI `/v3/mapping` JSON response with `sonic-rs`, enforcing the length
/// guard, CFR grouping, composite-scope derivation and frozen 16-row asset-class table.
pub fn parse_mapping_response(
    bytes: &[u8],
    expected_jobs: usize,
) -> Result<Vec<OpenFigiJobOutcome>, RosettaError> {
    let elements: Vec<RawElement> =
        sonic_rs::from_slice(bytes).map_err(|_| RosettaError::Parse {
            provider: "openfigi",
            reason: "invalid mapping response json",
        })?;
    if elements.len() != expected_jobs {
        return Err(RosettaError::OpenFigiShape {
            expected: expected_jobs,
            got: elements.len(),
        });
    }

    let mut outcomes = Vec::with_capacity(elements.len());
    for elem in elements {
        if elem.error.is_some() {
            outcomes.push(OpenFigiJobOutcome::UpstreamError);
            continue;
        }
        if elem.warning.is_some() {
            outcomes.push(OpenFigiJobOutcome::NotFound);
            continue;
        }
        let Some(raw_rows) = elem.data else {
            outcomes.push(OpenFigiJobOutcome::NotFound);
            continue;
        };
        if raw_rows.is_empty() {
            outcomes.push(OpenFigiJobOutcome::NotFound);
            continue;
        }

        let mut grouped: BTreeMap<Figi, Vec<OpenFigiRow>> = BTreeMap::new();
        for raw in raw_rows {
            let Some(figi_s) = raw.figi.as_deref() else {
                INVALID_FIGI_ROWS_TOTAL.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            let Ok(exch_figi) = Figi::parse(figi_s) else {
                INVALID_FIGI_ROWS_TOTAL.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            let composite = match raw.composite_figi.as_deref() {
                Some(s) if !s.is_empty() => match Figi::parse(s) {
                    Ok(f) => Some(f),
                    Err(_) => {
                        INVALID_FIGI_ROWS_TOTAL.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                },
                _ => None,
            };
            let share_class = raw
                .share_class_figi
                .as_deref()
                .and_then(|s| Figi::parse(s).ok());
            let family = FigiFamily::from_openfigi(exch_figi, composite, share_class);
            let exch_code = raw
                .exch_code
                .as_deref()
                .and_then(|c| FigiExchCode::parse(c).ok());
            let asset_class = classify_asset_class(
                raw.market_sector.as_deref(),
                raw.security_type2.as_deref(),
                raw.security_type.as_deref(),
            );
            let canonical = family.canonical.clone();
            grouped.entry(canonical).or_default().push(OpenFigiRow {
                family,
                ticker: raw.ticker,
                exch_code,
                name: raw.name,
                market_sector: raw.market_sector,
                security_type: raw.security_type,
                security_type2: raw.security_type2,
                asset_class,
            });
        }

        if grouped.is_empty() {
            outcomes.push(OpenFigiJobOutcome::NotFound);
            continue;
        }

        let mut groups = Vec::with_capacity(grouped.len());
        for (canonical_figi, rows) in grouped {
            // Composite scope: composite row's exchCode if in Table B, else composite_for_exch_code.
            let composite_row = rows.iter().find(|r| {
                r.family
                    .exchange_level
                    .as_ref()
                    .is_some_and(|e| e == &canonical_figi)
            });
            let composite_scope = composite_row
                .and_then(|r| r.exch_code.as_ref())
                .and_then(|c| {
                    if is_composite_exch_code(c) {
                        Some(c.clone())
                    } else {
                        composite_for_exch_code(c)
                    }
                })
                .or_else(|| {
                    rows.iter()
                        .filter_map(|r| r.exch_code.as_ref())
                        .find_map(composite_for_exch_code)
                });
            let exchange_mic = rows
                .iter()
                .filter_map(|r| r.exch_code.as_ref())
                .find_map(mic_for_exch_code);
            let rep = composite_row.unwrap_or(&rows[0]);
            let family = FigiFamily {
                canonical: canonical_figi.clone(),
                exchange_level: rep.family.exchange_level.clone(),
                composite: rep
                    .family
                    .composite
                    .clone()
                    .or_else(|| rows.iter().find_map(|r| r.family.composite.clone())),
                share_class: rep
                    .family
                    .share_class
                    .clone()
                    .or_else(|| rows.iter().find_map(|r| r.family.share_class.clone())),
            };
            groups.push(OpenFigiCandidateGroup {
                canonical_figi,
                family,
                composite_scope,
                exchange_mic,
                name: rep.name.clone(),
                security_type: rep.security_type.clone(),
                security_type2: rep.security_type2.clone(),
                asset_class: rep.asset_class,
                rows,
            });
        }
        outcomes.push(OpenFigiJobOutcome::Matched(groups));
    }

    Ok(outcomes)
}

/// Records an unscoped candidate group encountered during an identifier job.
pub fn record_unscoped_group() {
    UNSCOPED_ROWS_TOTAL.fetch_add(1, Ordering::Relaxed);
}

/// OpenFIGI `/v3/mapping` client over an injected [`HttpGateway`].
#[derive(Clone)]
pub struct OpenFigiClient {
    gateway: HttpGateway,
    config: OpenFigiConfig,
}

impl std::fmt::Debug for OpenFigiClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenFigiClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl OpenFigiClient {
    /// Creates a client around an injected gateway and optional BYOK key config.
    #[must_use]
    pub fn new(gateway: HttpGateway, config: OpenFigiConfig) -> Self {
        Self { gateway, config }
    }

    /// Maximum jobs permitted per single HTTP POST request.
    #[must_use]
    pub const fn max_jobs_per_request(&self) -> usize {
        self.config.max_jobs_per_request()
    }

    /// Sends one bounded batch (`<= max_jobs_per_request`) to `POST /v3/mapping`.
    pub async fn map_batch(
        &self,
        jobs: &[OpenFigiJob],
    ) -> Result<Vec<OpenFigiJobOutcome>, RosettaError> {
        let max = self.max_jobs_per_request();
        if jobs.is_empty() {
            return Ok(Vec::new());
        }
        if jobs.len() > max {
            return Err(RosettaError::BatchTooLarge {
                max,
                got: jobs.len(),
            });
        }
        let body = sonic_rs::to_vec(jobs).map_err(|_| RosettaError::Parse {
            provider: "openfigi",
            reason: "failed to serialize mapping batch",
        })?;
        let mut req = GatewayRequest::new("openfigi", OPENFIGI_MAPPING_URL)?
            .with_json_body(body)
            .with_idempotent(true);
        if let Some(key) = &self.config.api_key {
            req = req.with_auth(Auth::Header {
                name: "X-OPENFIGI-APIKEY",
                value: key.clone(),
            });
        }
        let resp = match self.gateway.post(&req).await {
            Ok(r) => r,
            Err(ProviderError::Status { status: 413, .. }) => {
                return Err(RosettaError::BatchTooLarge {
                    max,
                    got: jobs.len(),
                });
            }
            Err(err) => {
                tracing::warn!(
                    provider = "openfigi",
                    endpoint = "/v3/mapping",
                    jobs = jobs.len(),
                    "openfigi request failed"
                );
                return Err(RosettaError::Provider(err));
            }
        };
        tracing::debug!(
            provider = "openfigi",
            endpoint = "/v3/mapping",
            jobs = jobs.len(),
            status = resp.status,
            "openfigi mapping batch complete"
        );
        parse_mapping_response(&resp.body, jobs.len())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::collections::HashSet;
    use std::sync::Arc;

    use jiff::Timestamp;
    use sentinel_core::rosetta::{COMPOSITE_EXCH_CODES, LOCAL_EXCH_CODES};

    use super::*;
    use crate::http::{RawResponse, ScriptedTransport};

    #[derive(Deserialize)]
    struct ValuesList {
        values: Vec<String>,
    }

    #[test]
    fn binary_revalidation_of_exchange_and_16_row_asset_class_tables() {
        let exch: HashSet<String> = sonic_rs::from_str::<ValuesList>(include_str!(
            "../fixtures/openfigi/values_exch_code.json"
        ))
        .unwrap()
        .values
        .into_iter()
        .collect();
        let ms: HashSet<String> = sonic_rs::from_str::<ValuesList>(include_str!(
            "../fixtures/openfigi/values_market_sec_des.json"
        ))
        .unwrap()
        .values
        .into_iter()
        .collect();
        let s2: HashSet<String> = sonic_rs::from_str::<ValuesList>(include_str!(
            "../fixtures/openfigi/values_security_type2.json"
        ))
        .unwrap()
        .values
        .into_iter()
        .collect();
        let st: HashSet<String> = sonic_rs::from_str::<ValuesList>(include_str!(
            "../fixtures/openfigi/values_security_type.json"
        ))
        .unwrap()
        .values
        .into_iter()
        .collect();

        // Tables A & B exchCode revalidation
        for (local, _, comp) in LOCAL_EXCH_CODES {
            assert!(exch.contains(local), "missing local exchCode {local}");
            assert!(exch.contains(comp), "missing composite exchCode {comp}");
        }
        for comp in COMPOSITE_EXCH_CODES {
            assert!(exch.contains(comp), "missing Table B exchCode {comp}");
        }

        // Column-aware 16-row asset-class table revalidation (A1.1)
        for lit in [
            "Equity", "Pfd", "Index", "Curncy", "Comdty", "Govt", "Corp", "Mtge", "Muni",
        ] {
            assert!(ms.contains(lit), "missing marketSecDes {lit}");
        }
        for lit in [
            "Future",
            "Option",
            "Common Stock",
            "Preference",
            "Depositary Receipt",
            "REIT",
            "Mutual Fund",
        ] {
            assert!(s2.contains(lit), "missing securityType2 {lit}");
        }
        for lit in [
            "ETP",
            "BDR",
            "ADR",
            "GDR",
            "Receipt",
            "Unit",
            "REIT",
            "Closed-End Fund",
        ] {
            assert!(st.contains(lit), "missing securityType {lit}");
        }
        // A1.1 explicit assertion: ETP is in securityType and absent from securityType2
        assert!(st.contains("ETP"));
        assert!(!s2.contains("ETP"));

        // Synthetic ETP row tests (A1.1 §4.3.2)
        assert_eq!(
            classify_asset_class(Some("Equity"), Some("Mutual Fund"), Some("ETP")),
            Some(AssetClass::Etf)
        );
        assert_eq!(
            classify_asset_class(Some("Equity"), Some("Common Stock"), Some("ETP")),
            Some(AssetClass::Etf)
        );
        assert_eq!(
            classify_asset_class(Some("Equity"), Some("Common Stock"), Some("Common Stock")),
            Some(AssetClass::Eq)
        );
        // Unmapped row -> None and increments counter
        let before = unmapped_security_type_total();
        assert_eq!(
            classify_asset_class(Some("Equity"), Some("MysteryType2"), Some("MysteryType")),
            None
        );
        assert!(unmapped_security_type_total() > before);
    }

    #[test]
    fn recorded_br_and_us_fixtures_classify_and_scope_correctly() {
        let cases: [(&str, &str, AssetClass); 5] = [
            (
                "PETR4",
                include_str!("../fixtures/openfigi/mapping_petr4_bz.json"),
                AssetClass::Eq,
            ),
            (
                "TAEE11",
                include_str!("../fixtures/openfigi/mapping_taee11_bz.json"),
                AssetClass::Eq,
            ),
            (
                "HGLG11",
                include_str!("../fixtures/openfigi/mapping_hglg11_bz.json"),
                AssetClass::Etf,
            ),
            (
                "AAPL34",
                include_str!("../fixtures/openfigi/mapping_aapl34_bz.json"),
                AssetClass::Eq,
            ),
            (
                "AAPL",
                include_str!("../fixtures/openfigi/mapping_aapl_us.json"),
                AssetClass::Eq,
            ),
        ];
        for (label, json, expected) in cases {
            let out = parse_mapping_response(json.as_bytes(), 1).unwrap();
            match &out[0] {
                OpenFigiJobOutcome::Matched(groups) => {
                    assert_eq!(groups.len(), 1, "{label}");
                    assert_eq!(groups[0].asset_class, Some(expected), "{label}");
                }
                other => panic!("{label}: unexpected {other:?}"),
            }
        }

        // Recorded ISIN US0378331005 contains >= 2 Table B composites including US and GR
        let isin_out = parse_mapping_response(
            include_str!("../fixtures/openfigi/mapping_isin_us0378331005.json").as_bytes(),
            1,
        )
        .unwrap();
        match &isin_out[0] {
            OpenFigiJobOutcome::Matched(groups) => {
                let scoped: Vec<(&str, &str)> = groups
                    .iter()
                    .filter_map(|g| {
                        g.composite_scope
                            .as_ref()
                            .map(|c| (c.as_str(), g.canonical_figi.as_str()))
                    })
                    .collect();
                assert!(scoped.len() >= 2, "{scoped:?}");
                assert!(scoped.iter().any(|&(c, _)| c == "US"));
                assert!(scoped.iter().any(|&(c, _)| c == "GR"));
            }
            other => panic!("expected Matched for US0378331005: {other:?}"),
        }

        // Length mismatch fails with OpenFigiShape
        let err = parse_mapping_response(
            include_str!("../fixtures/openfigi/mapping_length_mismatch.json").as_bytes(),
            2,
        )
        .unwrap_err();
        assert!(matches!(
            err,
            RosettaError::OpenFigiShape {
                expected: 2,
                got: 1
            }
        ));

        // NotFound and per-job UpstreamError
        assert_eq!(
            parse_mapping_response(
                include_str!("../fixtures/openfigi/mapping_not_found.json").as_bytes(),
                1
            )
            .unwrap(),
            vec![OpenFigiJobOutcome::NotFound]
        );
        assert_eq!(
            parse_mapping_response(
                include_str!("../fixtures/openfigi/mapping_error_element.json").as_bytes(),
                1
            )
            .unwrap(),
            vec![OpenFigiJobOutcome::UpstreamError]
        );
    }

    /// Reservation waits of `n` back-to-back reservations (paused clock, nothing released).
    fn waits(limiter: &RateLimiter, n: usize) -> Vec<Duration> {
        (0..n).map(|_| limiter.reserve(1).unwrap()).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn keyed_and_keyless_limiter_profiles_are_frozen_and_keyless_matches_manifest() {
        // Keyed: 25 per 6 s, burst 1, 100 jobs/request (250 req/min x 100 = 25,000/min).
        assert_eq!(OPENFIGI_KEYED_REQUESTS, 25);
        assert_eq!(OPENFIGI_KEYED_PERIOD, Duration::from_secs(6));
        assert_eq!(OPENFIGI_KEYED_BURST, 1);
        assert_eq!(OPENFIGI_KEYED_MAX_JOBS, 100);
        // Keyless: 25 per 60 s, burst 1, 10 jobs/request.
        assert_eq!(OPENFIGI_KEYLESS_REQUESTS, 25);
        assert_eq!(OPENFIGI_KEYLESS_PERIOD, Duration::from_secs(60));
        assert_eq!(OPENFIGI_KEYLESS_BURST, 1);
        assert_eq!(OPENFIGI_KEYLESS_MAX_JOBS, 10);

        // The keyless constants are exactly openfigi/provider.toml [rate_limit].
        let manifest =
            sentinel_core::ProviderManifest::from_toml_str(OPENFIGI_MANIFEST_TOML).unwrap();
        let rl = manifest.rate_limit;
        assert_eq!(rl.kind, sentinel_core::RateLimitKind::FixedWindow);
        assert_eq!(rl.requests, OPENFIGI_KEYLESS_REQUESTS);
        assert_eq!(u64::from(rl.per_seconds), OPENFIGI_KEYLESS_PERIOD.as_secs());
        assert_eq!(rl.burst, Some(OPENFIGI_KEYLESS_BURST));

        // Config selects the profile.
        let keyed = OpenFigiConfig {
            api_key: Some(SecretString::new("TEST-KEY-DO-NOT-LOG")),
        };
        let keyless = OpenFigiConfig::default();
        assert_eq!(keyed.max_jobs_per_request(), 100);
        assert_eq!(keyless.max_jobs_per_request(), 10);

        // Burst 1: the k-th back-to-back reservation waits k x (period / requests).
        let ms = |d: Duration| d.as_millis();
        let k = waits(&keyed.rate_limiter().unwrap(), 26);
        assert_eq!(ms(k[0]), 0);
        assert_eq!(ms(k[1]), 240);
        assert_eq!(
            ms(k[25]),
            6_000,
            "26th keyed call one full 6 s window later"
        );
        let u = waits(&keyless.rate_limiter().unwrap(), 26);
        assert_eq!(ms(u[0]), 0);
        assert_eq!(ms(u[1]), 2_400);
        assert_eq!(
            ms(u[25]),
            60_000,
            "26th keyless call one full 60 s window later"
        );
        // The manifest limiter paces identically to the keyless constant limiter.
        let m = waits(&RateLimiter::from_profile(&rl).unwrap(), 26);
        assert_eq!(m, u);
    }

    #[tokio::test(start_paused = true)]
    async fn golden_request_body_413_guard_and_429_backoff() {
        let transport = ScriptedTransport::new();
        transport.push(RawResponse {
            status: 429,
            retry_after: Some(Duration::from_secs(1)),
            body: Vec::new(),
        });
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/openfigi/mapping_petr4_bz.json"
        )));
        let cfg = OpenFigiConfig {
            api_key: Some(SecretString::new("TEST-KEY-DO-NOT-LOG")),
        };
        let gw =
            HttpGateway::with_transport(Arc::new(transport.clone()), cfg.rate_limiter().unwrap());
        let client = OpenFigiClient::new(gw, cfg);

        let lookup = IdentityLookup::new(
            "PETR4",
            LookupHint::User {
                exchange: Some(ExchangeToken::FigiExch(FigiExchCode::parse("BZ").unwrap())),
            },
            None,
            Timestamp::UNIX_EPOCH,
        )
        .unwrap();
        let job = OpenFigiJob::from_lookup(&lookup).unwrap();
        let res = client.map_batch(&[job]).await.unwrap();
        assert!(matches!(res[0], OpenFigiJobOutcome::Matched(_)));

        let reqs = transport.requests();
        assert_eq!(reqs.len(), 2, "429 must retry through gateway backoff");
        assert_eq!(reqs[0].method, "POST");
        let body_str = std::str::from_utf8(reqs[0].body.as_ref().unwrap()).unwrap();
        assert_eq!(
            body_str,
            r#"[{"idType":"TICKER","idValue":"PETR4","exchCode":"BZ","includeUnlistedEquities":false}]"#
        );

        // Batch > 100 rejected before hitting transport (413 unreachable)
        let too_big = vec![
            OpenFigiJob::for_ticker(
                "AAPL".into(),
                &ExchangeToken::FigiExch(FigiExchCode::parse("US").unwrap()),
            )
            .unwrap();
            101
        ];
        assert!(matches!(
            client.map_batch(&too_big).await,
            Err(RosettaError::BatchTooLarge { max: 100, got: 101 })
        ));
        assert_eq!(transport.requests().len(), 2);
    }
}
