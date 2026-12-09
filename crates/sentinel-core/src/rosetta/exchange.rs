//! Frozen exchange-token classification tables (SPEC-0025 §4.1.4).
//!
//! Strictly separates OpenFIGI composite (country-level) codes from local (venue-level)
//! codes. `Unknown` tokens are never forwarded to any vendor.

use std::fmt;
use std::str::FromStr;

use crate::entity::ExchangeMic;
use crate::error::CoreError;

/// Validated OpenFIGI exchange code (2–4 upper-case ASCII alphanumerics).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FigiExchCode(String);

impl FigiExchCode {
    /// Validates a 2–4 character upper-case alphanumeric OpenFIGI exchCode.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        let ok = (2..=4).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        if !ok {
            return Err(CoreError::identifier(
                "FigiExchCode",
                "must be 2-4 upper-case alphanumerics",
            ));
        }
        Ok(Self(value.to_owned()))
    }

    /// Borrowed string form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FigiExchCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for FigiExchCode {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for FigiExchCode {
    type Error = CoreError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl AsRef<str> for FigiExchCode {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Classification of a command-bar or query exchange qualifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExchangeToken {
    Mic(ExchangeMic),
    FigiExch(FigiExchCode),
    Unknown,
}

/// Level of a known OpenFIGI exchange code.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExchCodeLevel {
    Composite,
    Local {
        mic: ExchangeMic,
        composite: FigiExchCode,
    },
}

/// Table A: frozen local (venue-level) OpenFIGI exchCodes as `(local, mic, composite)`.
pub const LOCAL_EXCH_CODES: [(&str, &str, &str); 14] = [
    ("UW", "XNAS", "US"),
    ("UQ", "XNAS", "US"),
    ("UR", "XNAS", "US"),
    ("UN", "XNYS", "US"),
    ("UP", "ARCX", "US"),
    ("BS", "BVMF", "BZ"),
    ("LN", "XLON", "LN"),
    ("GY", "XETR", "GR"),
    ("FP", "XPAR", "FP"),
    ("CT", "XTSE", "CN"),
    ("JT", "XTKS", "JP"),
    ("HK", "XHKG", "HK"),
    ("AT", "XASX", "AU"),
    ("NA", "XAMS", "NA"),
];

/// Table B: frozen composite (country-level) OpenFIGI exchCodes.
/// Extending this table requires a Spec amendment and a new storage migration.
pub const COMPOSITE_EXCH_CODES: [&str; 10] =
    ["US", "BZ", "LN", "GR", "FP", "CN", "JP", "HK", "AU", "NA"];

/// Frozen ISO 10383 MICs accepted as exchange tokens.
pub const KNOWN_MICS: [&str; 12] = [
    "BVMF", "XNAS", "XNYS", "ARCX", "XLON", "XETR", "XPAR", "XTSE", "XTKS", "XHKG", "XASX", "XAMS",
];

/// Whether `code` is in Table B (valid composite scope for ISIN/CUSIP/SEDOL aliases).
#[must_use]
pub fn is_composite_exch_code(code: &FigiExchCode) -> bool {
    COMPOSITE_EXCH_CODES.contains(&code.as_str())
}

/// Classifies a free exchange token against the frozen MIC / alias / exchCode tables.
#[must_use]
pub fn classify_exchange_token(token: &str) -> ExchangeToken {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return ExchangeToken::Unknown;
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper == "B3" {
        return ExchangeMic::parse("BVMF").map_or(ExchangeToken::Unknown, ExchangeToken::Mic);
    }
    if KNOWN_MICS.contains(&upper.as_str()) {
        return ExchangeMic::parse(&upper).map_or(ExchangeToken::Unknown, ExchangeToken::Mic);
    }
    if LOCAL_EXCH_CODES.iter().any(|&(c, _, _)| c == upper)
        || COMPOSITE_EXCH_CODES.contains(&upper.as_str())
    {
        return FigiExchCode::parse(&upper).map_or(ExchangeToken::Unknown, ExchangeToken::FigiExch);
    }
    ExchangeToken::Unknown
}

/// Returns the level of a known OpenFIGI exchange code.
///
/// Self-composite codes (`LN`, `FP`, `HK`, `NA`) return `Local` so they retain their MIC,
/// while `composite_for_exch_code` maps them to themselves.
#[must_use]
pub fn exch_code_level(code: &FigiExchCode) -> Option<ExchCodeLevel> {
    if let Some(&(_, mic_s, comp_s)) = LOCAL_EXCH_CODES
        .iter()
        .find(|&&(c, _, _)| c == code.as_str())
    {
        let mic = ExchangeMic::parse(mic_s).ok()?;
        let composite = FigiExchCode::parse(comp_s).ok()?;
        return Some(ExchCodeLevel::Local { mic, composite });
    }
    if COMPOSITE_EXCH_CODES.contains(&code.as_str()) {
        return Some(ExchCodeLevel::Composite);
    }
    None
}

