//! Release-mode performance and RAM gates for `sentinel_core::rosetta` (SPEC-0025 §5: P1, P2, P3).
//!
//! Run with:
//! `cargo test -p sentinel-core --release --locked rosetta::perf -- --ignored --nocapture`

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::time::Instant;

use jiff::Timestamp;

use crate::datahub::AssetClass;
use crate::entity::{ExchangeMic, Figi, Lei, ResolutionState};
use crate::provider::ProviderId;
use crate::rosetta::alias::{AliasLineage, AliasNamespace, TickerAlias};
use crate::rosetta::evidence::ResolutionEvidence;
use crate::rosetta::exchange::{ExchangeToken, FigiExchCode};
use crate::rosetta::family::FigiFamily;
use crate::rosetta::gleif::{GleifParentLinks, GleifRegistrationStatus};
use crate::rosetta::index::RosettaIndex;
use crate::rosetta::lookup::{
    EntityProfile, IdentityLookup, IdentityResolution, InstrumentRecord, LookupHint,
};
use crate::rosetta::store::{EntityKey, Generation, RosettaSnapshot, StoredAlias};

/// P3 RAM gate: 64 MB in decimal megabytes (SPEC-0025 §5).
const P3_GATE_BYTES: usize = 64_000_000;

/// Deterministic valid FIGI generator (no vowels in first 2 chars, 3rd char 'G', valid check digit).
fn synth_figi(n: u64) -> Figi {
    const CONSONANTS: &[u8] = b"BCDFGHJKLMNPQRSTVWXYZ0123456789";
    const ALNUM: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut bytes = [0u8; 12];
    bytes[0] = CONSONANTS[((n / 1_000_000) as usize) % CONSONANTS.len()];
    bytes[1] = CONSONANTS[((n / 50_000) as usize) % CONSONANTS.len()];
    bytes[2] = b'G';
    let mut rem = n;
    for b in bytes[3..11].iter_mut().rev() {
        *b = ALNUM[(rem % 36) as usize];
        rem /= 36;
    }
    let mut sum = 0u32;
    for (i, &b) in bytes[..11].iter().enumerate() {
        let v = if b.is_ascii_digit() {
            u32::from(b - b'0')
        } else {
            u32::from(b - b'A') + 10
        };
        let mut x = if i % 2 == 1 { v * 2 } else { v };
        while x > 0 {
            sum += x % 10;
            x /= 10;
        }
    }
    let check = (10 - sum % 10) % 10;
    bytes[11] = b'0' + (check as u8);
    let s = std::str::from_utf8(&bytes).unwrap();
    Figi::parse(s).unwrap()
}

/// Deterministic valid ISO 17442 LEI generator.
fn synth_lei(n: u64) -> Lei {
    let prefix = format!("999900{n:012}");
    let mut rem: u32 = 0;
    for b in prefix.bytes().chain(*b"00") {
        let v = if b.is_ascii_digit() {
            u32::from(b - b'0')
        } else {
            u32::from(b - b'A') + 10
        };
        rem = if v >= 10 {
            (rem * 100 + v) % 97
        } else {
            (rem * 10 + v) % 97
        };
    }
    let check = 98 - rem;
    let full = format!("{prefix}{check:02}");
    Lei::parse(&full).unwrap()
}

