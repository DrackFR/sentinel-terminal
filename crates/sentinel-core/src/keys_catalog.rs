//! The closed catalog of credentials the KEYS screen holds: one row per keyed provider, its
//! vault fields, the functions that read it and where to get a key. Names and labels only,
//! never a value (Rule S5).
//!
//! It is the single list behind KEYS (the desktop asks for it and merges in which fields the
//! host's vault holds), the "Import from PersonalBB" mapping (each field names its PersonalBB
//! credential) and the host's own key reads (the `*_ID` / `*_KEY` constants below). A row
//! whose provider no Sentinel function reads yet is `wired: false`; such rows exist only for
//! credentials the owner's earlier app (PersonalBB) used, so a key can be kept for later.

/// Group a row is listed under on KEYS, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyArea {
    MarketBr,
    MarketGlobal,
    Macro,
    Filings,
    Crypto,
    News,
    Ai,
    AltData,
}

impl KeyArea {
    /// Every area, in display order.
    pub const ALL: [Self; 8] = [
        Self::MarketBr,
        Self::MarketGlobal,
        Self::Macro,
        Self::Filings,
        Self::Crypto,
        Self::News,
        Self::Ai,
        Self::AltData,
    ];

    /// Wire id (`market_br`, ...).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::MarketBr => "market_br",
            Self::MarketGlobal => "market_global",
            Self::Macro => "macro",
            Self::Filings => "filings",
            Self::Crypto => "crypto",
            Self::News => "news",
            Self::Ai => "ai",
            Self::AltData => "alt_data",
        }
    }

    /// Section title.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::MarketBr => "Market data · Brazil",
            Self::MarketGlobal => "Market data · US and global",
            Self::Macro => "Macro",
            Self::Filings => "Filings",
            Self::Crypto => "Crypto",
            Self::News => "News",
            Self::Ai => "AI",
            Self::AltData => "Alternative data",
        }
    }
}

/// One vault field of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyField {
    /// Vault key name (`api_key`, `client_secret`, ...).
    pub key_name: &'static str,
    /// Field label (also its accessible name).
    pub label: &'static str,
    pub placeholder: &'static str,
    /// `false` for a value that is not a secret (an id, a contact, a free-text note). It is
    /// still stored in the vault and never echoed back.
    pub secret: bool,
    /// The PersonalBB credential name that fills this field, if any.
    pub personalbb: Option<&'static str>,
}

/// One KEYS row: a provider and its fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyProvider {
    /// Vault provider id.
    pub id: &'static str,
    pub label: &'static str,
    pub area: KeyArea,
    /// The functions that read it (or, when not wired, what it is kept for).
    pub used_by: &'static str,
    /// Whether a Sentinel function reads this credential today.
    pub wired: bool,
    /// Whether the functions also work without it (with lower limits or a fallback).
    pub optional: bool,
    /// Where to get a key.
    pub get_key_url: &'static str,
    pub fields: &'static [KeyField],
}

/// Vault key name of a single API key.
pub const API_KEY: &str = "api_key";
/// Vault key name of the SEC contact (User-Agent).
pub const USER_AGENT: &str = "user_agent";
/// Vault key name of a client id / key id.
pub const CLIENT_ID: &str = "client_id";
/// Vault key name of a client secret / secret key.
pub const CLIENT_SECRET: &str = "client_secret";

pub const BRAPI_ID: &str = "brapi";
pub const TIINGO_ID: &str = "tiingo";
pub const FRED_ID: &str = "fred_alfred";
pub const SEC_EDGAR_ID: &str = "sec_edgar";
pub const OPENFIGI_ID: &str = "openfigi";
pub const OPENSANCTIONS_ID: &str = "opensanctions";
pub const ANTHROPIC_ID: &str = "anthropic";
pub const OPENAI_ID: &str = "openai";

const fn key(personalbb: Option<&'static str>) -> KeyField {
    KeyField {
        key_name: API_KEY,
        label: "API key",
        placeholder: "Paste key",
        secret: true,
        personalbb,
    }
}