/// Returns the ISO 10383 MIC for a local exchCode, or `None` for pure composite or unknown codes.
#[must_use]
pub fn mic_for_exch_code(code: &FigiExchCode) -> Option<ExchangeMic> {
    match exch_code_level(code) {
        Some(ExchCodeLevel::Local { mic, .. }) => Some(mic),
        Some(ExchCodeLevel::Composite) | None => None,
    }
}

/// Maps any known local exchCode to its composite, and any composite exchCode to itself.
#[must_use]
pub fn composite_for_exch_code(code: &FigiExchCode) -> Option<FigiExchCode> {
    match exch_code_level(code) {
        Some(ExchCodeLevel::Local { composite, .. }) => Some(composite),
        Some(ExchCodeLevel::Composite) => Some(code.clone()),
        None => None,
    }
}

/// Maps a known MIC to its unique composite exchCode.
#[must_use]
pub fn composite_for_mic(mic: &ExchangeMic) -> Option<FigiExchCode> {
    let &(_, _, comp_s) = LOCAL_EXCH_CODES
        .iter()
        .find(|&&(_, m, _)| m == mic.as_str())?;
    FigiExchCode::parse(comp_s).ok()
}

/// Local exchCodes belonging to a given MIC (e.g. `XNAS` -> `UW`, `UQ`, `UR`).
#[must_use]
pub fn local_exch_codes_for_mic(mic: &ExchangeMic) -> Vec<FigiExchCode> {
    LOCAL_EXCH_CODES
        .iter()
        .filter(|&&(_, m, _)| m == mic.as_str())
        .filter_map(|&(c, _, _)| FigiExchCode::parse(c).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn code(s: &str) -> FigiExchCode {
        FigiExchCode::parse(s).unwrap()
    }

    fn mic(s: &str) -> ExchangeMic {
        ExchangeMic::parse(s).unwrap()
    }

    #[test]
    fn figi_exch_code_validation() {
        assert!(FigiExchCode::parse("US").is_ok());
        assert!(FigiExchCode::parse("B3A1").is_ok());
        for bad in ["", "A", "ABCDE", "us", "U-"] {
            assert!(FigiExchCode::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn classify_exchange_token_matches_frozen_tables() {
        assert_eq!(
            classify_exchange_token("B3"),
            ExchangeToken::Mic(mic("BVMF"))
        );
        assert_eq!(
            classify_exchange_token("b3"),
            ExchangeToken::Mic(mic("BVMF"))
        );
        assert_eq!(
            classify_exchange_token("BVMF"),
            ExchangeToken::Mic(mic("BVMF"))
        );
        assert_eq!(
            classify_exchange_token("XNAS"),
            ExchangeToken::Mic(mic("XNAS"))
        );
        assert_eq!(
            classify_exchange_token("BZ"),
            ExchangeToken::FigiExch(code("BZ"))
        );
        assert_eq!(
            classify_exchange_token("GY"),
            ExchangeToken::FigiExch(code("GY"))
        );
        assert_eq!(classify_exchange_token("BOGUS"), ExchangeToken::Unknown);
        assert_eq!(classify_exchange_token(""), ExchangeToken::Unknown);
    }

    #[test]
    fn exch_code_levels_and_mics_follow_spec() {
        for c in ["AU", "BZ", "US", "GR", "CN", "JP"] {
            assert_eq!(
                exch_code_level(&code(c)),
                Some(ExchCodeLevel::Composite),
                "{c}"
            );
            assert_eq!(mic_for_exch_code(&code(c)), None, "{c}");
            assert_eq!(composite_for_exch_code(&code(c)), Some(code(c)), "{c}");
        }
        assert_eq!(mic_for_exch_code(&code("AT")), Some(mic("XASX")));
        assert_eq!(mic_for_exch_code(&code("BS")), Some(mic("BVMF")));
        for nasdaq in ["UW", "UQ", "UR"] {
            assert_eq!(mic_for_exch_code(&code(nasdaq)), Some(mic("XNAS")));
            assert_eq!(composite_for_exch_code(&code(nasdaq)), Some(code("US")));
        }
        assert_eq!(composite_for_exch_code(&code("GY")), Some(code("GR")));
        assert_eq!(mic_for_exch_code(&code("GY")), Some(mic("XETR")));
        // Self-composite codes
        for (c, m) in [
            ("LN", "XLON"),
            ("FP", "XPAR"),
            ("HK", "XHKG"),
            ("NA", "XAMS"),
        ] {
            assert_eq!(mic_for_exch_code(&code(c)), Some(mic(m)));
            assert_eq!(composite_for_exch_code(&code(c)), Some(code(c)));
            assert!(is_composite_exch_code(&code(c)));
        }
        assert_eq!(composite_for_mic(&mic("BVMF")), Some(code("BZ")));
        assert_eq!(composite_for_mic(&mic("XNAS")), Some(code("US")));
        assert_eq!(composite_for_mic(&mic("XETR")), Some(code("GR")));
    }

    #[test]
    fn every_frozen_table_row_classifies_as_specified() {
        // All 12 accepted MICs are tokens, and each has exactly one composite.
        let mics = [
            ("BVMF", "BZ"),
            ("XNAS", "US"),
            ("XNYS", "US"),
            ("ARCX", "US"),
            ("XLON", "LN"),
            ("XETR", "GR"),
            ("XPAR", "FP"),
            ("XTSE", "CN"),
            ("XTKS", "JP"),
            ("XHKG", "HK"),
            ("XASX", "AU"),
            ("XAMS", "NA"),
        ];
        assert_eq!(mics.len(), KNOWN_MICS.len());
        for (m, comp) in mics {
            assert!(KNOWN_MICS.contains(&m), "{m}");
            assert_eq!(
                classify_exchange_token(m),
                ExchangeToken::Mic(mic(m)),
                "{m}"
            );
            assert_eq!(
                classify_exchange_token(&m.to_ascii_lowercase()),
                ExchangeToken::Mic(mic(m)),
                "{m}"
            );
            assert_eq!(composite_for_mic(&mic(m)), Some(code(comp)), "{m}");
        }

        // All 14 Table A rows: local -> MIC and local -> composite.
        let table_a = [
            ("UW", "XNAS", "US"),
            ("UQ", "XNAS", "US"),
            ("UR", "XNAS", "US"),
            ("UN", "XNYS", "US"),
            ("UP", "ARCX", "US"),
            ("BS", "BVMF", "BZ"),
            ("LN", "XLON", "LN"),
            ("GY", "XETR", "GR"),
            ("FP", "XPAR", "FP"),
            ("CT", "XTSE", "CN"),
            ("JT", "XTKS", "JP"),
            ("HK", "XHKG", "HK"),
            ("AT", "XASX", "AU"),
            ("NA", "XAMS", "NA"),
        ];
        assert_eq!(table_a, LOCAL_EXCH_CODES);
        for (local, m, comp) in table_a {
            assert_eq!(
                classify_exchange_token(local),
                ExchangeToken::FigiExch(code(local)),
                "{local}"
            );
            assert_eq!(mic_for_exch_code(&code(local)), Some(mic(m)), "{local}");
            assert_eq!(
                composite_for_exch_code(&code(local)),
                Some(code(comp)),
                "{local}"
            );
            assert_eq!(
                exch_code_level(&code(local)),
                Some(ExchCodeLevel::Local {
                    mic: mic(m),
                    composite: code(comp),
                }),
                "{local}"
            );
        }

        // All 10 Table B codes: valid identifier scopes and their own composite. The four
        // self-composite codes (also local venues) keep their MIC; every other is Composite
        // with no MIC.
        let table_b = ["US", "BZ", "LN", "GR", "FP", "CN", "JP", "HK", "AU", "NA"];
        assert_eq!(table_b, COMPOSITE_EXCH_CODES);
        for c in table_b {
            assert!(is_composite_exch_code(&code(c)), "{c}");
            assert_eq!(
                classify_exchange_token(c),
                ExchangeToken::FigiExch(code(c)),
                "{c}"
            );
            assert_eq!(composite_for_exch_code(&code(c)), Some(code(c)), "{c}");
            if ["LN", "FP", "HK", "NA"].contains(&c) {
                assert!(mic_for_exch_code(&code(c)).is_some(), "{c}");
            } else {
                assert_eq!(
                    exch_code_level(&code(c)),
                    Some(ExchCodeLevel::Composite),
                    "{c}"
                );
                assert_eq!(mic_for_exch_code(&code(c)), None, "{c}");
            }
        }
        for local in ["UW", "UQ", "UR", "UN", "UP", "BS", "GY", "CT", "JT", "AT"] {
            assert!(!is_composite_exch_code(&code(local)), "{local}");
        }

        // B3 alias.
        assert_eq!(
            classify_exchange_token("B3"),
            ExchangeToken::Mic(mic("BVMF"))
        );
        assert_eq!(
            classify_exchange_token(" b3 "),
            ExchangeToken::Mic(mic("BVMF"))
        );
    }
}
