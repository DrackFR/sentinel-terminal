//! Entity resolution graph, the "Rosetta Stone" (Rule D1).
//!
//! No domain API keys records by raw vendor tickers: everything is normalized at the
//! ingestion boundary into validated canonical identifiers (OpenData.org, OpenFIGI,
//! GLEIF LEI, ...). Fuzzy candidates stay [`ResolutionState::Pending`] until a
//! deterministic validation promotes them, and a missing GLEIF parent
//! ([`ParentRelationship::NoReportedParent`]) is never proof of independence.

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;

use crate::datahub::AssetClass;
use crate::error::CoreError;
use crate::provider::ProviderId;

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Borrowed canonical string form.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = CoreError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse(s)
            }
        }

        impl TryFrom<String> for $name {
            type Error = CoreError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::parse(&value)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

/// Value of an alphanumeric character in base 36 (`0-9` -> 0-9, `A-Z` -> 10-35).
fn base36(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some(u32::from(byte - b'0')),
        b'A'..=b'Z' => Some(u32::from(byte - b'A') + 10),
        _ => None,
    }
}

fn is_upper_alnum(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
}

/// Sum of the decimal digits of `n`.
const fn digit_sum(mut n: u32) -> u32 {
    let mut sum = 0;
    while n > 0 {
        sum += n % 10;
        n /= 10;
    }
    sum
}

string_id! {
    /// OpenData.org canonical entity identifier (opaque, non-empty, no whitespace).
    OpenDataId
}

impl OpenDataId {
    /// Validates an OpenData.org entity id.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        crate::bitemporal::validate_key("OpenDataId", value, 64)?;
        Ok(Self(value.to_owned()))
    }
}

string_id! {
    /// Validated 12-character OpenFIGI identifier (e.g. `BBG000B9XRY4`).
    Figi
}

impl Figi {
    /// Validates format (12 upper-case alphanumerics, first two non-vowels, third `G`)
    /// and the trailing check digit.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        let err = |reason: &str| CoreError::identifier("Figi", reason);
        let bytes = value.as_bytes();
        if bytes.len() != 12 || !is_upper_alnum(value) {
            return Err(err("must be 12 upper-case alphanumeric characters"));
        }
        if bytes[..2].iter().any(|b| b"AEIOU".contains(b)) {
            return Err(err("first two characters must not be vowels"));
        }
        if bytes[2] != b'G' {
            return Err(err("third character must be 'G'"));
        }
        let mut sum = 0;
        for (i, &b) in bytes[..11].iter().enumerate() {
            let v = base36(b).ok_or_else(|| err("invalid character"))?;
            sum += digit_sum(if i % 2 == 1 { v * 2 } else { v });
        }
        let check = (10 - sum % 10) % 10;
        if base36(bytes[11]) != Some(check) {
            return Err(err("check digit mismatch"));
        }
        Ok(Self(value.to_owned()))
    }
}

string_id! {
    /// Validated 20-character ISO 17442 GLEIF LEI with mod-97 check digits.
    Lei
}

impl Lei {
    /// Validates length, alphabet and the ISO 7064 mod 97-10 check.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        let err = |reason: &str| CoreError::identifier("Lei", reason);
        if value.len() != 20 || !is_upper_alnum(value) {
            return Err(err("must be 20 upper-case alphanumeric characters"));
        }
        if !value.as_bytes()[18..].iter().all(u8::is_ascii_digit) {
            return Err(err("check digits (positions 19-20) must be numeric"));
        }
        let mut rem: u32 = 0;
        for b in value.bytes() {
            let v = base36(b).ok_or_else(|| err("invalid character"))?;
            rem = if v >= 10 {
                (rem * 100 + v) % 97
            } else {
                (rem * 10 + v) % 97
            };
        }
        if rem != 1 {
            return Err(err("mod-97 check failed"));
        }
        Ok(Self(value.to_owned()))
    }
}

string_id! {
    /// Validated ISIN (ISO 6166, Luhn over the expanded alphanumeric string).
    Isin
}

