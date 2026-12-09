//! GLEIF LEI Level 1 and Level 2 connector (SPEC-0025 §4.3.3, Amendment A1.2).
//!
//! CC0 public domain data, 60 req/min rate limit. Level 2 enrichment runs exclusively in
//! background `maintenance_tick` and never on the interactive `resolve_identity` path.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use jiff::Timestamp;
use sentinel_core::rosetta::{
    GleifParentLink, GleifParentLinks, GleifRegistrationStatus, ParentReportingException,
};
use sentinel_core::{Cnpj, Isin, Lei, ParentRelationType, ParentRelationship};
use serde::Deserialize;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::rosetta::error::RosettaError;

/// Embedded `gleif/provider.toml` manifest.
pub const GLEIF_MANIFEST_TOML: &str = include_str!("provider.toml");

/// GLEIF JSON:API base URL.
pub const GLEIF_API_BASE: &str = "https://api.gleif.org/api/v1";

/// Maximum LEIs per Level 1 batch request (§4.3.3).
pub const GLEIF_MAX_L1_BATCH: usize = 200;

/// Frozen GLEIF registration-authority code for Receita Federal / CNPJ (Amendment A1.2).
/// Binary-verified against recorded `GET /registration-authorities/RA000681`.
pub const RECEITA_FEDERAL_RA_CODE: &str = "RA000681";

/// Parsed GLEIF Level 1 record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GleifL1Record {
    pub lei: Lei,
    pub legal_name: String,
    pub jurisdiction: Option<String>,
    pub registered_as: Option<String>,
    pub registered_at_id: Option<String>,
    pub registration_status: GleifRegistrationStatus,
}

#[derive(Deserialize)]
struct LeiListResponse {
    #[serde(default)]
    data: Vec<RawLeiRecord>,
}

#[derive(Deserialize)]
struct SingleLeiResponse {
    data: RawLeiRecord,
}

#[derive(Deserialize)]
struct RawLeiRecord {
    id: String,
    attributes: RawLeiAttributes,
}

#[derive(Deserialize)]
struct RawLeiAttributes {
    entity: RawEntity,
    registration: RawRegistration,
}

#[derive(Deserialize)]
struct RawEntity {
    #[serde(rename = "legalName")]
    legal_name: RawLegalName,
    jurisdiction: Option<String>,
    #[serde(rename = "registeredAs")]
    registered_as: Option<String>,
    #[serde(rename = "registeredAt")]
    registered_at: Option<RawRegisteredAt>,
}

#[derive(Deserialize)]
struct RawLegalName {
    name: String,
}

#[derive(Deserialize)]
struct RawRegisteredAt {
    id: Option<String>,
}

#[derive(Deserialize)]
struct RawRegistration {
    status: String,
}

#[derive(Deserialize)]
struct ExceptionResponse {
    data: RawExceptionData,
}

#[derive(Deserialize)]
struct RawExceptionData {
    attributes: RawExceptionAttrs,
}

#[derive(Deserialize)]
struct RawExceptionAttrs {
    reason: Option<String>,
}

fn parse_l1_list(bytes: &[u8]) -> Result<Vec<GleifL1Record>, RosettaError> {
    let resp: LeiListResponse = sonic_rs::from_slice(bytes).map_err(|_| RosettaError::Parse {
        provider: "gleif",
        reason: "invalid lei-records list json",
    })?;
    let mut out = Vec::with_capacity(resp.data.len());
    for raw in resp.data {
        let Ok(lei) = Lei::parse(&raw.id) else {
            continue;
        };
        out.push(GleifL1Record {
            lei,
            legal_name: raw.attributes.entity.legal_name.name,
            jurisdiction: raw.attributes.entity.jurisdiction,
            registered_as: raw.attributes.entity.registered_as,
            registered_at_id: raw.attributes.entity.registered_at.and_then(|r| r.id),
            registration_status: GleifRegistrationStatus::parse(
                &raw.attributes.registration.status,
            ),
        });
    }
    Ok(out)
}