/// Every KEYS row, in display order within each area.
pub const KEY_PROVIDERS: &[KeyProvider] = &[
    // ---- Market data · Brazil ----
    KeyProvider {
        id: BRAPI_ID,
        label: "brapi",
        area: KeyArea::MarketBr,
        used_by: "B3 quotes and charts (G, GP, QM), DES, FA, FDMT, COMP, WACC, DCF, ERNM, FII, FUND, TD, FUTOPT, OPTA, PRT",
        wired: true,
        optional: false,
        get_key_url: "https://brapi.dev/dashboard",
        fields: &[key(Some("BRAPI_TOKEN"))],
    },
    // ---- Market data · US and global ----
    KeyProvider {
        id: TIINGO_ID,
        label: "Tiingo",
        area: KeyArea::MarketGlobal,
        used_by: "US quotes and daily bars (G, GP, QM, W)",
        wired: true,
        optional: false,
        get_key_url: "https://www.tiingo.com/account/api/token",
        fields: &[key(Some("TIINGO_API_KEY"))],
    },
    KeyProvider {
        id: OPENFIGI_ID,
        label: "OpenFIGI",
        area: KeyArea::MarketGlobal,
        used_by: "security identity (IDS, ticker → FIGI); works without a key at lower limits",
        wired: true,
        optional: true,
        get_key_url: "https://www.openfigi.com/api",
        fields: &[key(Some("OPENFIGI_API_KEY"))],
    },
    KeyProvider {
        id: "polygon",
        label: "Polygon / Massive",
        area: KeyArea::MarketGlobal,
        used_by: "not used yet; stored for future use (PersonalBB: US quotes and aggregates)",
        wired: false,
        optional: false,
        get_key_url: "https://massive.com/dashboard/keys",
        fields: &[key(Some("POLYGON_API_KEY"))],
    },
    KeyProvider {
        id: "alpaca",
        label: "Alpaca",
        area: KeyArea::MarketGlobal,
        used_by: "not used yet; stored for future use (PersonalBB: US market data)",
        wired: false,
        optional: false,
        get_key_url: "https://app.alpaca.markets/paper/dashboard/overview",
        fields: &[
            KeyField {
                key_name: CLIENT_ID,
                label: "API key id",
                placeholder: "Key id",
                secret: false,
                personalbb: Some("ALPACA_API_KEY_ID"),
            },
            KeyField {
                key_name: CLIENT_SECRET,
                label: "API secret key",
                placeholder: "Secret key",
                secret: true,
                personalbb: Some("ALPACA_API_SECRET_KEY"),
            },
        ],
    },
    KeyProvider {
        id: "finra",
        label: "FINRA API",
        area: KeyArea::MarketGlobal,
        used_by: "not used yet; stored for future use (TRACE daily breadth and per-bond prints; TRACE reads the public monthly reports without it)",
        wired: false,
        optional: false,
        get_key_url: "https://developer.finra.org/",
        fields: &[
            KeyField {
                key_name: CLIENT_ID,
                label: "Client id",
                placeholder: "Client id",
                secret: false,
                personalbb: Some("FINRA_API_KEY"),
            },
            KeyField {
                key_name: CLIENT_SECRET,
                label: "Client secret",
                placeholder: "Client secret",
                secret: true,
                personalbb: Some("FINRA_API_SECRET"),
            },
        ],
    },
    KeyProvider {
        id: "factset",
        label: "FactSet",
        area: KeyArea::MarketGlobal,
        used_by: "not used yet; stored for future use (PersonalBB: fundamentals and estimates)",
        wired: false,
        optional: false,
        get_key_url: "https://developer.factset.com/",
        fields: &[
            KeyField {
                key_name: "username_serial",
                label: "Username-serial",
                placeholder: "COMPANY-123456",
                secret: false,
                personalbb: Some("FACTSET_USERNAME_SERIAL"),
            },
            key(Some("FACTSET_API_KEY")),
        ],
    },
    // ---- Macro ----
    KeyProvider {
        id: FRED_ID,
        label: "FRED / ALFRED",
        area: KeyArea::Macro,
        used_by: "MECO, ECO, GC, WIRP, CENB, USD, LIQ, FRD, FXFM, CRED, TERMP, ECFC, FORM, WEI",
        wired: true,
        optional: false,
        get_key_url: "https://fredaccount.stlouisfed.org/apikeys",
        fields: &[key(Some("FRED_API_KEY"))],
    },
    KeyProvider {
        id: "bls",
        label: "BLS",
        area: KeyArea::Macro,
        used_by: "connector ready, no function reads it yet; stored for future use (PersonalBB: CPI, payrolls)",
        wired: false,
        optional: true,
        get_key_url: "https://data.bls.gov/registrationEngine/",
        fields: &[key(Some("BLS_API_KEY"))],
    },
    KeyProvider {
        id: "bea",
        label: "BEA",
        area: KeyArea::Macro,
        used_by: "connector ready, no function reads it yet; stored for future use (PersonalBB: GDP, PCE)",
        wired: false,
        optional: false,
        get_key_url: "https://apps.bea.gov/API/signup/",
        fields: &[key(Some("BEA_API_KEY"))],
    },
    KeyProvider {
        id: "eia",
        label: "EIA",
        area: KeyArea::Macro,
        used_by: "connector ready, no function reads it yet; stored for future use (PersonalBB: energy stocks and prices)",
        wired: false,
        optional: false,
        get_key_url: "https://www.eia.gov/opendata/register.php",
        fields: &[key(Some("EIA_API_KEY"))],
    },
    // ---- Filings ----
    KeyProvider {
        id: SEC_EDGAR_ID,
        label: "SEC EDGAR contact",
        area: KeyArea::Filings,
        used_by: "US filings and statements (FA, CF), ALRT, MNA, IDS",
        wired: true,
        optional: false,
        get_key_url: "https://www.sec.gov/os/accessing-edgar-data",
        fields: &[KeyField {
            key_name: USER_AGENT,
            label: "Contact (app name and email)",
            placeholder: "MyApp me@example.com",
            secret: false,
            personalbb: Some("SEC_USER_AGENT"),
        }],
    },
    // ---- Crypto ----
    KeyProvider {
        id: "coingecko",
        label: "CoinGecko",
        area: KeyArea::Crypto,
        used_by: "not used yet; stored for future use (PersonalBB: coin prices and market caps)",
        wired: false,
        optional: true,
        get_key_url: "https://www.coingecko.com/en/developers/dashboard",
        fields: &[key(Some("COINGECKO_API_KEY"))],
    },
    // ---- News ----
    KeyProvider {
        id: "finnhub",
        label: "Finnhub",
        area: KeyArea::News,
        used_by: "connector ready, no function reads it yet; stored for future use (PersonalBB: company news, quotes)",
        wired: false,
        optional: false,
        get_key_url: "https://finnhub.io/dashboard",
        fields: &[key(Some("FINNHUB_API_KEY"))],
    },
    // ---- AI ----
    KeyProvider {
        id: ANTHROPIC_ID,
        label: "Anthropic",
        area: KeyArea::Ai,
        used_by: "NASK, RPT, WATCH (preferred when both AI keys are set)",
        wired: true,
        optional: false,
        get_key_url: "https://console.anthropic.com/settings/keys",
        fields: &[key(Some("ANTHROPIC_API_KEY"))],
    },
    KeyProvider {
        id: OPENAI_ID,
        label: "OpenAI",
        area: KeyArea::Ai,
        used_by: "NASK, RPT, WATCH (used when no Anthropic key is set)",
        wired: true,
        optional: false,
        get_key_url: "https://platform.openai.com/api-keys",
        fields: &[key(None)],
    },
    // ---- Alternative data ----
    KeyProvider {
        id: OPENSANCTIONS_ID,
        label: "OpenSanctions",
        area: KeyArea::AltData,
        used_by: "sanctions and PEP matches in security identity (IDS)",
        wired: true,
        optional: true,
        get_key_url: "https://www.opensanctions.org/api/",
        fields: &[key(None)],
    },
    KeyProvider {
        id: "aisstream",
        label: "AISStream",
        area: KeyArea::AltData,
        used_by: "not used yet; stored for future use (PersonalBB: live ship positions)",
        wired: false,
        optional: false,
        get_key_url: "https://aisstream.io/apikeys",
        fields: &[key(Some("AISSTREAM_API_KEY"))],
    },
    KeyProvider {
        id: "opensky",
        label: "OpenSky",
        area: KeyArea::AltData,
        used_by: "not used yet; stored for future use (PersonalBB: flight tracks)",
        wired: false,
        optional: false,
        get_key_url: "https://opensky-network.org/my-opensky/account",
        fields: &[
            KeyField {
                key_name: CLIENT_ID,
                label: "Client id",
                placeholder: "Client id",
                secret: false,
                personalbb: Some("OPENSKY_CLIENT_ID"),
            },
            KeyField {
                key_name: CLIENT_SECRET,
                label: "Client secret",
                placeholder: "Client secret",
                secret: true,
                personalbb: Some("OPENSKY_CLIENT_SECRET"),
            },
            KeyField {
                key_name: "permission",
                label: "Permission note",
                placeholder: "Who granted access, and when",
                secret: false,
                personalbb: Some("OPENSKY_PERMISSION"),
            },
        ],
    },
];