impl Isin {
    /// Validates shape and Luhn check digit.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        let err = |reason: &str| CoreError::identifier("Isin", reason);
        let bytes = value.as_bytes();
        if bytes.len() != 12 || !is_upper_alnum(value) {
            return Err(err("must be 12 upper-case alphanumeric characters"));
        }
        if !bytes[..2].iter().all(u8::is_ascii_uppercase) || !bytes[11].is_ascii_digit() {
            return Err(err(
                "must start with a 2-letter country code and end in a digit",
            ));
        }
        // Luhn over the digit expansion; walk right-to-left, doubling every second digit.
        let mut sum = 0;
        let mut double = false;
        for &b in bytes.iter().rev() {
            let v = base36(b).ok_or_else(|| err("invalid character"))?;
            let mut push = |digit: u32| {
                let d = if double { digit * 2 } else { digit };
                sum += d / 10 + d % 10;
                double = !double;
            };
            if v >= 10 {
                push(v % 10); // units digit is processed first (right-to-left)
                push(v / 10);
            } else {
                push(v);
            }
        }
        if sum % 10 != 0 {
            return Err(err("check digit mismatch"));
        }
        Ok(Self(value.to_owned()))
    }
}

string_id! {
    /// Validated 9-character CUSIP.
    Cusip
}

impl Cusip {
    /// Validates shape and check digit.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        let err = |reason: &str| CoreError::identifier("Cusip", reason);
        let bytes = value.as_bytes();
        if bytes.len() != 9
            || !bytes.iter().all(|b| {
                b.is_ascii_digit() || b.is_ascii_uppercase() || matches!(b, b'*' | b'@' | b'#')
            })
        {
            return Err(err("must be 9 characters of 0-9, A-Z, '*', '@', '#'"));
        }
        let mut sum = 0;
        for (i, &b) in bytes[..8].iter().enumerate() {
            let v = match b {
                b'*' => 36,
                b'@' => 37,
                b'#' => 38,
                other => base36(other).ok_or_else(|| err("invalid character"))?,
            };
            sum += digit_sum(if i % 2 == 1 { v * 2 } else { v });
        }
        let check = (10 - sum % 10) % 10;
        if u32::from(bytes[8].wrapping_sub(b'0')) != check {
            return Err(err("check digit mismatch"));
        }
        Ok(Self(value.to_owned()))
    }
}

string_id! {
    /// Validated 7-character SEDOL.
    Sedol
}

impl Sedol {
    /// Validates shape (no vowels) and weighted check digit.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        const WEIGHTS: [u32; 7] = [1, 3, 1, 7, 3, 9, 1];
        let err = |reason: &str| CoreError::identifier("Sedol", reason);
        let bytes = value.as_bytes();
        if bytes.len() != 7 || !is_upper_alnum(value) || bytes.iter().any(|b| b"AEIOU".contains(b))
        {
            return Err(err("must be 7 upper-case alphanumerics without vowels"));
        }
        if !bytes[6].is_ascii_digit() {
            return Err(err("check character must be a digit"));
        }
        let mut sum = 0;
        for (&b, w) in bytes.iter().zip(WEIGHTS) {
            sum += base36(b).ok_or_else(|| err("invalid character"))? * w;
        }
        if sum % 10 != 0 {
            return Err(err("check digit mismatch"));
        }
        Ok(Self(value.to_owned()))
    }
}

string_id! {
    /// Validated 14-character Brazilian CNPJ, numeric or alphanumeric (no punctuation).
    Cnpj
}

