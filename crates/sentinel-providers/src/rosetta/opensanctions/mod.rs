//! OpenSanctions BYOK compliance screening connector (SPEC-0025 §4.3.4, §4.1.8).
//!
//! Data is licensed under CC BY-NC 4.0 (commercial use requires a paid OpenSanctions
//! licence). Only identifier-exact matches create a [`SanctionsFlag`]; name-only matches
//! are counted as fuzzy candidates and never persist natural-person PII.

use jiff::Timestamp;
use sentinel_core::rosetta::{
    EntityProfile, ScreeningOutcome, ScreeningRecord, ScreeningSubject, UnavailableReason,
    OPENSANCTIONS_ATTRIBUTION as CORE_ATTRIBUTION,
};
use sentinel_core::{Cnpj, SanctionsStatus, SecCik};
use serde::{Deserialize, Serialize};

use crate::http::{Auth, GatewayRequest, HttpGateway, SecretString};
use crate::rosetta::error::RosettaError;

/// Embedded `opensanctions/provider.toml` manifest.
pub const OPENSANCTIONS_MANIFEST_TOML: &str = include_str!("provider.toml");

/// Required attribution line wherever OpenSanctions screening results render (§4.3.4).
pub const OPENSANCTIONS_ATTRIBUTION: &str = CORE_ATTRIBUTION;

/// Mandatory BYOK onboarding notice displayed before storing an OpenSanctions key (§4.3.4).
pub const OPENSANCTIONS_BYOK_NOTICE: &str = "OpenSanctions data is licensed CC BY-NC 4.0, and commercial use requires a paid OpenSanctions licence governed by your own plan. Enabling screening transmits entity names and LEIs to a third party (api.opensanctions.org). Screening is off by default (sanctions_enabled = false).";

/// The OpenSanctions collection every screening queries (`/match/<scope>`).
///
/// The `/match` response carries no dataset version. This constant is therefore the value
/// of `ScreeningRecord::dataset_version` for a screening with no deterministic hit, and the
/// dataset of a deterministic hit whose result lists no dataset: in both cases the only
/// fact known is that the answer came from this collection. It is never invented: it is
/// the scope named in the request path.
pub const OPENSANCTIONS_MATCH_SCOPE: &str = "default";

const OPENSANCTIONS_MATCH_URL: &str = "https://api.opensanctions.org/match/default";

/// Result of a single screening call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenResult {
    Screened(ScreeningRecord),
    Unavailable(UnavailableReason),
}

#[derive(Serialize)]
struct MatchRequest<'a> {
    queries: MatchQueries<'a>,
}

#[derive(Serialize)]
struct MatchQueries<'a> {
    q1: MatchQuery<'a>,
}

#[derive(Serialize)]
struct MatchQuery<'a> {
    schema: &'static str,
    properties: MatchProperties<'a>,
}

#[derive(Serialize)]
struct MatchProperties<'a> {
    name: Vec<&'a str>,
    #[serde(rename = "leiCode", skip_serializing_if = "Vec::is_empty")]
    lei_code: Vec<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    jurisdiction: Vec<&'a str>,
}

#[derive(Deserialize)]
struct MatchResponse {
    responses: std::collections::HashMap<String, QueryResponse>,
}

#[derive(Deserialize)]
struct QueryResponse {
    #[serde(default)]
    results: Vec<MatchEntity>,
}

#[derive(Deserialize)]
struct MatchEntity {
    #[serde(default)]
    datasets: Vec<String>,
    #[serde(default)]
    last_seen: Option<String>,
    #[serde(default)]
    properties: MatchEntityProps,
}

#[derive(Default, Deserialize)]
struct MatchEntityProps {
    #[serde(rename = "leiCode", default)]
    lei_code: Vec<String>,
    #[serde(rename = "registrationNumber", default)]
    registration_number: Vec<String>,
    #[serde(default)]
    jurisdiction: Vec<String>,
    #[serde(default)]
    topics: Vec<String>,
}

/// OpenSanctions screening client over an injected [`HttpGateway`].
#[derive(Clone)]
pub struct OpenSanctionsClient {
    gateway: HttpGateway,
    api_key: Option<SecretString>,
}

impl std::fmt::Debug for OpenSanctionsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenSanctionsClient")
            .field("has_key", &self.api_key.is_some())
            .finish_non_exhaustive()
    }
}

impl OpenSanctionsClient {
    /// Creates a client around an injected gateway and optional BYOK key.
    #[must_use]
    pub fn new(gateway: HttpGateway, api_key: Option<SecretString>) -> Self {
        Self { gateway, api_key }
    }

