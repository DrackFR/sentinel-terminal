//! Authoritative dated listing history coalescer (SPEC-0025 §4.1.10).
//!
//! Turns dated `(namespace, symbol, isin, trade_date)` observations (e.g. B3 COTAHIST)
//! into point-in-time [`TickerAlias`] runs with exact historical `valid_from` / `valid_to`
//! and capture-time `known_at`.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use jiff::tz::Offset;
use jiff::Timestamp;

use crate::entity::{Figi, Isin, ResolutionState};
use crate::provider::ProviderId;
use crate::rosetta::alias::{normalize_alias_symbol, AliasLineage, AliasNamespace, TickerAlias};
use crate::rosetta::evidence::{IdentifierKind, ResolutionEvidence};
use crate::rosetta::exchange::{composite_for_exch_code, composite_for_mic, FigiExchCode};

/// One authoritative dated listing observation (e.g., B3 COTAHIST `CODNEG` + `CODISI` + date).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingObservation {
    pub namespace: AliasNamespace,
    pub symbol: String,
    pub isin: Isin,
    pub trade_date: Date,
    pub source: ProviderId,
}

fn date_to_utc_start(date: Date) -> Option<Timestamp> {
    Offset::UTC.to_timestamp(date.at(0, 0, 0, 0)).ok()
}

fn composite_for_namespace(ns: &AliasNamespace) -> Option<FigiExchCode> {
    match ns {
        AliasNamespace::ExchangeTicker(mic) => composite_for_mic(mic),
        AliasNamespace::FigiExchCode(code) => composite_for_exch_code(code),
        AliasNamespace::Vendor(p) if p.as_str() == "b3_cotahist" || p.as_str() == "brapi" => {
            FigiExchCode::parse("BZ").ok()
        }
        _ => None,
    }
}