impl Cnpj {
    /// Accepts legacy numeric and alphanumeric CNPJ (IN RFB 2.229/2024): 12 characters
    /// in `[0-9A-Z]` followed by 2 numeric check digits. Input is either 14 raw
    /// characters (case-insensitive) or the exact canonical mask `XX.XXX.XXX/XXXX-XX`.
    /// Check digits use mod 11 with the legacy weight sequences over each character's
    /// value `ASCII - 48` (digits map to 0-9, so legacy CNPJs stay valid). Stored as 14
    /// upper-case characters without punctuation.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        let err = |reason: &str| CoreError::identifier("Cnpj", reason);
        let input = value.as_bytes();
        let mut raw = [0u8; 14];
        match input.len() {
            14 => raw.copy_from_slice(input),
            18 => {
                const SEPARATORS: [(usize, u8); 4] = [(2, b'.'), (6, b'.'), (10, b'/'), (15, b'-')];
                if SEPARATORS.iter().any(|&(i, sep)| input[i] != sep) {
                    return Err(err("mask must be exactly XX.XXX.XXX/XXXX-XX"));
                }
                let mut n = 0;
                for (i, &b) in input.iter().enumerate() {
                    if SEPARATORS.iter().any(|&(si, _)| si == i) {
                        continue;
                    }
                    raw[n] = b;
                    n += 1;
                }
            }
            _ => return Err(err("must be 14 characters or the XX.XXX.XXX/XXXX-XX mask")),
        }
        raw.make_ascii_uppercase();
        let (body, check_digits) = raw.split_at(12);
        if !body
            .iter()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        {
            return Err(err("first 12 characters must be 0-9 or A-Z"));
        }
        if !check_digits.iter().all(u8::is_ascii_digit) {
            return Err(err("check digits must be numeric"));
        }
        if raw.iter().all(|b| *b == raw[0]) {
            return Err(err("repeated-character sequences are invalid"));
        }
        const W1: [u32; 12] = [5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
        const W2: [u32; 13] = [6, 5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
        let check = |weights: &[u32], chars: &[u8]| {
            let sum: u32 = weights
                .iter()
                .zip(chars)
                .map(|(w, c)| w * u32::from(c - b'0'))
                .sum();
            let rem = sum % 11;
            if rem < 2 {
                0
            } else {
                11 - rem
            }
        };
        let d1 = u32::from(raw[12] - b'0');
        let d2 = u32::from(raw[13] - b'0');
        if check(&W1, &raw[..12]) != d1 || check(&W2, &raw[..13]) != d2 {
            return Err(err("check digits mismatch"));
        }
        Ok(Self(String::from_utf8_lossy(&raw).into_owned()))
    }
}

string_id! {
    /// CVM registration code of a Brazilian issuer (1-6 digits).
    CvmCode
}

impl CvmCode {
    /// Validates 1-6 ASCII digits.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        if value.is_empty() || value.len() > 6 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(CoreError::identifier("CvmCode", "must be 1-6 digits"));
        }
        Ok(Self(value.to_owned()))
    }
}

string_id! {
    /// SEC Central Index Key, canonicalized to 10 zero-padded digits.
    SecCik
}

impl SecCik {
    /// Accepts 1-10 digits and zero-pads to 10.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        if value.is_empty() || value.len() > 10 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(CoreError::identifier("SecCik", "must be 1-10 digits"));
        }
        if value.bytes().all(|b| b == b'0') {
            return Err(CoreError::identifier("SecCik", "must not be all zeros"));
        }
        Ok(Self(format!("{value:0>10}")))
    }
}

string_id! {
    /// ISO 10383 Market Identifier Code (4 upper-case alphanumerics).
    ExchangeMic
}

impl ExchangeMic {
    /// Validates the 4-character MIC shape.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        if value.len() != 4 || !is_upper_alnum(value) {
            return Err(CoreError::identifier(
                "ExchangeMic",
                "must be 4 upper-case alphanumerics",
            ));
        }
        Ok(Self(value.to_owned()))
    }
}

string_id! {
    /// ISO 4217 alphabetic currency code (3 upper-case letters).
    CurrencyCode
}

impl CurrencyCode {
    /// Validates the 3-letter shape.
    pub fn parse(value: &str) -> Result<Self, CoreError> {
        if value.len() != 3 || !value.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(CoreError::identifier(
                "CurrencyCode",
                "must be 3 upper-case letters",
            ));
        }
        Ok(Self(value.to_owned()))
    }
}

/// Lifecycle of an identity link. The default (and the state of every fuzzy
/// candidate) is [`ResolutionState::Pending`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ResolutionState {
    /// Confirmed by a deterministic identifier match.
    DeterministicVerified,
    /// Fuzzy / unconfirmed candidate; must not be treated as fact.
    #[default]
    Pending,
    /// Explicitly rejected.
    Rejected,
}