    /// Screens an entity profile. Returns `ScreenResult::Unavailable(MissingCredential)` with
    /// zero network calls when no API key is configured.
    pub async fn screen_entity(
        &self,
        profile: &EntityProfile,
        now: Timestamp,
    ) -> Result<ScreenResult, RosettaError> {
        let Some(key) = &self.api_key else {
            tracing::debug!(
                provider = "opensanctions",
                endpoint = "/match/default",
                status = "missing_credential",
                "opensanctions screening skipped"
            );
            return Ok(ScreenResult::Unavailable(
                UnavailableReason::MissingCredential,
            ));
        };

        let subject = if let Some(ref lei) = profile.lei {
            ScreeningSubject::Lei(lei.clone())
        } else if let Some(ref od) = profile.open_data_id {
            ScreeningSubject::OpenData(od.clone())
        } else {
            return Err(RosettaError::InvalidConfig(
                "cannot screen entity without lei or open_data_id",
            ));
        };

        let payload = MatchRequest {
            queries: MatchQueries {
                q1: MatchQuery {
                    schema: "Company",
                    properties: MatchProperties {
                        name: vec![profile.legal_name.as_str()],
                        lei_code: profile
                            .lei
                            .as_ref()
                            .map(|l| l.as_str())
                            .into_iter()
                            .collect(),
                        jurisdiction: profile.jurisdiction.as_deref().into_iter().collect(),
                    },
                },
            },
        };
        let body = sonic_rs::to_vec(&payload).map_err(|_| RosettaError::Parse {
            provider: "opensanctions",
            reason: "failed to serialize match request",
        })?;
        let auth_val = SecretString::new(format!("ApiKey {}", key.expose()));
        let req = GatewayRequest::new("opensanctions", OPENSANCTIONS_MATCH_URL)?
            .with_json_body(body)
            .with_idempotent(true)
            .with_auth(Auth::Header {
                name: "Authorization",
                value: auth_val,
            });

        let resp = match self.gateway.post(&req).await {
            Ok(r) => r,
            Err(crate::error::ProviderError::Throttled { .. }) => {
                return Ok(ScreenResult::Unavailable(UnavailableReason::RateLimited));
            }
            Err(err) => {
                tracing::warn!(
                    provider = "opensanctions",
                    endpoint = "/match/default",
                    "opensanctions request failed"
                );
                return Err(RosettaError::Provider(err));
            }
        };

        let record = parse_match_response(&resp.body, subject, profile, now)?;
        tracing::debug!(
            provider = "opensanctions",
            endpoint = "/match/default",
            status = resp.status,
            "opensanctions screening complete"
        );
        Ok(ScreenResult::Screened(record))
    }
}