/// GLEIF LEI Level 1 / Level 2 client over an injected [`HttpGateway`].
#[derive(Clone, Debug)]
pub struct GleifClient {
    gateway: HttpGateway,
}

impl GleifClient {
    /// Creates a client around an injected gateway.
    #[must_use]
    pub fn new(gateway: HttpGateway) -> Self {
        Self { gateway }
    }

    /// Fetches Level 1 records in batches of at most [`GLEIF_MAX_L1_BATCH`] (200) validated LEIs.
    pub async fn fetch_l1_batch(&self, leis: &[Lei]) -> Result<Vec<GleifL1Record>, RosettaError> {
        let mut all = Vec::with_capacity(leis.len());
        for chunk in leis.chunks(GLEIF_MAX_L1_BATCH) {
            let filter_val = chunk.iter().map(Lei::as_str).collect::<Vec<_>>().join(",");
            let req = GatewayRequest::new("gleif", &format!("{GLEIF_API_BASE}/lei-records"))?
                .with_query("filter[lei]", filter_val)
                .with_query("page[size]", GLEIF_MAX_L1_BATCH.to_string());
            let resp = self.gateway.get(&req).await?;
            tracing::debug!(
                provider = "gleif",
                endpoint = "/api/v1/lei-records",
                batch = chunk.len(),
                status = resp.status,
                "gleif l1 batch complete"
            );
            all.extend(parse_l1_list(&resp.body)?);
        }
        Ok(all)
    }

    /// Deterministic issuer link from an ISIN (`GET /lei-records?filter[isin]=<ISIN>`).
    /// Returns `Some` ONLY when exactly one record is returned (`GleifIsinMapping`).
    pub async fn lookup_by_isin(&self, isin: &Isin) -> Result<Option<GleifL1Record>, RosettaError> {
        let req = GatewayRequest::new("gleif", &format!("{GLEIF_API_BASE}/lei-records"))?
            .with_query("filter[isin]", isin.as_str());
        let resp = self.gateway.get(&req).await?;
        let mut records = parse_l1_list(&resp.body)?;
        tracing::debug!(
            provider = "gleif",
            endpoint = "/api/v1/lei-records",
            status = resp.status,
            matches = records.len(),
            "gleif isin lookup complete"
        );
        if records.len() == 1 {
            Ok(records.pop())
        } else {
            Ok(None)
        }
    }