/// The row of `provider_id`, if catalogued.
#[must_use]
pub fn provider(provider_id: &str) -> Option<&'static KeyProvider> {
    KEY_PROVIDERS.iter().find(|p| p.id == provider_id)
}

/// The catalogued field `(provider_id, key_name)`, if any.
#[must_use]
pub fn field(provider_id: &str, key_name: &str) -> Option<&'static KeyField> {
    provider(provider_id)?
        .fields
        .iter()
        .find(|f| f.key_name == key_name)
}

/// The `(row, field)` a PersonalBB credential name fills, if any.
#[must_use]
pub fn by_personalbb(name: &str) -> Option<(&'static KeyProvider, &'static KeyField)> {
    KEY_PROVIDERS.iter().find_map(|p| {
        p.fields
            .iter()
            .find(|f| f.personalbb == Some(name))
            .map(|f| (p, f))
    })
}

/// Every PersonalBB credential name the catalog maps, in catalog order.
pub fn personalbb_names() -> impl Iterator<Item = &'static str> {
    KEY_PROVIDERS
        .iter()
        .flat_map(|p| p.fields.iter().filter_map(|f| f.personalbb))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_and_fields_are_unique_and_valid() {
        let mut ids = HashSet::new();
        for p in KEY_PROVIDERS {
            assert!(ids.insert(p.id), "duplicate provider {}", p.id);
            assert!(crate::ProviderId::new(p.id).is_ok(), "bad id {}", p.id);
            assert!(!p.fields.is_empty(), "{} has no field", p.id);
            assert!(p.get_key_url.starts_with("https://"), "{} link", p.id);
            assert!(!p.used_by.is_empty());
            let mut names = HashSet::new();
            for f in p.fields {
                assert!(names.insert(f.key_name), "duplicate field {}.{}", p.id, f.key_name);
            }
        }
    }

    #[test]
    fn rows_are_grouped_in_area_order() {
        let areas: Vec<KeyArea> = KEY_PROVIDERS.iter().map(|p| p.area).collect();
        let mut sorted = areas.clone();
        sorted.sort();
        assert_eq!(areas, sorted);
        for a in KeyArea::ALL {
            assert!(areas.contains(&a), "empty area {}", a.id());
        }
    }

    #[test]
    fn every_personalbb_secret_name_maps_once() {
        // PersonalBB `SECRET_NAMES` plus the two names its connectors read on their own.
        let pbb = [
            "BRAPI_TOKEN",
            "FRED_API_KEY",
            "TIINGO_API_KEY",
            "SEC_USER_AGENT",
            "COINGECKO_API_KEY",
            "FINNHUB_API_KEY",
            "AISSTREAM_API_KEY",
            "OPENSKY_PERMISSION",
            "OPENSKY_CLIENT_ID",
            "OPENSKY_CLIENT_SECRET",
            "ANTHROPIC_API_KEY",
            "BLS_API_KEY",
            "BEA_API_KEY",
            "EIA_API_KEY",
            "POLYGON_API_KEY",
            "ALPACA_API_KEY_ID",
            "ALPACA_API_SECRET_KEY",
            "FINRA_API_KEY",
            "FINRA_API_SECRET",
            "OPENFIGI_API_KEY",
            "FACTSET_API_KEY",
            "FACTSET_USERNAME_SERIAL",
        ];
        let mapped: Vec<&str> = personalbb_names().collect();
        let set: HashSet<&str> = mapped.iter().copied().collect();
        assert_eq!(set.len(), mapped.len(), "a PersonalBB name maps twice");
        for n in pbb {
            assert!(by_personalbb(n).is_some(), "{n} unmapped");
        }
        assert_eq!(mapped.len(), pbb.len());
    }

    #[test]
    fn unwired_rows_come_from_personalbb() {
        for p in KEY_PROVIDERS.iter().filter(|p| !p.wired) {
            assert!(
                p.fields.iter().any(|f| f.personalbb.is_some()),
                "{} is unwired and not a PersonalBB credential",
                p.id
            );
        }
    }

    #[test]
    fn lookups() {
        assert_eq!(field(FRED_ID, API_KEY).map(|f| f.secret), Some(true));
        assert_eq!(field(SEC_EDGAR_ID, USER_AGENT).map(|f| f.secret), Some(false));
        assert!(field("nope", API_KEY).is_none());
        let (p, f) = by_personalbb("ALPACA_API_SECRET_KEY").unwrap_or_else(|| unreachable!());
        assert_eq!((p.id, f.key_name), ("alpaca", CLIENT_SECRET));
    }
}
