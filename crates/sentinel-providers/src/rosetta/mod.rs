//! Entity resolution ("Rosetta Stone") connectors and orchestration service (SPEC-0025 §4.3).
//!
//! Ships three `ProviderManifest` connectors (`openfigi`, `gleif`, `opensanctions`), the
//! bulk-only fixture adapter (`opendata`, with `notice.toml` and no `provider.toml`, A1.3),
//! and [`RosettaService`].

pub mod error;
pub mod gleif;
pub mod opendata;
pub mod openfigi;
pub mod opensanctions;
#[cfg(test)]
mod perf;
pub mod service;
mod single_flight;
pub mod vendor_rules;

use sentinel_core::ProviderManifest;

use crate::registry::ProviderRegistry;

pub use error::RosettaError;
pub use gleif::{GleifClient, GleifL1Record, GLEIF_MAX_L1_BATCH, RECEITA_FEDERAL_RA_CODE};
pub use opendata::{
    FixtureOpenDataSource, OpenDataRecord, OpenDataSource, OpenDataSourceNotice, OPENDATA_NOTICE,
    OPENDATA_NOTICE_TOML,
};
pub use openfigi::{
    classify_asset_class, invalid_figi_rows_total, keyed_rate_limiter, keyless_rate_limiter,
    parse_mapping_response, unmapped_security_type_total, unscoped_rows_total,
    OpenFigiCandidateGroup, OpenFigiClient, OpenFigiConfig, OpenFigiJob, OpenFigiJobOutcome,
    OpenFigiRow, OPENFIGI_KEYED_BURST, OPENFIGI_KEYED_MAX_JOBS, OPENFIGI_KEYED_PERIOD,
    OPENFIGI_KEYED_REQUESTS, OPENFIGI_KEYLESS_BURST, OPENFIGI_KEYLESS_MAX_JOBS,
    OPENFIGI_KEYLESS_PERIOD, OPENFIGI_KEYLESS_REQUESTS,
};
pub use opensanctions::{
    parse_match_response, OpenSanctionsClient, ScreenResult, OPENSANCTIONS_ATTRIBUTION,
    OPENSANCTIONS_BYOK_NOTICE,
};
pub use service::{
    EntityIdentifiers, MaintenanceReport, RosettaConfig, RosettaGateways, RosettaService,
};
pub use vendor_rules::{apply_vendor_rule, vendor_rule_missing_total};

/// Bundled Rosetta manifests (3 network providers; OpenData.org is bulk-only and absent).
pub const ROSETTA_BUNDLED: [(&str, &str); 3] = [
    ("openfigi", openfigi::OPENFIGI_MANIFEST_TOML),
    ("gleif", gleif::GLEIF_MANIFEST_TOML),
    ("opensanctions", opensanctions::OPENSANCTIONS_MANIFEST_TOML),
];

/// Registers the three Rosetta provider manifests (`openfigi`, `gleif`, `opensanctions`)
/// into `registry`.
pub fn register_rosetta_providers(registry: &mut ProviderRegistry) -> Result<(), RosettaError> {
    for (_, raw) in ROSETTA_BUNDLED {
        let manifest = ProviderManifest::from_toml_str(raw)?;
        registry.register(manifest)?;
    }
    Ok(())
}

/// Offline test helpers shared by the Rosetta test modules (synthetic identifiers only).
#[cfg(test)]
pub(crate) mod test_support {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::sync::{Arc, Mutex};

    use jiff::Timestamp;
    use sentinel_core::{Cnpj, Lei};

    use crate::http::{HttpGateway, RawResponse, ScriptedTransport};
    use crate::rate_limit::RateLimiter;

    pub(crate) fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    /// Gateway with a generous limiter (pacing is not under test).
    pub(crate) fn fast_gw(t: &ScriptedTransport) -> HttpGateway {
        HttpGateway::with_transport(
            Arc::new(t.clone()),
            RateLimiter::token_bucket(500, 500.0).unwrap(),
        )
    }

    pub(crate) fn http_404() -> RawResponse {
        RawResponse {
            status: 404,
            retry_after: None,
            body: Vec::new(),
        }
    }