    /// Deterministic CNPJ link (Brazil only, `filter[entity.jurisdiction]=BR`).
    ///
    /// Links ONLY when all four conditions hold (§4.3.3, A1.2):
    /// 1. exactly one record is returned;
    /// 2. `entity.jurisdiction == "BR"`;
    /// 3. `entity.registeredAs` reduced to alphanumeric digits equals `cnpj`;
    /// 4. `entity.registeredAt.id == RECEITA_FEDERAL_RA_CODE` (`"RA000681"`).
    pub async fn lookup_by_cnpj(&self, cnpj: &Cnpj) -> Result<Option<GleifL1Record>, RosettaError> {
        let req = GatewayRequest::new("gleif", &format!("{GLEIF_API_BASE}/lei-records"))?
            .with_query("filter[entity.registeredAs]", cnpj.as_str())
            .with_query("filter[entity.jurisdiction]", "BR");
        let resp = self.gateway.get(&req).await?;
        let mut records = parse_l1_list(&resp.body)?;
        tracing::debug!(
            provider = "gleif",
            endpoint = "/api/v1/lei-records",
            status = resp.status,
            matches = records.len(),
            "gleif cnpj lookup complete"
        );
        if records.len() != 1 {
            return Ok(None);
        }
        let rec = records.remove(0);
        let jur_ok = rec
            .jurisdiction
            .as_deref()
            .is_some_and(|j| j.eq_ignore_ascii_case("BR"));
        let ra_ok = rec
            .registered_at_id
            .as_deref()
            .is_some_and(|ra| ra == RECEITA_FEDERAL_RA_CODE);
        let reg_digits_ok = rec.registered_as.as_deref().is_some_and(|raw| {
            let compact: String = raw
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_uppercase())
                .collect();
            compact == cnpj.as_str()
        });
        if jur_ok && ra_ok && reg_digits_ok {
            Ok(Some(rec))
        } else {
            Ok(None)
        }
    }

    /// Fetches Level 2 direct and ultimate parent links (plus reporting exceptions on 404).
    pub async fn fetch_l2_parents(
        &self,
        lei: &Lei,
        now: Timestamp,
    ) -> Result<GleifParentLinks, RosettaError> {
        let direct = self
            .fetch_one_parent(
                lei,
                "direct-parent",
                "direct-parent-reporting-exception",
                ParentRelationType::DirectConsolidation,
                now,
            )
            .await?;
        let ultimate = self
            .fetch_one_parent(
                lei,
                "ultimate-parent",
                "ultimate-parent-reporting-exception",
                ParentRelationType::UltimateConsolidation,
                now,
            )
            .await?;
        Ok(GleifParentLinks { direct, ultimate })
    }

    async fn fetch_one_parent(
        &self,
        lei: &Lei,
        rel_path: &'static str,
        exc_path: &'static str,
        rel_type: ParentRelationType,
        now: Timestamp,
    ) -> Result<GleifParentLink, RosettaError> {
        let url = format!("{GLEIF_API_BASE}/lei-records/{}/{rel_path}", lei.as_str());
        let req = GatewayRequest::new("gleif", &url)?;
        // Rule S5: GLEIF L2 embeds the LEI in the URL path; silence gateway URL logging
        // for this call and emit a redacted template-path debug event instead.
        match WithoutTracing(Box::pin(self.gateway.get(&req))).await {
            Ok(resp) => {
                tracing::debug!(
                    provider = "gleif",
                    endpoint = rel_path,
                    status = resp.status,
                    "gleif l2 parent lookup complete"
                );
                let parsed: SingleLeiResponse =
                    sonic_rs::from_slice(&resp.body).map_err(|_| RosettaError::Parse {
                        provider: "gleif",
                        reason: "invalid l2 parent json",
                    })?;
                let parent_lei = Lei::parse(&parsed.data.id)?;
                Ok(GleifParentLink {
                    relationship: ParentRelationship::KnownParent {
                        parent_lei,
                        relationship_type: rel_type,
                    },
                    reporting_exception: None,
                    known_at: now,
                })
            }
            Err(ProviderError::Status { status: 404, .. }) => {
                tracing::debug!(
                    provider = "gleif",
                    endpoint = rel_path,
                    status = 404u16,
                    "gleif l2 parent not reported"
                );
                let exc_url = format!("{GLEIF_API_BASE}/lei-records/{}/{exc_path}", lei.as_str());
                let exc_req = GatewayRequest::new("gleif", &exc_url)?;
                let reporting_exception =
                    match WithoutTracing(Box::pin(self.gateway.get(&exc_req))).await {
                        Ok(resp) => {
                            tracing::debug!(
                                provider = "gleif",
                                endpoint = exc_path,
                                status = resp.status,
                                "gleif l2 reporting exception lookup complete"
                            );
                            let parsed: ExceptionResponse = sonic_rs::from_slice(&resp.body)
                                .map_err(|_| RosettaError::Parse {
                                    provider: "gleif",
                                    reason: "invalid l2 reporting exception json",
                                })?;
                            parsed
                                .data
                                .attributes
                                .reason
                                .as_deref()
                                .map(ParentReportingException::parse)
                        }
                        Err(ProviderError::Status { status: 404, .. }) => None,
                        Err(err) => return Err(RosettaError::Provider(err)),
                    };
                Ok(GleifParentLink {
                    relationship: ParentRelationship::NoReportedParent,
                    reporting_exception,
                    known_at: now,
                })
            }
            Err(err) => Err(RosettaError::Provider(err)),
        }
    }
}