/// Coalesces dated listing observations into point-in-time [`TickerAlias`]es.
///
/// - Consecutive trading dates per `(namespace, symbol)` with the same `isin` coalesce into
///   one alias run (`valid_from` = first date in run).
/// - When `isin` changes for the same `(namespace, symbol)`, the prior run's `valid_to` is
///   set to the first date of the next run.
/// - Every alias is stamped with `known_at` (capture instant, preventing look-ahead for
///   backfilled history).
/// - Whenever the observation's namespace maps to a Table B composite (e.g. `BVMF` /
///   `b3_cotahist` -> `BZ`), a scoped `Isin(composite)` alias is also emitted.
#[must_use]
pub fn coalesce_listing_observations(
    obs: &[ListingObservation],
    known_at: Timestamp,
    isin_to_figi: &dyn Fn(&Isin) -> Option<Figi>,
) -> Vec<TickerAlias> {
    let mut grouped: BTreeMap<(AliasNamespace, String), Vec<&ListingObservation>> = BTreeMap::new();
    for item in obs {
        let Ok(sym) = normalize_alias_symbol(&item.symbol) else {
            continue;
        };
        if item.namespace.validate().is_err() {
            continue;
        }
        grouped
            .entry((item.namespace.clone(), sym))
            .or_default()
            .push(item);
    }

    let mut out = Vec::new();
    let mut emitted_isins: BTreeSet<(FigiExchCode, String, Figi)> = BTreeSet::new();

    for ((ns, sym), mut entries) in grouped {
        entries.sort_by_key(|o| o.trade_date);
        // Deduplicate same-date identical ISIN entries.
        let mut runs: Vec<(Isin, Date, ProviderId)> = Vec::new();
        for entry in entries {
            match runs.last() {
                Some((last_isin, last_date, _))
                    if *last_isin == entry.isin && entry.trade_date >= *last_date => {}
                Some((_, last_date, _)) if entry.trade_date == *last_date => {
                    // Two different ISINs on the exact same date: keep deterministic order,
                    // skip non-increasing valid_from.
                }
                _ => runs.push((entry.isin.clone(), entry.trade_date, entry.source.clone())),
            }
        }

        let composite = composite_for_namespace(&ns);
        for i in 0..runs.len() {
            let (ref isin, start_date, ref source) = runs[i];
            let Some(figi) = isin_to_figi(isin) else {
                continue;
            };
            let Some(valid_from) = date_to_utc_start(start_date) else {
                continue;
            };
            let valid_to = runs.get(i + 1).and_then(|(_, next_date, _)| {
                let end = date_to_utc_start(*next_date)?;
                (end > valid_from).then_some(end)
            });
            let lineage = AliasLineage::compute(&ns, &sym, &figi, valid_from);
            let alias = TickerAlias {
                lineage,
                namespace: ns.clone(),
                symbol: sym.clone(),
                canonical_figi: figi.clone(),
                valid_from,
                valid_to,
                known_at,
                superseded_known_at: None,
                state: ResolutionState::DeterministicVerified,
                evidence: ResolutionEvidence::TickerExchangeUnique,
                confidence: None,
                source: source.clone(),
            };
            if alias.validate().is_ok() {
                out.push(alias);
            }

            if let Some(ref comp) = composite {
                let isin_key = (comp.clone(), isin.as_str().to_owned(), figi.clone());
                if emitted_isins.insert(isin_key) {
                    let isin_ns = AliasNamespace::Isin(comp.clone());
                    let isin_lineage =
                        AliasLineage::compute(&isin_ns, isin.as_str(), &figi, valid_from);
                    let isin_alias = TickerAlias {
                        lineage: isin_lineage,
                        namespace: isin_ns,
                        symbol: isin.as_str().to_owned(),
                        canonical_figi: figi,
                        valid_from,
                        valid_to: None,
                        known_at,
                        superseded_known_at: None,
                        state: ResolutionState::DeterministicVerified,
                        evidence: ResolutionEvidence::ExactIdentifier {
                            id_type: IdentifierKind::Isin,
                        },
                        confidence: None,
                        source: source.clone(),
                    };
                    if isin_alias.validate().is_ok() {
                        out.push(isin_alias);
                    }
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::entity::ExchangeMic;
    use jiff::civil::date;

    #[test]
    fn coalesces_ticker_reuse_runs_and_emits_scoped_isin_alias() {
        let bvmf = ExchangeMic::parse("BVMF").unwrap();
        let src = ProviderId::new("b3_cotahist").unwrap();
        let isin_a = Isin::parse("BRPETRACNPR6").unwrap();
        let isin_b = Isin::parse("US0378331005").unwrap();
        let figi_a = Figi::parse("BBG000BF4R45").unwrap();
        let figi_b = Figi::parse("BBG000B9XRY4").unwrap();
        let known_at: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();

        let obs = vec![
            ListingObservation {
                namespace: AliasNamespace::ExchangeTicker(bvmf.clone()),
                symbol: "OLDX3".into(),
                isin: isin_a.clone(),
                trade_date: date(2020, 1, 2),
                source: src.clone(),
            },
            ListingObservation {
                namespace: AliasNamespace::ExchangeTicker(bvmf.clone()),
                symbol: "OLDX3".into(),
                isin: isin_a.clone(),
                trade_date: date(2020, 1, 3),
                source: src.clone(),
            },
            ListingObservation {
                namespace: AliasNamespace::ExchangeTicker(bvmf.clone()),
                symbol: "OLDX3".into(),
                isin: isin_b.clone(),
                trade_date: date(2022, 5, 10),
                source: src,
            },
        ];

        let aliases = coalesce_listing_observations(&obs, known_at, &|isin| {
            if isin == &isin_a {
                Some(figi_a.clone())
            } else if isin == &isin_b {
                Some(figi_b.clone())
            } else {
                None
            }
        });

        let ticker_runs: Vec<_> = aliases
            .iter()
            .filter(|a| matches!(a.namespace, AliasNamespace::ExchangeTicker(_)))
            .collect();
        assert_eq!(ticker_runs.len(), 2);
        assert_eq!(ticker_runs[0].canonical_figi, figi_a);
        assert_eq!(
            ticker_runs[0].valid_from,
            "2020-01-02T00:00:00Z".parse::<Timestamp>().unwrap()
        );
        assert_eq!(
            ticker_runs[0].valid_to,
            Some("2022-05-10T00:00:00Z".parse::<Timestamp>().unwrap())
        );
        assert_eq!(ticker_runs[0].known_at, known_at);
        assert_eq!(ticker_runs[1].canonical_figi, figi_b);
        assert_eq!(ticker_runs[1].valid_to, None);

        let isin_aliases: Vec<_> = aliases
            .iter()
            .filter(|a| matches!(a.namespace, AliasNamespace::Isin(_)))
            .collect();
        assert_eq!(isin_aliases.len(), 2);
        assert!(isin_aliases
            .iter()
            .all(|a| a.namespace == AliasNamespace::Isin(FigiExchCode::parse("BZ").unwrap())));
    }
}