    /// Checksum-valid synthetic LEI with the reserved `9999` prefix (ISO 17442 mod 97-10).
    pub(crate) fn synth_lei(n: u64) -> Lei {
        let base = format!("9999{n:014}");
        let mut rem: u64 = 0;
        for b in base.bytes() {
            rem = (rem * 10 + u64::from(b - b'0')) % 97;
        }
        let check = 98 - (rem * 100) % 97;
        Lei::parse(&format!("{base}{check:02}")).unwrap()
    }

    /// Checksum-valid synthetic CNPJ from a 12-digit base (mod 11, legacy weights).
    pub(crate) fn synth_cnpj(base: &str) -> Cnpj {
        fn dv(digits: &[u32], weights: &[u32]) -> u32 {
            let sum: u32 = digits.iter().zip(weights).map(|(d, w)| d * w).sum();
            let r = sum % 11;
            if r < 2 {
                0
            } else {
                11 - r
            }
        }
        let mut digits: Vec<u32> = base.bytes().map(|b| u32::from(b - b'0')).collect();
        let d1 = dv(&digits, &[5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2]);
        digits.push(d1);
        let d2 = dv(&digits, &[6, 5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2]);
        Cnpj::parse(&format!("{base}{d1}{d2}")).unwrap()
    }

    /// Minimal synthetic GLEIF `/lei-records` list document (JSON:API shape of the recorded
    /// fixtures): `(lei, legal name, jurisdiction, registration status)`.
    pub(crate) fn gleif_l1_json(records: &[(&Lei, &str, &str, &str)]) -> String {
        let rows: Vec<String> = records
            .iter()
            .map(|(lei, name, jur, status)| {
                format!(
                    r#"{{"type":"lei-records","id":"{l}","attributes":{{"lei":"{l}","entity":{{"legalName":{{"name":"{name}"}},"jurisdiction":"{jur}","registeredAs":null,"registeredAt":null}},"registration":{{"status":"{status}"}}}}}}"#,
                    l = lei.as_str()
                )
            })
            .collect();
        format!(r#"{{"data":[{}]}}"#, rows.join(","))
    }

    /// Manually stepped clock.
    #[derive(Debug)]
    pub(crate) struct StepClock(pub(crate) Mutex<Timestamp>);

    impl StepClock {
        pub(crate) fn new(at: Timestamp) -> Arc<Self> {
            Arc::new(Self(Mutex::new(at)))
        }

        pub(crate) fn set(&self, at: Timestamp) {
            *self.0.lock().unwrap() = at;
        }
    }

    impl crate::official::clock::Clock for StepClock {
        fn now(&self) -> Timestamp {
            *self.0.lock().unwrap()
        }
    }

    #[test]
    fn synthetic_identifier_helpers_produce_valid_ids() {
        assert_eq!(synth_lei(1).as_str(), "99990000000000000184");
        assert_eq!(synth_lei(3).as_str(), "99990000000000000378");
        assert_eq!(synth_cnpj("999900000001").as_str().len(), 14);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use jiff::{SignedDuration, Timestamp};
    use sentinel_core::rosetta::{
        classify_exchange_token, ExchangeToken, FigiExchCode, IdentityLookup, IdentityResolution,
        LookupHint, MemoryRosettaStore,
    };
    use sentinel_core::{Cnpj, Figi, Lei, ProviderId, SecCik};

    use super::*;
    use crate::http::{HttpGateway, RawResponse, ScriptedTransport, SecretString};
    use crate::official::clock::FixedClock;
    use crate::rate_limit::RateLimiter;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn fast_gw(t: &ScriptedTransport) -> HttpGateway {
        HttpGateway::with_transport(
            Arc::new(t.clone()),
            RateLimiter::token_bucket(500, 500.0).unwrap(),
        )
    }

    #[test]
    fn rosetta_manifests_parse_and_register_cleanly() {
        let mut reg = ProviderRegistry::new();
        register_rosetta_providers(&mut reg).unwrap();
        assert_eq!(reg.len(), 3);

        let of = reg.manifest(&ProviderId::new("openfigi").unwrap()).unwrap();
        assert!(!of.byok_required);
        assert!(!of.commercial_redistribution_allowed); // A1.4

        let gl = reg.manifest(&ProviderId::new("gleif").unwrap()).unwrap();
        assert!(!gl.byok_required);
        assert!(gl.commercial_redistribution_allowed);

        let os = reg
            .manifest(&ProviderId::new("opensanctions").unwrap())
            .unwrap();
        assert!(os.byok_required);
        assert!(!os.commercial_redistribution_allowed);

        assert!(reg
            .manifest(&ProviderId::new("opendata").unwrap())
            .is_none());
    }

    #[test]
    fn synthetic_fixtures_carry_marker_and_synthetic_prefixes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/rosetta/fixtures");
        let mut checked = 0usize;
        for dir_name in ["opensanctions", "opendata"] {
            let dir = root.join(dir_name);
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                // First key check, independent of line endings / indentation (CRLF checkouts).
                let first_key = text
                    .trim_start()
                    .strip_prefix('{')
                    .map(str::trim_start)
                    .unwrap_or_default();
                assert!(
                    first_key.starts_with("\"_synthetic\""),
                    "first key must be _synthetic: {}",
                    path.display()
                );
                let val: sonic_rs::Value = sonic_rs::from_str(&text).unwrap();
                assert!(
                    sonic_rs::JsonContainerTrait::as_object(&val)
                        .unwrap()
                        .get(&"_synthetic")
                        .is_some(),
                    "{}",
                    path.display()
                );
                // Verify all ids start with synthetic- and all datasets with synthetic_
                if dir_name == "opensanctions" {
                    let responses = sonic_rs::JsonContainerTrait::as_object(&val)
                        .unwrap()
                        .get(&"responses")
                        .unwrap();
                    for (_, qres) in sonic_rs::JsonContainerTrait::as_object(responses).unwrap() {
                        let results = sonic_rs::JsonContainerTrait::as_object(qres)
                            .unwrap()
                            .get(&"results")
                            .unwrap();
                        for item in sonic_rs::JsonContainerTrait::as_array(results).unwrap() {
                            let obj = sonic_rs::JsonContainerTrait::as_object(item).unwrap();
                            let id =
                                sonic_rs::JsonValueTrait::as_str(obj.get(&"id").unwrap()).unwrap();
                            assert!(id.starts_with("synthetic-"), "bad id {id}");
                            for ds in sonic_rs::JsonContainerTrait::as_array(
                                obj.get(&"datasets").unwrap(),
                            )
                            .unwrap()
                            {
                                let d = sonic_rs::JsonValueTrait::as_str(ds).unwrap();
                                assert!(d.starts_with("synthetic_"), "bad dataset {d}");
                            }
                        }
                    }
                } else {
                    let records = sonic_rs::JsonContainerTrait::as_object(&val)
                        .unwrap()
                        .get(&"records")
                        .unwrap();
                    for item in sonic_rs::JsonContainerTrait::as_array(records).unwrap() {
                        let obj = sonic_rs::JsonContainerTrait::as_object(item).unwrap();
                        let id = sonic_rs::JsonValueTrait::as_str(obj.get(&"id").unwrap()).unwrap();
                        assert!(id.starts_with("synthetic-od-"), "bad opendata id {id}");
                    }
                }
                checked += 1;
            }
        }
        assert!(checked >= 5, "expected at least 5 synthetic fixture files");
    }