fn large_snapshot() -> (RosettaSnapshot, Vec<String>, Timestamp) {
    const N_INSTRUMENTS: usize = 50_000;
    const N_ALIASES: usize = 120_000;
    const N_ENTITIES: usize = 20_000;

    let t0: Timestamp = "2024-01-01T00:00:00Z".parse().unwrap();
    let t1: Timestamp = "2025-01-01T00:00:00Z".parse().unwrap();
    let src = ProviderId::new("openfigi").unwrap();
    let us = FigiExchCode::parse("US").unwrap();
    let ns_us = AliasNamespace::FigiExchCode(us);
    let ns_vendor = AliasNamespace::Vendor(ProviderId::new("eodhd").unwrap());
    let xnas = ExchangeMic::parse("XNAS").unwrap();

    let mut entities = Vec::with_capacity(N_ENTITIES);
    let mut leis = Vec::with_capacity(N_ENTITIES);
    for i in 0..N_ENTITIES {
        let lei = synth_lei(i as u64 + 1);
        leis.push(lei.clone());
        entities.push(EntityProfile {
            entity_key: EntityKey(i as i64 + 1),
            open_data_id: None,
            lei: Some(lei),
            cnpj: None,
            cvm_code: None,
            sec_cik: None,
            legal_name: format!("E{i}"),
            jurisdiction: Some("US".into()),
            registration_status: Some(GleifRegistrationStatus::Issued),
            parents: GleifParentLinks::default(),
            sanctions: None,
            state: ResolutionState::DeterministicVerified,
            known_at: t0,
            superseded_known_at: None,
        });
    }

    let mut instruments = Vec::with_capacity(N_INSTRUMENTS);
    let mut figis = Vec::with_capacity(N_INSTRUMENTS);
    let mut symbols = Vec::with_capacity(N_INSTRUMENTS);
    for i in 0..N_INSTRUMENTS {
        let f = synth_figi(i as u64 + 1);
        figis.push(f.clone());
        symbols.push(format!("T{i:05}"));
        instruments.push(InstrumentRecord {
            family: FigiFamily::canonical_only(f),
            name: None,
            security_type: None,
            security_type2: None,
            isin: None,
            cusip: None,
            sedol: None,
            exchange: Some(xnas.clone()),
            currency: None,
            asset_class: Some(AssetClass::Eq),
            issuer_lei: Some(leis[i % N_ENTITIES].clone()),
            issuer_open_data_id: None,
            state: ResolutionState::DeterministicVerified,
            source: src.clone(),
            known_at: t0,
            superseded_known_at: None,
        });
    }

    let mut aliases = Vec::with_capacity(N_ALIASES);
    let mut vid = 1i64;
    for i in 0..N_INSTRUMENTS {
        let sym = &symbols[i];
        let f = &figis[i];
        // Exchange alias
        aliases.push(StoredAlias {
            version_id: vid,
            alias: TickerAlias {
                lineage: AliasLineage::compute(&ns_us, sym, f, t0),
                namespace: ns_us.clone(),
                symbol: sym.clone(),
                canonical_figi: f.clone(),
                valid_from: t0,
                valid_to: None,
                known_at: t0,
                superseded_known_at: None,
                state: ResolutionState::DeterministicVerified,
                evidence: ResolutionEvidence::TickerExchangeUnique,
                confidence: None,
                source: src.clone(),
            },
        });
        vid += 1;
        // Vendor alias
        aliases.push(StoredAlias {
            version_id: vid,
            alias: TickerAlias {
                lineage: AliasLineage::compute(&ns_vendor, sym, f, t0),
                namespace: ns_vendor.clone(),
                symbol: sym.clone(),
                canonical_figi: f.clone(),
                valid_from: t0,
                valid_to: None,
                known_at: t0,
                superseded_known_at: None,
                state: ResolutionState::DeterministicVerified,
                evidence: ResolutionEvidence::VendorRule {
                    provider: ProviderId::new("eodhd").unwrap(),
                },
                confidence: None,
                source: src.clone(),
            },
        });
        vid += 1;
    }
    // Additional 20k historical closed aliases to reach 120k total aliases
    for (i, f) in figis.iter().enumerate().take(N_ALIASES - 2 * N_INSTRUMENTS) {
        let sym = format!("H{i:05}");
        aliases.push(StoredAlias {
            version_id: vid,
            alias: TickerAlias {
                lineage: AliasLineage::compute(&ns_us, &sym, f, t0),
                namespace: ns_us.clone(),
                symbol: sym,
                canonical_figi: f.clone(),
                valid_from: t0,
                valid_to: Some(t1),
                known_at: t0,
                superseded_known_at: None,
                state: ResolutionState::DeterministicVerified,
                evidence: ResolutionEvidence::TickerExchangeUnique,
                confidence: None,
                source: src.clone(),
            },
        });
        vid += 1;
    }

    (
        RosettaSnapshot {
            generation: Generation(1),
            instruments,
            aliases,
            entities,
            screenings: Vec::new(),
        },
        symbols,
        t1,
    )
}

#[test]
#[ignore = "SPEC-0025 §5 P1/P2/P3 release-mode perf & RAM gate"]
fn p1_p2_p3_large_fixture_index_gates() {
    let (snap, symbols, t1) = large_snapshot();
    assert_eq!(snap.instruments.len(), 50_000);
    assert_eq!(snap.aliases.len(), 120_000);
    assert_eq!(snap.entities.len(), 20_000);

    // P2: RosettaIndex::from_snapshot < 400 ms
    let t_start = Instant::now();
    let idx = RosettaIndex::from_snapshot(snap).unwrap();
    let p2_ms = t_start.elapsed().as_secs_f64() * 1e3;

    // P3: RosettaIndex::approx_heap_bytes() <= 64 MB (decimal: 64,000,000 bytes)
    let heap_bytes = idx.approx_heap_bytes();
    let p3_mb = heap_bytes as f64 / 1e6;

    // P1: RosettaIndex::resolve p95 < 10 us across 100k random lookups incl. PIT as_of
    let us = ExchangeToken::FigiExch(FigiExchCode::parse("US").unwrap());
    let t_past: Timestamp = "2024-06-01T00:00:00Z".parse().unwrap();
    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    let mut timings_ns = Vec::with_capacity(100_000);
    let mut hits = 0usize;
    for i in 0..100_000usize {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let sym = if i % 5 == 0 {
            format!("H{:05}", (seed as usize) % 20_000)
        } else {
            symbols[(seed as usize) % symbols.len()].clone()
        };
        let as_of = if i % 2 == 0 { t_past } else { t1 };
        let q = IdentityLookup {
            symbol: sym,
            namespace_hint: LookupHint::User {
                exchange: Some(us.clone()),
            },
            asset_class: None,
            as_of,
        };
        let start = Instant::now();
        let res = idx.resolve(&q);
        timings_ns.push(start.elapsed().as_nanos() as u64);
        if matches!(res, IdentityResolution::Resolved(_)) {
            hits += 1;
        }
    }
    timings_ns.sort_unstable();
    let p95_ns = timings_ns[(timings_ns.len() * 95) / 100];
    let p1_us = p95_ns as f64 / 1e3;

    println!(
        "PERF_CORE P1_resolve_p95_us={p1_us:.3} (gate <10.0) hits={hits} | P2_from_snapshot_ms={p2_ms:.2} (gate <400.0) | P3_heap_mb={p3_mb:.2} (gate <=64.0 MB = {P3_GATE_BYTES} bytes, bytes={heap_bytes})"
    );
    assert!(p1_us < 10.0, "P1 exceeded 10 us: {p1_us:.3} us");
    assert!(p2_ms < 400.0, "P2 exceeded 400 ms: {p2_ms:.2} ms");
    assert!(
        heap_bytes <= P3_GATE_BYTES,
        "P3 exceeded 64 MB: {p3_mb:.2} MB ({heap_bytes} bytes)"
    );
}
