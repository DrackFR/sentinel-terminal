//! SPEC-0033 (`macro_intl`) global series address-layer adapter for the five US prefixes
//! (`BLS`, `BEA`, `EIA`, `FISCAL`, `CFTC`, SPEC-0034 §4.2.6).
//!
//! This file is the only item inside `macro_us` that names `crate::macro_intl`. The private
//! [`UsHandler`] implements [`NamespacedPrefix`] (and therefore `PrefixHandler` via the
//! blanket impl), delegating grammar validation exclusively to [`normalize_us_code`].

use std::sync::Arc;

use crate::macro_intl::error::truncate_echo;
use crate::macro_intl::{AddressError, GlobalSeriesResolver, NamespacedPrefix};

use super::ids::{normalize_us_code, UsPrefix, US_PREFIXES};

fn template_for(prefix: &'static str) -> &'static str {
    match prefix {
        "BLS" => "BLS:<SERIES_ID>[/AAVG]",
        "BEA" => "BEA:<DATASET>/<TABLE>/<SERIES_CODE>/<FREQ>",
        "EIA" => "EIA:<SERIES_ID>.<FREQ>",
        "FISCAL" => "FISCAL:<DATASET>/<KEY>",
        "CFTC" => "CFTC:<REPORT>/<VARIANT>/<CODE>/<MEASURE>",
        _ => "<PREFIX>:<CODE>",
    }
}

struct UsHandler(&'static UsPrefix);

impl NamespacedPrefix for UsHandler {
    fn prefix(&self) -> &'static str {
        self.0.prefix
    }

    fn namespace(&self) -> &'static str {
        self.0.namespace
    }

    fn provider_id(&self) -> &'static str {
        self.0.provider_id
    }

    /// Calls `normalize_us_code(prefix, code)`. Any `ProviderError` maps to the
    /// `AddressError` whose `code()` is `"address.syntax"`. The message echoes at most
    /// 64 bytes of input and never the `ProviderError` text. The 128-byte limit is
    /// enforced by SPEC-0033's external-code check and blanket impl (`address.too_long`).
    fn normalize(&self, code: &str) -> Result<String, AddressError> {
        normalize_us_code(self.0.prefix, code).map_err(|_| AddressError::Syntax {
            template: template_for(self.0.prefix),
            detail: "invalid US macro series code",
            hint: Some(truncate_echo(code).to_owned()),
        })
    }
}

/// Registers the five US handlers (`BLS`, `BEA`, `EIA`, `FISCAL`, `CFTC`), replacing their
/// `PrefixNotImplemented` entries in `resolver` (SPEC-0034 §4.2.6).
///
/// Fails with `address.duplicate_handler` if called twice on the same resolver.
pub fn register_us_prefixes(resolver: &mut GlobalSeriesResolver) -> Result<(), AddressError> {
    for prefix in &US_PREFIXES {
        resolver.register(Arc::new(UsHandler(prefix)))?;
    }
    Ok(())
}