    #[tokio::test(start_paused = true)]
    async fn service_single_flight_vendor_rules_enrichment_and_non_demoting_revalidation() {
        let t_of = ScriptedTransport::new();
        let t_gl = ScriptedTransport::new();
        let t_os = ScriptedTransport::new();
        let now = ts("2025-03-01T00:00:00Z");

        // 1. Single-flight collapses 50 concurrent identical lookups into 1 OpenFIGI POST
        t_of.push_after(
            Duration::from_millis(20),
            RawResponse::ok(include_str!("fixtures/openfigi/mapping_petr4_bz.json")),
        );
        let svc = Arc::new(
            RosettaService::open(
                MemoryRosettaStore::new(),
                RosettaGateways {
                    openfigi: fast_gw(&t_of),
                    gleif: fast_gw(&t_gl),
                    opensanctions: fast_gw(&t_os),
                },
                None,
                RosettaConfig {
                    enrichment_queue_capacity: 2,
                    ..RosettaConfig::default()
                },
                Arc::new(FixedClock(now)),
            )
            .await
            .unwrap(),
        );

        let lookup = IdentityLookup::new(
            "PETR4",
            LookupHint::User {
                exchange: Some(ExchangeToken::FigiExch(FigiExchCode::parse("BZ").unwrap())),
            },
            None,
            now,
        )
        .unwrap();
        let mut handles = Vec::new();
        for _ in 0..50 {
            let s = Arc::clone(&svc);
            let q = lookup.clone();
            handles.push(tokio::spawn(async move { s.resolve(&q).await }));
        }
        let mut resolved_figi = None;
        for h in handles {
            match h.await.unwrap() {
                IdentityResolution::Resolved(r) => {
                    assert_eq!(r.issuer_open_data_id, None, "opendata: None stays None");
                    resolved_figi = Some(r.family.canonical);
                }
                other => panic!("expected Resolved: {other:?}"),
            }
        }
        let petr4_figi = resolved_figi.unwrap();
        assert_eq!(t_of.requests().len(), 1, "50 concurrent lookups -> 1 POST");
        assert!(
            t_gl.requests().is_empty() && t_os.requests().is_empty(),
            "enrichment must never run on resolve() path"
        );

        // 2. Vendor rules: brapi:PETR4 and eodhd:PETR4.SA resolve to same canonical FIGI
        t_of.push(RawResponse::ok(include_str!(
            "fixtures/openfigi/mapping_petr4_bz.json"
        )));
        let r_brapi = svc
            .resolve_vendor_batch(&ProviderId::new("brapi").unwrap(), &["PETR4".into()])
            .await;
        let r_eodhd = svc
            .resolve_vendor_batch(&ProviderId::new("eodhd").unwrap(), &["PETR4.SA".into()])
            .await;
        match (&r_brapi[0], &r_eodhd[0]) {
            (IdentityResolution::Resolved(a), IdentityResolution::Resolved(b)) => {
                assert_eq!(a.family.canonical, petr4_figi);
                assert_eq!(b.family.canonical, petr4_figi);
            }
            other => panic!("expected both vendor rules resolved: {other:?}"),
        }

        // 3. Unknown exchange token -> NotFound with zero vendor calls
        let reqs_before = t_of.requests().len();
        let unk_exch = IdentityLookup::new(
            "PETR4",
            LookupHint::User {
                exchange: Some(classify_exchange_token("NO_SUCH_EXCH")),
            },
            None,
            now,
        )
        .unwrap();
        assert_eq!(svc.resolve(&unk_exch).await, IdentityResolution::NotFound);
        assert_eq!(t_of.requests().len(), reqs_before);

        // 4. Bounded enrichment queue drops oldest when capacity (2) is exceeded
        t_of.push(RawResponse::ok(include_str!(
            "fixtures/openfigi/mapping_taee11_bz.json"
        )));
        t_of.push(RawResponse::ok(include_str!(
            "fixtures/openfigi/mapping_hglg11_bz.json"
        )));
        t_of.push(RawResponse::ok(include_str!(
            "fixtures/openfigi/mapping_aapl34_bz.json"
        )));
        for sym in ["TAEE11", "HGLG11", "AAPL34"] {
            let q = IdentityLookup::new(
                sym,
                LookupHint::User {
                    exchange: Some(ExchangeToken::FigiExch(FigiExchCode::parse("BZ").unwrap())),
                },
                None,
                now,
            )
            .unwrap();
            assert!(matches!(
                svc.resolve(&q).await,
                IdentityResolution::Resolved(_)
            ));
        }
        assert_eq!(svc.enrichment_queue_len(), 2);
        assert!(svc.enrichment_dropped_total() >= 1);

        // 5. CIK never triggers GLEIF registeredAs
        let gl_before = t_gl.requests().len();
        svc.link_entity_identifiers(EntityIdentifiers {
            sec_cik: Some(SecCik::parse("320193").unwrap()),
            ..EntityIdentifiers::default()
        })
        .await
        .unwrap();
        assert_eq!(
            t_gl.requests().len(),
            gl_before,
            "SEC CIK must never build a GLEIF registeredAs request"
        );

        // 6. Revalidation on TTL expiry never demotes verified alias
        let report = svc.maintenance_tick(10).await.unwrap();
        assert!(report.enriched >= 1);
        let after_ttl = now
            .checked_add(SignedDuration::from_hours(30 * 24))
            .unwrap();
        let q_later = IdentityLookup::new(
            "PETR4",
            LookupHint::User {
                exchange: Some(ExchangeToken::FigiExch(FigiExchCode::parse("BZ").unwrap())),
            },
            None,
            after_ttl,
        )
        .unwrap();
        assert!(matches!(
            svc.index().load().resolve(&q_later),
            IdentityResolution::Resolved(_)
        ));
    }