/// Parses an OpenSanctions `/match` response applying §4.1.8 deterministic rules.
///
/// Only identifier-exact matches (`leiCode`, or `registrationNumber` + `jurisdiction` matching
/// verified CNPJ/`br` or CIK/`us`) emit a deterministic hit. Natural-person names are never
/// persisted.
pub fn parse_match_response(
    bytes: &[u8],
    subject: ScreeningSubject,
    profile: &EntityProfile,
    now: Timestamp,
) -> Result<ScreeningRecord, RosettaError> {
    let parsed: MatchResponse = sonic_rs::from_slice(bytes).map_err(|_| RosettaError::Parse {
        provider: "opensanctions",
        reason: "invalid match response json",
    })?;
    let results = parsed
        .responses
        .get("q1")
        .map_or(&[][..], |q| q.results.as_slice());

    let mut hit: Option<(SanctionsStatus, String, Timestamp)> = None;
    let mut fuzzy_candidates: u16 = 0;

    for ent in results {
        let exact_lei = profile.lei.as_ref().is_some_and(|lei| {
            ent.properties
                .lei_code
                .iter()
                .any(|c| c.eq_ignore_ascii_case(lei.as_str()))
        });
        let exact_cnpj = profile.cnpj.as_ref().is_some_and(|cnpj| {
            let is_br = ent
                .properties
                .jurisdiction
                .iter()
                .any(|j| j.eq_ignore_ascii_case("br"));
            is_br
                && ent
                    .properties
                    .registration_number
                    .iter()
                    .any(|rn| Cnpj::parse(rn).is_ok_and(|parsed_cnpj| parsed_cnpj == *cnpj))
        });
        let exact_cik = profile.sec_cik.as_ref().is_some_and(|cik| {
            let is_us = ent
                .properties
                .jurisdiction
                .iter()
                .any(|j| j.eq_ignore_ascii_case("us"));
            is_us
                && ent
                    .properties
                    .registration_number
                    .iter()
                    .any(|rn| SecCik::parse(rn).is_ok_and(|parsed_cik| parsed_cik == *cik))
        });

        if !(exact_lei || exact_cnpj || exact_cik) {
            // Name-only (or other non-identifier) match: a Pending fuzzy candidate.
            fuzzy_candidates = fuzzy_candidates.saturating_add(1);
            continue;
        }
        // Identifier-exact match. Only `sanction` / `role.pep` topics flag the subject; an
        // exact match with neither topic is the subject itself without a listed risk, so it
        // is neither a flag nor a fuzzy candidate.
        let status = if ent.properties.topics.iter().any(|t| t == "sanction") {
            SanctionsStatus::Sanctioned
        } else if ent.properties.topics.iter().any(|t| t == "role.pep") {
            SanctionsStatus::PoliticallyExposed
        } else {
            continue;
        };
        let dataset = ent
            .datasets
            .iter()
            .find(|d| !d.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| OPENSANCTIONS_MATCH_SCOPE.to_owned());
        let src_ts = ent
            .last_seen
            .as_deref()
            .and_then(|s| s.parse::<Timestamp>().ok())
            .unwrap_or(now);
        // Prefer Sanctioned over PoliticallyExposed if multiple exact hits exist.
        if hit.is_none() || status == SanctionsStatus::Sanctioned {
            hit = Some((status, dataset, src_ts));
        }
    }

    let (outcome, dataset_version) = match hit {
        Some((status, dataset, source_timestamp)) => {
            let ver = dataset.clone();
            (
                ScreeningOutcome::deterministic_hit(status, dataset, source_timestamp)?,
                ver,
            )
        }
        None => (
            ScreeningOutcome::NoDeterministicHit { fuzzy_candidates },
            OPENSANCTIONS_MATCH_SCOPE.to_owned(),
        ),
    };

    Ok(ScreeningRecord {
        subject,
        outcome,
        dataset_version,
        known_at: now,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::Arc;

    use sentinel_core::rosetta::{EntityKey, GleifParentLinks};
    use sentinel_core::{Lei, ResolutionState};

    use super::*;
    use crate::http::{RawResponse, ScriptedTransport};
    use crate::rate_limit::RateLimiter;
    use crate::rosetta::test_support::synth_lei;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn synth_profile(lei: &str, name: &str) -> EntityProfile {
        EntityProfile {
            entity_key: EntityKey(1),
            open_data_id: None,
            lei: Some(Lei::parse(lei).unwrap()),
            cnpj: None,
            cvm_code: None,
            sec_cik: None,
            legal_name: name.into(),
            jurisdiction: Some("ZZ".into()),
            registration_status: None,
            parents: GleifParentLinks::default(),
            sanctions: None,
            state: ResolutionState::DeterministicVerified,
            known_at: ts("2025-01-01T00:00:00Z"),
            superseded_known_at: None,
        }
    }

    const SYNTHETIC: &str = "SYNTHETIC TEST DATA - invented ids, datasets and companies; not recorded from any API; no real entity.";

    /// One synthetic `/match` result (`q1`) with the given identifier properties and topics.
    fn match_json(props: &str, topics: &str, datasets: &str) -> String {
        format!(
            r#"{{"_synthetic":"{SYNTHETIC}","responses":{{"q1":{{"results":[{{"id":"synthetic-co-0201","schema":"Company","caption":"Fictitious Quartz Holdings SA","datasets":[{datasets}],"last_seen":"2025-02-15T12:00:00Z","properties":{{"name":["Fictitious Quartz Holdings SA"],{props},"topics":[{topics}]}}}}]}}}}}}"#
        )
    }

    fn classify(profile: &EntityProfile, body: &str) -> ScreeningRecord {
        let subject = ScreeningSubject::Lei(profile.lei.clone().unwrap());
        parse_match_response(
            body.as_bytes(),
            subject,
            profile,
            ts("2025-03-10T00:00:00Z"),
        )
        .unwrap()
    }

    #[test]
    fn registration_number_exact_routes_and_near_misses() {
        let cnpj = crate::rosetta::test_support::synth_cnpj("999900000001");
        let cik = SecCik::parse("9990001").unwrap();
        let lei = synth_lei(4);
        let other = synth_lei(5);
        let mut p = synth_profile(lei.as_str(), "Fictitious Quartz Holdings SA");
        p.cnpj = Some(cnpj.clone());
        p.sec_cik = Some(cik.clone());
        let ds = r#""synthetic_sanctions_list""#;
        let sanction = r#""sanction""#;

        // CNPJ + `br`: deterministic hit.
        let br = classify(
            &p,
            &match_json(
                &format!(
                    r#""registrationNumber":["{}"],"jurisdiction":["br"]"#,
                    cnpj.as_str()
                ),
                sanction,
                ds,
            ),
        );
        assert_eq!(
            br.effective_flag().map(|f| f.status),
            Some(SanctionsStatus::Sanctioned)
        );
        // CIK + `us`: deterministic hit (zero-padded or not).
        let us = classify(
            &p,
            &match_json(
                r#""registrationNumber":["9990001"],"jurisdiction":["us"]"#,
                r#""role.pep""#,
                ds,
            ),
        );
        assert_eq!(
            us.effective_flag().map(|f| f.status),
            Some(SanctionsStatus::PoliticallyExposed)
        );

        // Near misses: no flag, counted as one fuzzy candidate each.
        for props in [
            // a different LEI
            format!(r#""leiCode":["{}"],"jurisdiction":["zz"]"#, other.as_str()),
            // the right CNPJ with the wrong jurisdiction
            format!(
                r#""registrationNumber":["{}"],"jurisdiction":["us"]"#,
                cnpj.as_str()
            ),
            // the right CIK with the wrong jurisdiction
            r#""registrationNumber":["9990001"],"jurisdiction":["br"]"#.to_owned(),
        ] {
            let rec = classify(&p, &match_json(&props, sanction, ds));
            assert!(rec.effective_flag().is_none(), "{props}");
            assert_eq!(
                rec.outcome,
                ScreeningOutcome::NoDeterministicHit {
                    fuzzy_candidates: 1
                },
                "{props}"
            );
        }

        // A registration number is only trusted when the profile already stores it.
        let mut bare = p.clone();
        bare.cnpj = None;
        let rec = classify(
            &bare,
            &match_json(
                &format!(
                    r#""registrationNumber":["{}"],"jurisdiction":["br"]"#,
                    cnpj.as_str()
                ),
                sanction,
                ds,
            ),
        );
        assert!(rec.effective_flag().is_none());
    }

    #[test]
    fn exact_match_without_risk_topic_is_neither_flag_nor_fuzzy_and_labels_are_real() {
        let lei = synth_lei(4);
        let p = synth_profile(lei.as_str(), "Fictitious Quartz Holdings SA");
        let lei_prop = format!(r#""leiCode":["{}"]"#, lei.as_str());
        let rec = classify(
            &p,
            &match_json(
                &lei_prop,
                r#""corp.disqualified""#,
                r#""synthetic_registry""#,
            ),
        );
        assert!(rec.effective_flag().is_none());
        assert_eq!(
            rec.outcome,
            ScreeningOutcome::NoDeterministicHit {
                fuzzy_candidates: 0
            }
        );
        assert_eq!(rec.dataset_version, OPENSANCTIONS_MATCH_SCOPE);

        // A hit takes its dataset from the response; with none listed, the queried scope.
        let hit = classify(&p, &match_json(&lei_prop, r#""sanction""#, ""));
        let flag = hit.effective_flag().unwrap();
        assert_eq!(flag.source, OPENSANCTIONS_MATCH_SCOPE);
        assert_eq!(OPENSANCTIONS_MATCH_SCOPE, "default");
        assert!(OPENSANCTIONS_MATCH_URL.ends_with(OPENSANCTIONS_MATCH_SCOPE));
    }

    #[tokio::test(start_paused = true)]
    async fn golden_match_request_body() {
        let transport = ScriptedTransport::new();
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/opensanctions/match_sanctioned_lei.json"
        )));
        let gw = HttpGateway::with_transport(
            Arc::new(transport.clone()),
            RateLimiter::token_bucket(60, 60.0).unwrap(),
        );
        let client = OpenSanctionsClient::new(gw, Some(SecretString::new("TEST-KEY-DO-NOT-LOG")));
        let p = synth_profile("99990000000000000184", "Fictitious Ironwood Trading Ltd");
        client
            .screen_entity(&p, ts("2025-03-10T00:00:00Z"))
            .await
            .unwrap();
        let reqs = transport.requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].method, "POST");
        assert_eq!(reqs[0].url.as_str(), OPENSANCTIONS_MATCH_URL);
        assert_eq!(
            std::str::from_utf8(reqs[0].body.as_deref().unwrap()).unwrap(),
            r#"{"queries":{"q1":{"schema":"Company","properties":{"name":["Fictitious Ironwood Trading Ltd"],"leiCode":["99990000000000000184"],"jurisdiction":["ZZ"]}}}}"#
        );
    }

    #[test]
    fn constants_and_byok_notice_contain_required_clauses() {
        assert_eq!(OPENSANCTIONS_ATTRIBUTION, "OpenSanctions, CC BY-NC 4.0");
        let n = OPENSANCTIONS_BYOK_NOTICE;
        assert!(n.contains("CC BY-NC 4.0"));
        assert!(n.contains("commercial use requires a paid OpenSanctions licence"));
        assert!(n.contains("transmits entity names and LEIs to a third party"));
        assert!(n.contains("api.opensanctions.org"));
        assert!(n.contains("sanctions_enabled = false"));
    }

    #[tokio::test(start_paused = true)]
    async fn missing_key_makes_zero_transport_calls() {
        let transport = ScriptedTransport::new();
        let rl = RateLimiter::token_bucket(60, 1.0).unwrap();
        let gw = HttpGateway::with_transport(Arc::new(transport.clone()), rl);
        let client = OpenSanctionsClient::new(gw, None);
        let profile = synth_profile("99990000000000000184", "Fictitious Ironwood Trading Ltd");
        let res = client
            .screen_entity(&profile, ts("2025-03-01T00:00:00Z"))
            .await
            .unwrap();
        assert_eq!(
            res,
            ScreenResult::Unavailable(UnavailableReason::MissingCredential)
        );
        assert!(transport.requests().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn synthetic_fixtures_classify_sanctioned_pep_name_only_and_empty() {
        let now = ts("2025-03-10T00:00:00Z");
        let transport = ScriptedTransport::new();
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/opensanctions/match_sanctioned_lei.json"
        )));
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/opensanctions/match_pep_lei.json"
        )));
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/opensanctions/match_name_only.json"
        )));
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/opensanctions/match_empty.json"
        )));
        let rl = RateLimiter::token_bucket(60, 60.0).unwrap();
        let gw = HttpGateway::with_transport(Arc::new(transport.clone()), rl);
        let client = OpenSanctionsClient::new(gw, Some(SecretString::new("TEST-KEY-DO-NOT-LOG")));

        // 1. LEI-exact sanction hit
        let p1 = synth_profile("99990000000000000184", "Fictitious Ironwood Trading Ltd");
        match client.screen_entity(&p1, now).await.unwrap() {
            ScreenResult::Screened(rec) => {
                let flag = rec.effective_flag().unwrap();
                assert_eq!(flag.status, SanctionsStatus::Sanctioned);
                assert_eq!(flag.source, "synthetic_sanctions_list");
                // No person/company name persisted in ScreeningRecord
                assert!(!format!("{rec:?}").contains("Fictitious"));
            }
            other => panic!("expected Screened: {other:?}"),
        }

        // 2. LEI-exact PEP hit
        let p2 = synth_profile("99990000000000000281", "Fictitious Alderwood Holdings SA");
        match client.screen_entity(&p2, now).await.unwrap() {
            ScreenResult::Screened(rec) => {
                let flag = rec.effective_flag().unwrap();
                assert_eq!(flag.status, SanctionsStatus::PoliticallyExposed);
                assert_eq!(flag.source, "synthetic_pep_registry");
            }
            other => panic!("expected Screened PEP: {other:?}"),
        }

        // 3. Name-only matches -> NoDeterministicHit with fuzzy_candidates = 2, no flag
        let p3 = synth_profile("99990000000000000378", "Fictitious Birchwood Ventures Corp");
        match client.screen_entity(&p3, now).await.unwrap() {
            ScreenResult::Screened(rec) => {
                assert!(rec.effective_flag().is_none());
                assert_eq!(
                    rec.outcome,
                    ScreeningOutcome::NoDeterministicHit {
                        fuzzy_candidates: 2
                    }
                );
            }
            other => panic!("expected NoDeterministicHit: {other:?}"),
        }

        // 4. Empty result
        match client.screen_entity(&p3, now).await.unwrap() {
            ScreenResult::Screened(rec) => {
                assert!(rec.effective_flag().is_none());
                assert_eq!(
                    rec.outcome,
                    ScreeningOutcome::NoDeterministicHit {
                        fuzzy_candidates: 0
                    }
                );
            }
            other => panic!("expected empty NoDeterministicHit: {other:?}"),
        }

        // Verify POST + body capture (CS-2)
        let reqs = transport.requests();
        assert_eq!(reqs.len(), 4);
        assert!(reqs.iter().all(|r| r.method == "POST" && r.body.is_some()));
    }
}