#[cfg(all(test, sentinel_has_macro_intl))]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use sentinel_core::SeriesId;

    use super::*;
    use crate::macro_intl::{scan_refs, AddressTarget, REGISTRABLE_PREFIXES};

    fn sid(s: &str) -> SeriesId {
        SeriesId::new(s).unwrap()
    }

    #[test]
    fn register_us_prefixes_round_trip() {
        let builtin_examples: &[(&str, &str)] = &[
            ("wb:NY.GDP.MKTP.KD.ZG/BRA", "worldbank"),
            ("dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change", "dbnomics"),
            ("dbn:ECB/EXR/M.USD.EUR.SP00.A", "dbnomics"),
            ("estat:PRC_HICP_MINR/M.RCH_A.TOTAL.EA", "eurostat"),
            (
                "oecd:OECD.SDD.STES/DSD_STES@DF_CLI/USA.M.LI.IX._Z.AA.IX._Z.H",
                "oecd",
            ),
            ("bis:WS_CBPOL/M.US", "bis"),
        ];

        // Sanity: all five US prefixes match SPEC-0033's closed REGISTRABLE_PREFIXES.
        for p in &US_PREFIXES {
            assert!(
                REGISTRABLE_PREFIXES.contains(&p.prefix),
                "US prefix {} not in REGISTRABLE_PREFIXES",
                p.prefix
            );
        }

        let mut resolver = GlobalSeriesResolver::with_builtin();
        // Before registration, US prefixes report address.prefix_not_implemented.
        assert_eq!(
            resolver.parse("BLS:CUUR0000SA0").unwrap_err().code(),
            "address.prefix_not_implemented"
        );
        let before_builtin: Vec<Option<&'static str>> = builtin_examples
            .iter()
            .map(|(id, _)| resolver.provider_for(&sid(id)))
            .collect();

        register_us_prefixes(&mut resolver).unwrap();

        // 1. BLS canonical parse + alias round-trip.
        let bls = resolver.parse("BLS:CUUR0000SA0").unwrap();
        assert_eq!(bls.series_id.as_str(), "bls:CUUR0000SA0");
        assert_eq!(bls.prefix, "BLS");
        assert_eq!(bls.provider_id, "bls");
        assert_eq!(
            bls.target,
            AddressTarget::External {
                code: "CUUR0000SA0".into()
            }
        );
        assert_eq!(resolver.alias(&bls.series_id).unwrap(), "BLS:CUUR0000SA0");
        assert_eq!(resolver.from_series_id(&bls.series_id).unwrap(), bls);

        // 2. CFTC with trailing '+' (SPEC-0033 §4.2.1 External rule) + alias + scan_refs.
        let cftc = resolver.parse("CFTC:tff/fo/13874+/lev_money_net").unwrap();
        assert_eq!(cftc.series_id.as_str(), "cftc:tff/fo/13874+/lev_money_net");
        assert_eq!(cftc.prefix, "CFTC");
        assert_eq!(cftc.provider_id, "cftc_cot");
        assert_eq!(
            cftc.target,
            AddressTarget::External {
                code: "tff/fo/13874+/lev_money_net".into()
            }
        );
        assert_eq!(
            resolver.alias(&cftc.series_id).unwrap(),
            "CFTC:tff/fo/13874+/lev_money_net"
        );
        assert_eq!(resolver.from_series_id(&cftc.series_id).unwrap(), cftc);
        let refs = scan_refs(
            &resolver,
            "{CFTC:tff/fo/13874+/lev_money_net} - {BLS:CUUR0000SA0}",
        )
        .unwrap();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].1.series_id, cftc.series_id);
        assert_eq!(refs[1].1.series_id, bls.series_id);

        // 3. Remaining three US prefixes (BEA, EIA, FISCAL) round-trip + provider_for.
        let bea = resolver
            .parse("bea:niunderlyingdetail/U20405/DPCERG/M")
            .unwrap();
        assert_eq!(
            bea.series_id.as_str(),
            "bea:NIUnderlyingDetail/U20405/DPCERG/M"
        );
        assert_eq!(bea.provider_id, "bea");
        assert_eq!(
            resolver.alias(&bea.series_id).unwrap(),
            "BEA:NIUnderlyingDetail/U20405/DPCERG/M"
        );

        let eia = resolver.parse("eia:pet.rwtc.d").unwrap();
        assert_eq!(eia.series_id.as_str(), "eia:PET.RWTC.D");
        assert_eq!(eia.provider_id, "eia");
        assert_eq!(resolver.alias(&eia.series_id).unwrap(), "EIA:PET.RWTC.D");

        assert_eq!(
            resolver.provider_for(&sid("fiscal:dtp/total")),
            Some("fiscal_data")
        );
        let fiscal = resolver.parse("FISCAL:dtp/total").unwrap();
        assert_eq!(fiscal.series_id.as_str(), "fiscal:dtp/total");
        assert_eq!(
            resolver.alias(&fiscal.series_id).unwrap(),
            "FISCAL:dtp/total"
        );

        // 4. Every SPEC-0033 §4.2.2 built-in example's provider_for is unchanged (disjoint ownership).
        for (idx, (id, want_provider)) in builtin_examples.iter().enumerate() {
            let after = resolver.provider_for(&sid(id));
            assert_eq!(after, Some(*want_provider), "{id}");
            assert_eq!(after, before_builtin[idx], "{id}");
        }

        // 5. Invalid BLS lowercase input -> address.syntax, never leaking ProviderError text.
        let prov_err_text = normalize_us_code("BLS", "cuur0000sa0")
            .unwrap_err()
            .to_string();
        let addr_err = resolver.parse("BLS:cuur0000sa0").unwrap_err();
        assert_eq!(addr_err.code(), "address.syntax");
        for msg in [
            addr_err.message_en(),
            addr_err.message_pt(),
            addr_err.to_string(),
        ] {
            assert!(
                !msg.contains(&prov_err_text),
                "AddressError leaked ProviderError text: {msg}"
            );
            assert!(
                !msg.contains("must match"),
                "AddressError leaked internal regex detail: {msg}"
            );
        }

        // 6. Long invalid input echoes at most 64 bytes; > 128-byte code hits address.too_long.
        let long_bad = format!("BLS:{}TAIL_MARKER_BEYOND_64", "a".repeat(70));
        let long_err = resolver.parse(&long_bad).unwrap_err();
        assert_eq!(long_err.code(), "address.syntax");
        assert!(!long_err.message_en().contains("TAIL_MARKER_BEYOND_64"));
        assert!(!long_err.message_pt().contains("TAIL_MARKER_BEYOND_64"));

        let over_128 = format!("BLS:{}", "A".repeat(129));
        assert_eq!(
            resolver.parse(&over_128).unwrap_err().code(),
            "address.too_long"
        );

        // 7. Calling register_us_prefixes a second time fails with address.duplicate_handler.
        let dup = register_us_prefixes(&mut resolver).unwrap_err();
        assert_eq!(dup.code(), "address.duplicate_handler");
    }
}