    #[derive(Debug)]
    struct StepClock(Mutex<Timestamp>);
    impl crate::official::clock::Clock for StepClock {
        fn now(&self) -> Timestamp {
            *self.0.lock().unwrap()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn recorded_isin_us0378331005_multi_composite_end_to_end_and_opendata_fixture() {
        let t_of = ScriptedTransport::new();
        let t_gl = ScriptedTransport::new();
        let t_os = ScriptedTransport::new();
        let now = ts("2025-03-01T00:00:00Z");
        let t_enrich = ts("2025-03-01T00:01:00Z");

        t_of.push(RawResponse::ok(include_str!(
            "fixtures/openfigi/mapping_isin_us0378331005.json"
        )));
        t_gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/filter_isin_aapl.json"
        )));
        t_gl.push(RawResponse {
            status: 404,
            retry_after: None,
            body: Vec::new(),
        });
        t_gl.push(RawResponse {
            status: 404,
            retry_after: None,
            body: Vec::new(),
        });
        t_gl.push(RawResponse {
            status: 404,
            retry_after: None,
            body: Vec::new(),
        });
        t_gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/l2_exception_natural_persons.json"
        )));

        let od: Arc<dyn OpenDataSource> = Arc::new(FixtureOpenDataSource::bundled().unwrap());
        let svc = RosettaService::open(
            MemoryRosettaStore::new(),
            RosettaGateways {
                openfigi: fast_gw(&t_of),
                gleif: fast_gw(&t_gl),
                opensanctions: fast_gw(&t_os),
            },
            Some(od),
            RosettaConfig::default(),
            Arc::new(FixedClock(now)),
        )
        .await
        .unwrap();

        // Unscoped US0378331005 -> Ambiguous { candidates: n >= 2 }, zero conflicts
        let q_unscoped = IdentityLookup::new(
            "US0378331005",
            LookupHint::User { exchange: None },
            None,
            now,
        )
        .unwrap();
        match svc.resolve(&q_unscoped).await {
            IdentityResolution::Ambiguous { candidates } => assert!(candidates >= 2),
            other => panic!("expected Ambiguous for unscoped ISIN: {other:?}"),
        }
        assert_eq!(svc.index().load().conflicts_total(), 0);

        // US / XNAS -> US composite
        let q_us = IdentityLookup::new(
            "US0378331005",
            LookupHint::User {
                exchange: Some(classify_exchange_token("XNAS")),
            },
            None,
            now,
        )
        .unwrap();
        let us_figi = match svc.resolve(&q_us).await {
            IdentityResolution::Resolved(r) => r.family.canonical,
            other => panic!("expected US composite: {other:?}"),
        };
        assert_eq!(us_figi, Figi::parse("BBG000B9XRY4").unwrap());

        // XETR / GY / GR -> German composite (distinct from US)
        for tok in ["XETR", "GY", "GR"] {
            let q_de = IdentityLookup::new(
                "US0378331005",
                LookupHint::User {
                    exchange: Some(classify_exchange_token(tok)),
                },
                None,
                now,
            )
            .unwrap();
            match svc.resolve(&q_de).await {
                IdentityResolution::Resolved(r) => {
                    assert_eq!(r.family.canonical, Figi::parse("BBG000DGZJ27").unwrap());
                    assert_ne!(r.family.canonical, us_figi);
                }
                other => panic!("{tok}: expected GR composite: {other:?}"),
            }
        }

        // Enqueue enrichment via a fresh scoped lookup or verify OpenData cross-reference via maintenance_tick
        let t_of2 = ScriptedTransport::new();
        t_of2.push(RawResponse::ok(include_str!(
            "fixtures/openfigi/mapping_isin_us0378331005.json"
        )));
        let clock2 = Arc::new(StepClock(Mutex::new(now)));
        let svc2 = RosettaService::open(
            MemoryRosettaStore::new(),
            RosettaGateways {
                openfigi: fast_gw(&t_of2),
                gleif: fast_gw(&t_gl),
                opensanctions: fast_gw(&t_os),
            },
            Some(Arc::new(FixtureOpenDataSource::bundled().unwrap())),
            RosettaConfig::default(),
            Arc::clone(&clock2) as Arc<dyn crate::official::clock::Clock>,
        )
        .await
        .unwrap();
        assert!(matches!(
            svc2.resolve(&q_us).await,
            IdentityResolution::Resolved(_)
        ));
        *clock2.0.lock().unwrap() = t_enrich;
        let rep = svc2.maintenance_tick(5).await.unwrap();
        assert_eq!(rep.enriched, 1);
        assert_eq!(
            svc2.index()
                .load()
                .instrument_record_at(&us_figi, now)
                .unwrap()
                .issuer_lei,
            None
        );
        let enriched = svc2
            .index()
            .load()
            .instrument_record_at(&us_figi, t_enrich)
            .cloned()
            .unwrap();
        assert_eq!(
            enriched.issuer_lei,
            Some(Lei::parse("HWUPKR0MPOU8FGXBT394").unwrap())
        );
        assert_eq!(
            enriched.issuer_open_data_id,
            Some(sentinel_core::OpenDataId::parse("synthetic-od-0002").unwrap())
        );
    }

    /// S5 (§7): drives every Rosetta path once with sensitive inputs and asserts none of
    /// them reaches any captured `tracing` event. Uses the crate's single global TRACE
    /// subscriber (`capture_logs`), so callsite interest caching cannot hide an event.
    #[cfg(sentinel_has_stream)]
    #[tokio::test(start_paused = true)]
    async fn s5_tracing_capture_never_logs_secrets_symbols_identifiers_or_names() {
        use crate::error::TransportKind;
        use crate::rosetta::test_support::{gleif_l1_json, http_404, synth_lei};
        use crate::stream::test_support::{capture_logs, logged};
        use sentinel_core::rosetta::{RosettaStore, ScreeningOutcome, ScreeningSubject};
        use sentinel_core::SanctionsStatus;

        let (_guard, buf) = capture_logs();

        let now = ts("2025-03-01T00:00:00Z");
        let secret_key = "TEST-KEY-DO-NOT-LOG";
        let t_of = ScriptedTransport::new();
        let t_gl = ScriptedTransport::new();
        let t_os = ScriptedTransport::new();

        // Synthetic screening subjects (the LEIs of the synthetic OpenSanctions fixtures).
        let ironwood = synth_lei(1);
        let birchwood = synth_lei(3);
        assert_eq!(ironwood.as_str(), "99990000000000000184");
        assert_eq!(birchwood.as_str(), "99990000000000000378");

        // OpenFIGI, in call order. The timeout comes last: its retries drain the script.
        for body in [
            include_str!("fixtures/openfigi/mapping_petr4_bz.json"),
            include_str!("fixtures/openfigi/mapping_taee11_bz.json"),
            include_str!("fixtures/openfigi/mapping_aapl_us.json"),
            include_str!("fixtures/openfigi/mapping_isin_us0378331005.json"),
            include_str!("fixtures/openfigi/mapping_not_found.json"),
            include_str!("fixtures/openfigi/mapping_error_element.json"),
            include_str!("fixtures/openfigi/mapping_length_mismatch.json"),
        ] {
            t_of.push(RawResponse::ok(body));
        }
        t_of.push_transport_error(TransportKind::Timeout);

        // GLEIF, in call order: CNPJ link, then enrichment (ISIN->LEI + L2, then the two
        // synthetic entities: L1 + L2 each).
        t_gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/registered_as_br.json"
        )));
        t_gl.push(RawResponse::ok(include_str!(
            "fixtures/gleif/filter_isin_aapl.json"
        )));
        for _ in 0..4 {
            t_gl.push(http_404());
        }
        for (lei, name) in [
            (&ironwood, "Fictitious Ironwood Trading Ltd"),
            (&birchwood, "Fictitious Birchwood Ventures Corp"),
        ] {
            t_gl.push(RawResponse::ok(gleif_l1_json(&[(
                lei, name, "ZZ", "ISSUED",
            )])));
            for _ in 0..4 {
                t_gl.push(http_404());
            }
        }

        // OpenSanctions, in call order: the ISIN issuer (empty), the LEI-exact sanction hit,
        // the name-only match.
        for body in [
            include_str!("fixtures/opensanctions/match_empty.json"),
            include_str!("fixtures/opensanctions/match_sanctioned_lei.json"),
            include_str!("fixtures/opensanctions/match_name_only.json"),
        ] {
            t_os.push(RawResponse::ok(body));
        }

        let store = Arc::new(MemoryRosettaStore::new());
        let svc = RosettaService::open(
            SharedStore(Arc::clone(&store)),
            RosettaGateways {
                openfigi: fast_gw(&t_of),
                gleif: fast_gw(&t_gl),
                opensanctions: fast_gw(&t_os),
            },
            None,
            RosettaConfig {
                openfigi_key: Some(SecretString::new(secret_key)),
                opensanctions_key: Some(SecretString::new(secret_key)),
                sanctions_enabled: true,
                ..RosettaConfig::default()
            },
            Arc::new(FixedClock(now)),
        )
        .await
        .unwrap();
        let hint = |code: &str| LookupHint::User {
            exchange: Some(ExchangeToken::FigiExch(FigiExchCode::parse(code).unwrap())),
        };
        let q = |sym: &str, code: &str| IdentityLookup::new(sym, hint(code), None, now).unwrap();
        let brapi = ProviderId::new("brapi").unwrap();

        // Resolve, vendor batch, identifier, NotFound + negative-cache repeat, per-job error.
        assert!(matches!(
            svc.resolve(&q("PETR4", "BZ")).await,
            IdentityResolution::Resolved(_)
        ));
        assert!(matches!(
            svc.resolve_vendor_batch(&brapi, &["TAEE11".into()]).await[0],
            IdentityResolution::Resolved(_)
        ));
        assert!(matches!(
            svc.resolve(&q("AAPL", "US")).await,
            IdentityResolution::Resolved(_)
        ));
        assert!(matches!(
            svc.resolve(&q("US0378331005", "US")).await,
            IdentityResolution::Resolved(_)
        ));
        for _ in 0..2 {
            assert_eq!(
                svc.resolve(&q("NOTFOUNDX", "US")).await,
                IdentityResolution::NotFound
            );
        }
        assert!(matches!(
            svc.resolve(&q("ERRSYM", "US")).await,
            IdentityResolution::Unavailable { .. }
        ));
        // Length mismatch (two jobs, one element) and a transport timeout.
        let mismatch = svc
            .resolve_vendor_batch(&brapi, &["VALE3".into(), "ITUB4".into()])
            .await;
        assert!(mismatch
            .iter()
            .all(|r| matches!(r, IdentityResolution::Unavailable { .. })));
        assert!(matches!(
            svc.resolve(&q("TIMEOUTX", "US")).await,
            IdentityResolution::Unavailable { .. }
        ));
        assert!(t_of.requests().len() >= 8, "every OpenFIGI step was driven");

        // CNPJ link (GLEIF registeredAs).
        let cnpj = Cnpj::parse("10.474.433/0001-32").unwrap();
        svc.link_entity_identifiers(EntityIdentifiers {
            cnpj: Some(cnpj),
            ..EntityIdentifiers::default()
        })
        .await
        .unwrap();

        // Enrichment + screening: deterministic LEI hit and name-only match.
        for lei in [&ironwood, &birchwood] {
            svc.enqueue_enrichment_for_test(
                Figi::parse("BBG000BF4R45").unwrap(),
                None,
                Some(lei.clone()),
            );
        }
        let report = svc.maintenance_tick(50).await.unwrap();
        assert_eq!(report.screened, 3);
        let idx = svc.index().load();
        assert_eq!(
            idx.sanctions_flag_at(&ScreeningSubject::Lei(ironwood.clone()), now)
                .map(|f| f.status),
            Some(SanctionsStatus::Sanctioned),
            "the deterministic screening hit was driven"
        );
        assert!(idx
            .sanctions_flag_at(&ScreeningSubject::Lei(birchwood.clone()), now)
            .is_none());
        drop(idx);
        let snap = store.snapshot().await.unwrap();
        assert!(snap.screenings.iter().any(|s| s.outcome
            == ScreeningOutcome::NoDeterministicHit {
                fuzzy_candidates: 2
            }));
        assert_eq!(t_os.requests().len(), 3);

        let captured = logged(&buf);
        assert!(
            !captured.trim().is_empty(),
            "S5 tracing capture must not be empty"
        );
        for expected in ["openfigi", "gleif", "opensanctions", "rosetta"] {
            assert!(
                captured.contains(expected),
                "capture misses the `{expected}` path:\n{captured}"
            );
        }
        let lower = captured.to_ascii_lowercase();
        for forbidden in [
            "test-key-do-not-log",
            "petr4",
            "taee11",
            "aapl",
            "us0378331005",
            "notfoundx",
            "errsym",
            "vale3",
            "itub4",
            "timeoutx",
            "10474433000132",
            "10.474.433",
            "926900c34b1c7a051465",
            "saitro",
            "hwupkr0mpou8fgxbt394",
            "apple",
            "99990000000000000184",
            "99990000000000000378",
            "fictitious",
            "ironwood",
            "birchwood",
        ] {
            assert!(
                !lower.contains(forbidden),
                "S5 violation: `{forbidden}` leaked into tracing output:\n{captured}"
            );
        }
    }

    /// Store handle shared between the service and the test (inspection only).
    struct SharedStore(Arc<MemoryRosettaStore>);

    impl sentinel_core::rosetta::RosettaStore for SharedStore {
        type Error = sentinel_core::CoreError;

        async fn apply(
            &self,
            batch: sentinel_core::rosetta::RosettaWriteBatch,
        ) -> Result<sentinel_core::rosetta::Generation, Self::Error> {
            self.0.apply(batch).await
        }

        async fn snapshot(&self) -> Result<sentinel_core::rosetta::RosettaSnapshot, Self::Error> {
            self.0.snapshot().await
        }

        async fn delta_since(
            &self,
            g: sentinel_core::rosetta::Generation,
        ) -> Result<sentinel_core::rosetta::RosettaDelta, Self::Error> {
            self.0.delta_since(g).await
        }

        async fn negative(
            &self,
            ns: &sentinel_core::rosetta::AliasNamespace,
            symbol: &str,
            not_before: Timestamp,
        ) -> Result<Option<sentinel_core::rosetta::NegativeReason>, Self::Error> {
            self.0.negative(ns, symbol, not_before).await
        }

        async fn stale(
            &self,
            older_than: Timestamp,
            limit: u32,
        ) -> Result<Vec<sentinel_core::rosetta::StaleItem>, Self::Error> {
            self.0.stale(older_than, limit).await
        }
    }
}