/// GLEIF relationship types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParentRelationType {
    DirectConsolidation,
    UltimateConsolidation,
}

/// Parent link of a legal entity.
///
/// `NoReportedParent` only means GLEIF reports no parent: it is **not** proof that
/// the entity is independent (it may be an exception, non-reporting or unknown).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ParentRelationship {
    KnownParent {
        parent_lei: Lei,
        relationship_type: ParentRelationType,
    },
    #[default]
    NoReportedParent,
}

impl ParentRelationship {
    /// Parent LEI when one is reported.
    #[must_use]
    pub fn parent_lei(&self) -> Option<&Lei> {
        match self {
            Self::KnownParent { parent_lei, .. } => Some(parent_lei),
            Self::NoReportedParent => None,
        }
    }

    /// Whether the data proves corporate independence. Always `false`: absence of a
    /// reported parent is never such proof.
    #[must_use]
    pub const fn proves_independence(&self) -> bool {
        false
    }
}

/// OpenSanctions screening outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SanctionsStatus {
    Clear,
    PoliticallyExposed,
    Sanctioned,
}

/// OpenSanctions compliance marker with its source timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanctionsFlag {
    pub status: SanctionsStatus,
    /// Dataset / list the status originates from.
    pub source: String,
    /// When the source reported this status.
    pub source_timestamp: Timestamp,
}

/// Legal entity node.
#[derive(Debug, Clone, PartialEq)]
pub struct EntityNode {
    pub open_data_id: OpenDataId,
    pub lei: Option<Lei>,
    pub cnpj: Option<Cnpj>,
    pub cvm_code: Option<CvmCode>,
    pub sec_cik: Option<SecCik>,
    pub legal_name: String,
    pub parent: ParentRelationship,
    pub sanctions: Option<SanctionsFlag>,
    pub state: ResolutionState,
}

impl EntityNode {
    /// New fuzzy-matched candidate: always [`ResolutionState::Pending`] with no parent.
    #[must_use]
    pub fn candidate(open_data_id: OpenDataId, legal_name: impl Into<String>) -> Self {
        Self {
            open_data_id,
            lei: None,
            cnpj: None,
            cvm_code: None,
            sec_cik: None,
            legal_name: legal_name.into(),
            parent: ParentRelationship::default(),
            sanctions: None,
            state: ResolutionState::default(),
        }
    }
}

/// Tradable instrument node, keyed by FIGI.
#[derive(Debug, Clone, PartialEq)]
pub struct InstrumentNode {
    pub figi: Figi,
    pub issuer: OpenDataId,
    pub isin: Option<Isin>,
    pub cusip: Option<Cusip>,
    pub sedol: Option<Sedol>,
    pub exchange: Option<ExchangeMic>,
    pub currency: Option<CurrencyCode>,
    pub asset_class: AssetClass,
    pub state: ResolutionState,
}

/// Mapping from a raw vendor symbol to a canonical FIGI (D1: done at ingestion).
#[derive(Debug, Clone, PartialEq)]
pub struct VendorTickerMapping {
    pub provider: ProviderId,
    pub vendor_symbol: String,
    pub figi: Figi,
    /// Match confidence in `[0, 1]` for fuzzy candidates; `None` when deterministic.
    pub confidence: Option<f32>,
    pub state: ResolutionState,
}

impl VendorTickerMapping {
    /// Fuzzy candidate: always starts [`ResolutionState::Pending`].
    #[must_use]
    pub fn fuzzy_candidate(
        provider: ProviderId,
        vendor_symbol: impl Into<String>,
        figi: Figi,
        confidence: f32,
    ) -> Self {
        Self {
            provider,
            vendor_symbol: vendor_symbol.into(),
            figi,
            confidence: Some(confidence.clamp(0.0, 1.0)),
            state: ResolutionState::Pending,
        }
    }