/// Polls a future with `tracing` silenced so path-embedded identifiers (GLEIF L2 LEIs)
/// never reach gateway debug logs (Rule S5).
///
/// Why it exists: GLEIF Level 2 puts the LEI in the URL *path*
/// (`/lei-records/{lei}/direct-parent`), and `HttpGateway` logs the request path on its
/// response, retry and 429 lines (it redacts query strings and bodies, not path segments).
/// The protected gateway cannot be changed here, so the L2 call alone runs with a no-op
/// dispatcher, and this module emits its own event with the endpoint *template* instead
/// (`endpoint = "direct-parent"`, never the LEI).
///
/// Cost (a known deviation): every gateway event of those calls, including retry and
/// throttle warnings, is dropped. Only the L2 calls are wrapped; Level 1 sends the LEI in
/// the query string, which the gateway already redacts.
struct WithoutTracing<F>(Pin<Box<F>>);

impl<F: Future> Future for WithoutTracing<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let none = tracing::Dispatch::none();
        tracing::dispatcher::with_default(&none, || self.0.as_mut().poll(cx))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::Arc;

    use super::*;
    use crate::http::{RawResponse, ScriptedTransport};
    use crate::rate_limit::RateLimiter;

    #[derive(Deserialize)]
    struct RaResponse {
        data: RaData,
    }
    #[derive(Deserialize)]
    struct RaData {
        attributes: RaAttrs,
    }
    #[derive(Deserialize)]
    struct RaAttrs {
        code: String,
        #[serde(rename = "localName")]
        local_name: Option<String>,
        jurisdictions: Vec<RaJur>,
    }
    #[derive(Deserialize)]
    struct RaJur {
        #[serde(rename = "countryCode")]
        country_code: String,
    }

    #[test]
    fn receita_federal_ra_code_binary_verification_against_recorded_fixture() {
        assert_eq!(RECEITA_FEDERAL_RA_CODE, "RA000681");
        assert_ne!(RECEITA_FEDERAL_RA_CODE, "RA000024");
        let parsed: RaResponse =
            sonic_rs::from_str(include_str!("../fixtures/gleif/ra_ra000681.json")).unwrap();
        assert_eq!(parsed.data.attributes.code, RECEITA_FEDERAL_RA_CODE);
        assert!(parsed
            .data
            .attributes
            .jurisdictions
            .iter()
            .any(|j| j.country_code == "BR"));
        assert_eq!(
            parsed.data.attributes.local_name.as_deref(),
            Some("Cadastro Nacional da Pessoa Jurídica")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn l1_batch_of_201_leis_is_two_requests_of_200_and_1() {
        let transport = ScriptedTransport::new();
        let gw = HttpGateway::with_transport(
            Arc::new(transport.clone()),
            RateLimiter::token_bucket(200, 200.0).unwrap(),
        );
        let client = GleifClient::new(gw);
        let leis: Vec<Lei> = (100..301)
            .map(crate::rosetta::test_support::synth_lei)
            .collect();
        assert_eq!(leis.len(), 201);
        for _ in 0..2 {
            transport.push(RawResponse::ok(r#"{"data":[]}"#));
        }
        client.fetch_l1_batch(&leis).await.unwrap();

        let reqs = transport.requests();
        assert_eq!(reqs.len(), 2);
        let lists: Vec<Vec<String>> = reqs
            .iter()
            .map(|r| {
                let (_, v) = r
                    .url
                    .query_pairs()
                    .find(|(k, _)| k == "filter[lei]")
                    .unwrap();
                v.split(',').map(str::to_owned).collect()
            })
            .collect();
        assert_eq!(lists[0].len(), 200);
        assert_eq!(lists[1].len(), 1);
        let sent: Vec<&str> = lists.iter().flatten().map(String::as_str).collect();
        let expected: Vec<&str> = leis.iter().map(Lei::as_str).collect();
        assert_eq!(sent, expected, "every LEI sent once, in order");
        assert!(reqs.iter().all(|r| r
            .url
            .query_pairs()
            .any(|(k, v)| k == "page[size]" && v == "200")));
    }

    #[tokio::test(start_paused = true)]
    async fn l1_batch_isin_cnpj_and_l2_fixtures_behave_per_spec() {
        let transport = ScriptedTransport::new();
        let rl = RateLimiter::token_bucket(200, 200.0).unwrap();
        let gw = HttpGateway::with_transport(Arc::new(transport.clone()), rl);
        let client = GleifClient::new(gw);

        // 1. L1 batch > 200 splits into chunks <= 200
        let aapl = Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap();
        let leis = vec![aapl.clone(); 201];
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/gleif/l1_batch.json"
        )));
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/gleif/l1_lapsed.json"
        )));
        let batch = client.fetch_l1_batch(&leis).await.unwrap();
        assert_eq!(transport.requests().len(), 2);
        assert!(batch
            .iter()
            .any(|r| r.registration_status == GleifRegistrationStatus::Lapsed));

        // 2. filter[isin] links only on exactly 1 record
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/gleif/filter_isin_aapl.json"
        )));
        let isin_hit = client
            .lookup_by_isin(&Isin::parse("US0378331005").unwrap())
            .await
            .unwrap();
        assert_eq!(isin_hit.unwrap().lei, aapl);

        // 2 records -> None
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/gleif/l1_batch.json"
        )));
        assert!(client
            .lookup_by_isin(&Isin::parse("US0378331005").unwrap())
            .await
            .unwrap()
            .is_none());

        // 3. CNPJ registeredAs with RA000681 -> Some; mutated RA -> None
        let br_fixture = include_str!("../fixtures/gleif/registered_as_br.json");
        let parsed_br = parse_l1_list(br_fixture.as_bytes()).unwrap();
        let cnpj = Cnpj::parse(parsed_br[0].registered_as.as_deref().unwrap()).unwrap();
        transport.push(RawResponse::ok(br_fixture));
        let cnpj_hit = client.lookup_by_cnpj(&cnpj).await.unwrap();
        assert_eq!(cnpj_hit.unwrap().lei, parsed_br[0].lei);
        let last_url = transport.requests().last().unwrap().url.as_str().to_owned();
        assert!(
            last_url.contains("filter%5Bentity.jurisdiction%5D=BR")
                || last_url.contains("filter[entity.jurisdiction]=BR")
        );

        let wrong_ra = br_fixture.replace("RA000681", "RA000059");
        transport.push(RawResponse::ok(wrong_ra));
        assert!(client.lookup_by_cnpj(&cnpj).await.unwrap().is_none());

        // 4. L2: direct parent present, ultimate 404 + NATURAL_PERSONS
        let now: Timestamp = "2025-03-01T00:00:00Z".parse().unwrap();
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/gleif/l2_direct_parent_present.json"
        )));
        transport.push(RawResponse {
            status: 404,
            retry_after: None,
            body: Vec::new(),
        });
        transport.push(RawResponse::ok(include_str!(
            "../fixtures/gleif/l2_exception_natural_persons.json"
        )));
        let parents = client.fetch_l2_parents(&aapl, now).await.unwrap();
        assert!(matches!(
            parents.direct.relationship,
            ParentRelationship::KnownParent {
                relationship_type: ParentRelationType::DirectConsolidation,
                ..
            }
        ));
        assert_eq!(
            parents.ultimate.relationship,
            ParentRelationship::NoReportedParent
        );
        assert_eq!(
            parents.ultimate.reporting_exception,
            Some(ParentReportingException::NaturalPersons)
        );
        assert_eq!(
            parents.independence(),
            sentinel_core::rosetta::IndependenceKnowledge::Unknown
        );

        // 5. L2: 404 + 404 (no exception)
        for _ in 0..4 {
            transport.push(RawResponse {
                status: 404,
                retry_after: None,
                body: Vec::new(),
            });
        }
        let no_exc = client.fetch_l2_parents(&aapl, now).await.unwrap();
        assert_eq!(
            no_exc.direct.relationship,
            ParentRelationship::NoReportedParent
        );
        assert!(no_exc.direct.reporting_exception.is_none());
        assert_eq!(
            no_exc.ultimate.relationship,
            ParentRelationship::NoReportedParent
        );
        assert!(no_exc.ultimate.reporting_exception.is_none());
    }
}