    /// Deterministic mapping (exact identifier match).
    #[must_use]
    pub fn deterministic(
        provider: ProviderId,
        vendor_symbol: impl Into<String>,
        figi: Figi,
    ) -> Self {
        Self {
            provider,
            vendor_symbol: vendor_symbol.into(),
            figi,
            confidence: None,
            state: ResolutionState::DeterministicVerified,
        }
    }

    /// Promotes a pending candidate after deterministic validation.
    pub fn verify(&mut self) {
        if self.state == ResolutionState::Pending {
            self.state = ResolutionState::DeterministicVerified;
        }
    }

    /// Whether downstream consumers may trust this link.
    #[must_use]
    pub const fn is_trusted(&self) -> bool {
        matches!(self.state, ResolutionState::DeterministicVerified)
    }
}

/// Pure, object-safe identity resolution port implemented by storage/providers.
pub trait EntityResolver {
    /// Resolves a raw vendor symbol to a canonical mapping, if known.
    fn resolve_vendor_ticker(
        &self,
        provider: &ProviderId,
        vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError>;

    /// Instrument node for a canonical FIGI.
    fn instrument(&self, figi: &Figi) -> Result<Option<InstrumentNode>, CoreError>;

    /// Entity node for a LEI.
    fn entity_by_lei(&self, lei: &Lei) -> Result<Option<EntityNode>, CoreError>;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn figi_accepts_real_identifiers() {
        for ok in ["BBG000B9XRY4", "BBG000BLNNH6"] {
            assert_eq!(Figi::parse(ok).unwrap().as_str(), ok);
        }
    }

    #[test]
    fn figi_rejects_malformed() {
        for bad in [
            "",
            "BBG000B9XRY",
            "BBG000B9XRY44",
            "bbg000b9xry4",
            "BBG000B9XRY5",
            "ABG000B9XRY4",
            "BBX000B9XRY4",
            "BBG000B9XR-4",
        ] {
            assert!(Figi::parse(bad).is_err(), "{bad} must be rejected");
        }
    }

    #[test]
    fn lei_validates_mod97() {
        let valid = "5493001KJTIIGC8Y1R12";
        assert_eq!(Lei::parse(valid).unwrap().as_str(), valid);
        assert!("HWUPKR0MPOU8FGXBT394".parse::<Lei>().is_ok());
        // Reviewer probe: valid mod-97 but letters in the check positions 19-20.
        assert!(Lei::parse("HWUPKR0MPOU8FGXBT3F5").is_err());
        // corrupted check digits / body / length / case
        for bad in [
            "5493001KJTIIGC8Y1R13",
            "5493001KJTIIGC8Y1R21",
            "5493001KJTIIGC8Y1R1",
            "5493001KJTIIGC8Y1R122",
            "5493001kjtiigc8y1r12",
            "5493001KJTIIGC8Y2R12",
            "",
        ] {
            assert!(Lei::parse(bad).is_err(), "{bad} must be rejected");
        }
    }

    #[test]
    fn cnpj_validates_checksum() {
        assert_eq!(
            Cnpj::parse("11.222.333/0001-81").unwrap().as_str(),
            "11222333000181"
        );
        assert_eq!(
            Cnpj::parse("11222333000181").unwrap().as_str(),
            "11222333000181"
        );
        // Alphanumeric CNPJ (IN RFB 2.229/2024), official RFB example 12.ABC.345/01DE-35.
        // Check digits derived with the A3 algorithm: char value = ASCII - 48, mod 11,
        // weights [5,4,3,2,9,8,7,6,5,4,3,2] -> DV1 = 3, then
        // [6,5,4,3,2,9,8,7,6,5,4,3,2] over the 12 chars + DV1 -> DV2 = 5, i.e. "35".
        assert_eq!(
            Cnpj::parse("12.ABC.345/01DE-35").unwrap().as_str(),
            "12ABC34501DE35"
        );
        assert_eq!(
            Cnpj::parse("12ABC34501DE35").unwrap().as_str(),
            "12ABC34501DE35"
        );
        assert_eq!(
            Cnpj::parse("12abc34501de35").unwrap().as_str(),
            "12ABC34501DE35"
        );
        for bad in [
            "12ABC34501DE36", // wrong DV2
            "12ABC34501DE45", // wrong DV1
            "12ABC34501DF35", // corrupted body
            "12ABC34501DEAB", // non-numeric check digits
            "12ABC34501DE3",  // too short
            "12ABC34501DE355",
            "12ABC34501D-35",     // illegal char in body
            "12.ABC.345/01DE35",  // incomplete mask
            "12-ABC.345/01DE-35", // wrong separator
            "12.ABC.345.01DE-35",
            "..33000167000101//", // reviewer probe: stray separators
            "11.222.333/0001-8 1",
            "AAAAAAAAAAAAAA",
        ] {
            assert!(Cnpj::parse(bad).is_err(), "{bad} must be rejected");
        }
        assert!(Cnpj::parse("11222333000182").is_err());
        assert!(Cnpj::parse("11.222.333/0001-80").is_err());
        assert!(Cnpj::parse("00000000000000").is_err());
        assert!(Cnpj::parse("1122233300018").is_err());
        assert!(Cnpj::parse("112223330001811").is_err());
        assert!(Cnpj::parse("1122233300018x").is_err());
    }

    #[test]
    fn isin_cusip_sedol_validate_check_digits() {
        assert!(Isin::parse("US0378331005").is_ok());
        assert!(Isin::parse("US0378331006").is_err());
        assert!(Isin::parse("BRPETRACNPR6").is_ok());
        assert!(Cusip::parse("037833100").is_ok());
        assert!(Cusip::parse("037833101").is_err());
        assert!(Sedol::parse("0263494").is_ok());
        assert!(Sedol::parse("0263495").is_err());
        assert!(Sedol::parse("A263494").is_err());
        assert!(
            Sedol::parse("000000K").is_err(),
            "check character must be a digit"
        );
    }

    #[test]
    fn small_identifiers_normalize_and_validate() {
        assert_eq!(SecCik::parse("320193").unwrap().as_str(), "0000320193");
        assert!(SecCik::parse("12345678901").is_err());
        assert!(SecCik::parse("abc").is_err());
        assert!(CvmCode::parse("9512").is_ok());
        assert!(CvmCode::parse("1234567").is_err());
        assert!(ExchangeMic::parse("BVMF").is_ok());
        assert!(ExchangeMic::parse("bvmf").is_err());
        assert!(CurrencyCode::parse("BRL").is_ok());
        assert!(CurrencyCode::parse("br").is_err());
        assert!(OpenDataId::parse("").is_err());
        assert!(OpenDataId::parse("od:entity:42").is_ok());
    }

    #[test]
    fn fuzzy_candidates_default_to_pending() {
        assert_eq!(ResolutionState::default(), ResolutionState::Pending);
        let figi = Figi::parse("BBG000B9XRY4").unwrap();
        let provider = ProviderId::new("openfigi").unwrap();
        let mut m =
            VendorTickerMapping::fuzzy_candidate(provider.clone(), "AAPL UW", figi.clone(), 7.0);
        assert_eq!(m.state, ResolutionState::Pending);
        assert_eq!(m.confidence, Some(1.0));
        assert!(!m.is_trusted());
        m.verify();
        assert!(m.is_trusted());
        assert!(VendorTickerMapping::deterministic(provider, "AAPL", figi).is_trusted());
        let node = EntityNode::candidate(OpenDataId::parse("od:1").unwrap(), "Acme");
        assert_eq!(node.state, ResolutionState::Pending);
    }

    #[test]
    fn no_reported_parent_is_not_independence() {
        let none = ParentRelationship::default();
        assert_eq!(none, ParentRelationship::NoReportedParent);
        assert!(none.parent_lei().is_none());
        assert!(!none.proves_independence());
        let lei = Lei::parse("5493001KJTIIGC8Y1R12").unwrap();
        let known = ParentRelationship::KnownParent {
            parent_lei: lei.clone(),
            relationship_type: ParentRelationType::UltimateConsolidation,
        };
        assert_eq!(known.parent_lei(), Some(&lei));
        assert!(!known.proves_independence());
    }
}
