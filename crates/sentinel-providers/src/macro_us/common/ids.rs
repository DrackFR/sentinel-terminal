//! Canonical US series identifiers and resolver-independent normalization
//! (SPEC-0034 §4.2, Rule D1).
//!
//! Canonical form: `<ns>:<normalized code>` with lower-case namespace (`bls`, `bea`,
//! `eia`, `fiscal`, `cftc`). Every parse failure is [`ProviderError::Unsupported`] and
//! triggers zero transport calls.

use sentinel_core::SeriesId;

use super::period::UsFrequency;
use crate::error::ProviderError;

/// Maximum canonical `SeriesId` byte length (matches `sentinel-core` `validate_key`).
pub const MAX_SERIES_ID_LEN: usize = 128;

/// Static mapping between a user-facing prefix, canonical namespace and provider id (§4.2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsPrefix {
    /// Upper-case user prefix (e.g. `"BLS"`).
    pub prefix: &'static str,
    /// Lower-case canonical namespace (e.g. `"bls"`).
    pub namespace: &'static str,
    /// `provider.toml` id (e.g. `"fiscal_data"`).
    pub provider_id: &'static str,
}

/// The five US federal statistics prefixes registered in Sentinel (§4.2.6).
pub const US_PREFIXES: [UsPrefix; 5] = [
    UsPrefix {
        prefix: "BLS",
        namespace: "bls",
        provider_id: "bls",
    },
    UsPrefix {
        prefix: "BEA",
        namespace: "bea",
        provider_id: "bea",
    },
    UsPrefix {
        prefix: "EIA",
        namespace: "eia",
        provider_id: "eia",
    },
    UsPrefix {
        prefix: "FISCAL",
        namespace: "fiscal",
        provider_id: "fiscal_data",
    },
    UsPrefix {
        prefix: "CFTC",
        namespace: "cftc",
        provider_id: "cftc_cot",
    },
];

/// Typed key across all five US federal statistics providers (§4.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum UsSeriesKey {
    /// Bureau of Labor Statistics (`bls:<SERIESID>[/AAVG]`).
    Bls(BlsKey),
    /// Bureau of Economic Analysis (`bea:<DataSetName>/<TableName>/<SeriesCode>/<F>`).
    Bea(BeaKey),
    /// Energy Information Administration (`eia:<V1SERIESID>`).
    Eia(EiaKey),
    /// US Treasury FiscalData (`fiscal:...`).
    Fiscal(FiscalKey),
    /// CFTC Commitments of Traders (`cftc:<report>/<variant>/<code>/<measure>`).
    Cftc(CftcKey),
}

/// Parsed BLS series key (§4.2.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlsKey {
    /// Native BLS series id matching `^[A-Z0-9_#-]{1,40}$`.
    pub series_id: String,
    /// `true` when the id carries the `/AAVG` annual-average suffix (reserved until P9).
    pub annual_average: bool,
}

/// BEA dataset supported by SPEC-0034 (§4.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BeaDataset {
    /// National Income and Product Accounts (`NIPA`).
    Nipa,
    /// National Income and Product Accounts Underlying Detail (`NIUnderlyingDetail`).
    NiUnderlyingDetail,
}

impl BeaDataset {
    /// Official BEA spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nipa => "NIPA",
            Self::NiUnderlyingDetail => "NIUnderlyingDetail",
        }
    }
}

/// BEA frequency code (`A`, `Q`, `M`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BeaFrequency {
    /// Annual.
    A,
    /// Quarterly.
    Q,
    /// Monthly.
    M,
}

impl BeaFrequency {
    /// Single-character BEA API frequency code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::Q => "Q",
            Self::M => "M",
        }
    }

    /// Corresponding shared frequency enum.
    #[must_use]
    pub const fn to_us_frequency(self) -> UsFrequency {
        match self {
            Self::A => UsFrequency::A,
            Self::Q => UsFrequency::Q,
            Self::M => UsFrequency::M,
        }
    }
}

/// Parsed BEA series key (§4.2.2).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BeaKey {
    /// Dataset (`NIPA` or `NIUnderlyingDetail`).
    pub dataset: BeaDataset,
    /// Table name matching `^[A-Z][0-9A-Z]{4,8}$`.
    pub table_name: String,
    /// Series code matching `^[A-Z0-9]{1,16}$`.
    pub series_code: String,
    /// Frequency (`A`, `Q`, `M`).
    pub frequency: BeaFrequency,
}

/// Parsed EIA series key (§4.2.3).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EiaKey {
    /// Legacy v1 series id normalized to ASCII upper case.
    pub series_id: String,
    /// Frequency encoded by the trailing `.D`/`.W`/`.M`/`.Q`/`.A` suffix.
    pub frequency: UsFrequency,
}

/// FiscalData endpoint family (§4.2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FiscalEndpoint {
    /// Debt to the Penny (`v2/accounting/od/debt_to_penny`).
    DebtToPenny,
    /// Daily Treasury Statement operating cash balance (`v1/accounting/dts/operating_cash_balance`).
    DtsOperatingCashBalance,
    /// Average Interest Rates on U.S. Treasury Securities (`v2/accounting/od/avg_interest_rates`).
    AvgInterestRates,
    /// Monthly Treasury Statement Table 1 (`v1/accounting/mts/mts_table_1`).
    MtsTable1,
}

/// Debt to the Penny column selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DtpField {
    /// `tot_pub_debt_out_amt`.
    Total,
    /// `debt_held_public_amt`.
    Public,
    /// `intragov_hold_amt`.
    Intragov,
}

/// MTS Table 1 column selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mts1Field {
    /// `current_month_gross_rcpt_amt`.
    Receipts,
    /// `current_month_gross_outly_amt`.
    Outlays,
    /// `current_month_dfct_sur_amt`.
    Deficit,
}

/// Parsed FiscalData closed-catalogue key (§4.2.4).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FiscalKey {
    /// `fiscal:dtp/{total|public|intragov}`.
    Dtp(DtpField),
    /// `fiscal:dts/tga_close`.
    DtsTgaClose,
    /// `fiscal:air/<type_slug>/<desc_slug>`.
    Air {
        /// Slug of `security_type_desc`.
        security_type: String,
        /// Slug of `security_desc`.
        security_desc: String,
    },
    /// `fiscal:mts1/{receipts|outlays|deficit}`.
    Mts1(Mts1Field),
}

impl FiscalKey {
    /// Endpoint serving this key.
    #[must_use]
    pub const fn endpoint(&self) -> FiscalEndpoint {
        match self {
            Self::Dtp(_) => FiscalEndpoint::DebtToPenny,
            Self::DtsTgaClose => FiscalEndpoint::DtsOperatingCashBalance,
            Self::Air { .. } => FiscalEndpoint::AvgInterestRates,
            Self::Mts1(_) => FiscalEndpoint::MtsTable1,
        }
    }
}

/// CFTC Commitments of Traders report family (§4.2.5, §4.10.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CftcReport {
    /// Legacy (`6dca-aqww` / `jun7-fc8e`).
    Legacy,
    /// Disaggregated (`72hh-3qpy` / `kh3c-gbw2`).
    Disagg,
    /// Traders in Financial Futures (`gpe5-46if` / `yw9f-hn96`).
    Tff,
}

impl CftcReport {
    /// Canonical lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Disagg => "disagg",
            Self::Tff => "tff",
        }
    }

    /// Display name for attribution strings (§4.5.4).
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Legacy => "Legacy",
            Self::Disagg => "Disaggregated",
            Self::Tff => "TFF",
        }
    }
}

/// CFTC report variant: futures only or futures and options combined (§4.2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CftcVariant {
    /// Futures only (`fo`).
    Fo,
    /// Futures and options combined (`fc`).
    Fc,
}

impl CftcVariant {
    /// Canonical lowercase code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fo => "fo",
            Self::Fc => "fc",
        }
    }

    /// Display name for attribution strings (§4.5.4).
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Fo => "Futures Only",
            Self::Fc => "Combined",
        }
    }
}

/// CFTC trader category (§4.10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CftcCategory {
    /// Legacy non-commercials.
    Noncomm,
    /// Legacy commercials.
    Comm,
    /// Disaggregated producer/merchant/processor/user.
    ProdMerc,
    /// Disaggregated swap dealers.
    Swap,
    /// Disaggregated managed money.
    MMoney,
    /// Disaggregated and TFF other reportables.
    OtherRept,
    /// TFF dealer/intermediary.
    Dealer,
    /// TFF asset manager/institutional.
    AssetMgr,
    /// TFF leveraged funds.
    LevMoney,
    /// Non-reportable positions (all reports).
    Nonrept,
    /// Total reportable positions (all reports).
    TotRept,
}

impl CftcCategory {
    /// Canonical lowercase code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Noncomm => "noncomm",
            Self::Comm => "comm",
            Self::ProdMerc => "prod_merc",
            Self::Swap => "swap",
            Self::MMoney => "m_money",
            Self::OtherRept => "other_rept",
            Self::Dealer => "dealer",
            Self::AssetMgr => "asset_mgr",
            Self::LevMoney => "lev_money",
            Self::Nonrept => "nonrept",
            Self::TotRept => "tot_rept",
        }
    }

    /// Whether `(report, self)` has a spread column in §4.10.2.
    #[must_use]
    pub const fn has_spread(self, report: CftcReport) -> bool {
        matches!(
            (report, self),
            (CftcReport::Legacy, Self::Noncomm)
                | (
                    CftcReport::Disagg,
                    Self::Swap | Self::MMoney | Self::OtherRept
                )
                | (
                    CftcReport::Tff,
                    Self::Dealer | Self::AssetMgr | Self::LevMoney | Self::OtherRept
                )
        )
    }

    /// Whether `self` belongs to `report`.
    #[must_use]
    pub const fn valid_for(self, report: CftcReport) -> bool {
        match report {
            CftcReport::Legacy => matches!(
                self,
                Self::Noncomm | Self::Comm | Self::Nonrept | Self::TotRept
            ),
            CftcReport::Disagg => matches!(
                self,
                Self::ProdMerc
                    | Self::Swap
                    | Self::MMoney
                    | Self::OtherRept
                    | Self::Nonrept
                    | Self::TotRept
            ),
            CftcReport::Tff => matches!(
                self,
                Self::Dealer
                    | Self::AssetMgr
                    | Self::LevMoney
                    | Self::OtherRept
                    | Self::Nonrept
                    | Self::TotRept
            ),
        }
    }
}

/// Position side or derived statistic (§4.2.5, §4.10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CftcSide {
    /// Long positions.
    Long,
    /// Short positions.
    Short,
    /// Spreading positions.
    Spread,
    /// Derived net (`long - short`).
    Net,
    /// Derived net percent of open interest (`100 * (long - short) / open_interest_all`).
    NetPctOi,
}

impl CftcSide {
    /// Canonical lowercase suffix.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Long => "long",
            Self::Short => "short",
            Self::Spread => "spread",
            Self::Net => "net",
            Self::NetPctOi => "net_pct_oi",
        }
    }

    /// `true` for Sentinel-derived measures (`net`, `net_pct_oi`).
    #[must_use]
    pub const fn is_derived(self) -> bool {
        matches!(self, Self::Net | Self::NetPctOi)
    }
}

/// CFTC measure (`oi` or `<category>_<side>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CftcMeasure {
    /// Open interest (`open_interest_all`).
    Oi,
    /// Category position or derived measure.
    Category {
        /// Trader category.
        category: CftcCategory,
        /// Side or derived measure.
        side: CftcSide,
    },
}

impl CftcMeasure {
    /// `true` when derived by Sentinel (`net` or `net_pct_oi`).
    #[must_use]
    pub const fn is_derived(self) -> bool {
        match self {
            Self::Oi => false,
            Self::Category { side, .. } => side.is_derived(),
        }
    }

    /// Formats the measure segment (`oi` or `<category>_<side>`).
    #[must_use]
    pub fn format_segment(self) -> String {
        match self {
            Self::Oi => "oi".to_owned(),
            Self::Category { category, side } => {
                format!("{}_{}", category.as_str(), side.as_str())
            }
        }
    }
}

/// Validated 6-byte ASCII CFTC contract market code (`^[0-9A-Z]{5}[0-9A-Z+]$`, §4.2.5).
///
/// Stored inline as `[u8; 6]` so [`CftcKey`] is `Copy` and emits zero heap allocations
/// per row during parsing and measure derivation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CftcCode([u8; 6]);

impl CftcCode {
    /// Validates and wraps a 6-byte CFTC contract market code (`^[0-9A-Z]{5}[0-9A-Z+]$`).
    pub fn new(raw: &str) -> Result<Self, ProviderError> {
        let cb = raw.as_bytes();
        if cb.len() != 6
            || !cb[..5]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            || !(cb[5].is_ascii_uppercase() || cb[5].is_ascii_digit() || cb[5] == b'+')
        {
            return Err(ProviderError::Unsupported(
                "CFTC contract code must match ^[0-9A-Z]{5}[0-9A-Z+]$".into(),
            ));
        }
        let mut bytes = [0u8; 6];
        bytes.copy_from_slice(cb);
        Ok(Self(bytes))
    }

    /// Borrowed ASCII string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("")
    }
}

impl std::fmt::Debug for CftcCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CftcCode").field(&self.as_str()).finish()
    }
}

impl std::fmt::Display for CftcCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<&str> for CftcCode {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

/// Parsed CFTC series key (§4.2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CftcKey {
    /// Report family (`legacy`, `disagg`, `tff`).
    pub report: CftcReport,
    /// Variant (`fo`, `fc`).
    pub variant: CftcVariant,
    /// Official 6-byte CFTC contract market code (`^[0-9A-Z]{5}[0-9A-Z+]$`).
    pub code: CftcCode,
    /// Requested measure.
    pub measure: CftcMeasure,
}

/// FiscalData slug rule (§4.2.4):
/// 1. lower-case ASCII;
/// 2. every run of characters outside `[a-z0-9]` becomes one `_`;
/// 3. leading and trailing `_` are trimmed.
#[must_use]
pub fn slug(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_underscore = true;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            out.push(lower);
            prev_underscore = false;
        } else if !prev_underscore {
            out.push('_');
            prev_underscore = true;
        }
    }
    if out.ends_with('_') {
        out.pop();
    }
    out
}

fn check_common_chars(code: &str) -> Result<(), ProviderError> {
    if code.is_empty() || code.len() > MAX_SERIES_ID_LEN {
        return Err(ProviderError::Unsupported(
            "series code is empty or exceeds 128 bytes".into(),
        ));
    }
    if code
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '{' | '}' | '%'))
    {
        return Err(ProviderError::Unsupported(
            "series code contains forbidden characters".into(),
        ));
    }
    Ok(())
}

fn check_canonical_len(ns: &str, code: &str) -> Result<(), ProviderError> {
    if ns.len() + 1 + code.len() > MAX_SERIES_ID_LEN {
        return Err(ProviderError::Unsupported(
            "canonical series id exceeds 128 bytes".into(),
        ));
    }
    Ok(())
}

fn parse_bls_code(code: &str) -> Result<BlsKey, ProviderError> {
    check_common_chars(code)?;
    let (base, annual_average) = match code.strip_suffix("/AAVG") {
        Some(prefix) => (prefix, true),
        None => (code, false),
    };
    if base.is_empty() || base.len() > 40 {
        return Err(ProviderError::Unsupported(
            "BLS series id must be 1..=40 characters".into(),
        ));
    }
    if !base
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'_' | b'#' | b'-'))
    {
        return Err(ProviderError::Unsupported(
            "BLS series id must match ^[A-Z0-9_#-]{1,40}$".into(),
        ));
    }
    let key = BlsKey {
        series_id: base.to_owned(),
        annual_average,
    };
    check_canonical_len("bls", &format_bls_code(&key))?;
    Ok(key)
}

fn format_bls_code(key: &BlsKey) -> String {
    if key.annual_average {
        format!("{}/AAVG", key.series_id)
    } else {
        key.series_id.clone()
    }
}

fn parse_bea_code(code: &str) -> Result<BeaKey, ProviderError> {
    check_common_chars(code)?;
    let mut parts = code.split('/');
    let ds = parts
        .next()
        .ok_or_else(|| ProviderError::Unsupported("missing BEA dataset".into()))?;
    let table = parts
        .next()
        .ok_or_else(|| ProviderError::Unsupported("missing BEA table".into()))?;
    let series = parts
        .next()
        .ok_or_else(|| ProviderError::Unsupported("missing BEA series code".into()))?;
    let freq = parts
        .next()
        .ok_or_else(|| ProviderError::Unsupported("missing BEA frequency".into()))?;
    if parts.next().is_some() {
        return Err(ProviderError::Unsupported(
            "unexpected extra segment in BEA series id".into(),
        ));
    }
    let dataset = if ds.eq_ignore_ascii_case("NIPA") {
        BeaDataset::Nipa
    } else if ds.eq_ignore_ascii_case("NIUnderlyingDetail") {
        BeaDataset::NiUnderlyingDetail
    } else {
        return Err(ProviderError::Unsupported("unsupported BEA dataset".into()));
    };
    let table_bytes = table.as_bytes();
    if !(5..=9).contains(&table_bytes.len())
        || !table_bytes[0].is_ascii_uppercase()
        || !table_bytes[1..]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Err(ProviderError::Unsupported(
            "BEA TableName must match ^[A-Z][0-9A-Z]{4,8}$".into(),
        ));
    }
    if !(1..=16).contains(&series.len())
        || !series
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Err(ProviderError::Unsupported(
            "BEA SeriesCode must match ^[A-Z0-9]{1,16}$".into(),
        ));
    }
    let frequency = match freq {
        "A" => BeaFrequency::A,
        "Q" => BeaFrequency::Q,
        "M" => BeaFrequency::M,
        _ => {
            return Err(ProviderError::Unsupported(
                "BEA frequency must be A, Q or M".into(),
            ));
        }
    };
    let key = BeaKey {
        dataset,
        table_name: table.to_owned(),
        series_code: series.to_owned(),
        frequency,
    };
    check_canonical_len("bea", &format_bea_code(&key))?;
    Ok(key)
}

fn format_bea_code(key: &BeaKey) -> String {
    format!(
        "{}/{}/{}/{}",
        key.dataset.as_str(),
        key.table_name,
        key.series_code,
        key.frequency.as_str()
    )
}

fn parse_eia_code(code: &str) -> Result<EiaKey, ProviderError> {
    check_common_chars(code)?;
    let upper = code.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if !(3..=101).contains(&bytes.len())
        || !(bytes[0].is_ascii_uppercase() || bytes[0].is_ascii_digit())
        || !bytes[1..].iter().all(|b| {
            b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
        })
    {
        return Err(ProviderError::Unsupported(
            "EIA series id must match ^[A-Z0-9][A-Z0-9_.\\-]{2,100}$".into(),
        ));
    }
    let (_, suffix) = upper.rsplit_once('.').ok_or_else(|| {
        ProviderError::Unsupported("EIA series id must end in a frequency suffix".into())
    })?;
    let frequency = match suffix {
        "D" => UsFrequency::D,
        "W" => UsFrequency::W,
        "M" => UsFrequency::M,
        "Q" => UsFrequency::Q,
        "A" => UsFrequency::A,
        _ => {
            return Err(ProviderError::Unsupported(
                "EIA series frequency suffix must be D, W, M, Q or A".into(),
            ));
        }
    };
    check_canonical_len("eia", &upper)?;
    Ok(EiaKey {
        series_id: upper,
        frequency,
    })
}

fn is_valid_slug(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('_')
        && !s.ends_with('_')
        && !s.contains("__")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn parse_fiscal_code(code: &str) -> Result<FiscalKey, ProviderError> {
    check_common_chars(code)?;
    let key = match code {
        "dtp/total" => FiscalKey::Dtp(DtpField::Total),
        "dtp/public" => FiscalKey::Dtp(DtpField::Public),
        "dtp/intragov" => FiscalKey::Dtp(DtpField::Intragov),
        "dts/tga_close" => FiscalKey::DtsTgaClose,
        "mts1/receipts" => FiscalKey::Mts1(Mts1Field::Receipts),
        "mts1/outlays" => FiscalKey::Mts1(Mts1Field::Outlays),
        "mts1/deficit" => FiscalKey::Mts1(Mts1Field::Deficit),
        _ => {
            if let Some(rest) = code.strip_prefix("air/") {
                let Some((ty, desc)) = rest.split_once('/') else {
                    return Err(ProviderError::Unsupported(
                        "fiscal air id must be fiscal:air/<type>/<desc>".into(),
                    ));
                };
                if desc.contains('/') || !is_valid_slug(ty) || !is_valid_slug(desc) {
                    return Err(ProviderError::Unsupported(
                        "invalid fiscal air slug segment".into(),
                    ));
                }
                FiscalKey::Air {
                    security_type: ty.to_owned(),
                    security_desc: desc.to_owned(),
                }
            } else {
                return Err(ProviderError::Unsupported(
                    "unknown FiscalData series id".into(),
                ));
            }
        }
    };
    check_canonical_len("fiscal", &format_fiscal_code(&key))?;
    Ok(key)
}

fn format_fiscal_code(key: &FiscalKey) -> String {
    match key {
        FiscalKey::Dtp(DtpField::Total) => "dtp/total".to_owned(),
        FiscalKey::Dtp(DtpField::Public) => "dtp/public".to_owned(),
        FiscalKey::Dtp(DtpField::Intragov) => "dtp/intragov".to_owned(),
        FiscalKey::DtsTgaClose => "dts/tga_close".to_owned(),
        FiscalKey::Air {
            security_type,
            security_desc,
        } => format!("air/{security_type}/{security_desc}"),
        FiscalKey::Mts1(Mts1Field::Receipts) => "mts1/receipts".to_owned(),
        FiscalKey::Mts1(Mts1Field::Outlays) => "mts1/outlays".to_owned(),
        FiscalKey::Mts1(Mts1Field::Deficit) => "mts1/deficit".to_owned(),
    }
}

fn parse_cftc_measure(report: CftcReport, s: &str) -> Result<CftcMeasure, ProviderError> {
    if s == "oi" {
        return Ok(CftcMeasure::Oi);
    }
    let (cat_str, side) = if let Some(prefix) = s.strip_suffix("_net_pct_oi") {
        (prefix, CftcSide::NetPctOi)
    } else if let Some(prefix) = s.strip_suffix("_long") {
        (prefix, CftcSide::Long)
    } else if let Some(prefix) = s.strip_suffix("_short") {
        (prefix, CftcSide::Short)
    } else if let Some(prefix) = s.strip_suffix("_spread") {
        (prefix, CftcSide::Spread)
    } else if let Some(prefix) = s.strip_suffix("_net") {
        (prefix, CftcSide::Net)
    } else {
        return Err(ProviderError::Unsupported("unknown CFTC measure".into()));
    };
    let category = match cat_str {
        "noncomm" => CftcCategory::Noncomm,
        "comm" => CftcCategory::Comm,
        "prod_merc" => CftcCategory::ProdMerc,
        "swap" => CftcCategory::Swap,
        "m_money" => CftcCategory::MMoney,
        "other_rept" => CftcCategory::OtherRept,
        "dealer" => CftcCategory::Dealer,
        "asset_mgr" => CftcCategory::AssetMgr,
        "lev_money" => CftcCategory::LevMoney,
        "nonrept" => CftcCategory::Nonrept,
        "tot_rept" => CftcCategory::TotRept,
        _ => {
            return Err(ProviderError::Unsupported("unknown CFTC category".into()));
        }
    };
    if !category.valid_for(report) {
        return Err(ProviderError::Unsupported(
            "CFTC category does not belong to report".into(),
        ));
    }
    if side == CftcSide::Spread && !category.has_spread(report) {
        return Err(ProviderError::Unsupported(
            "CFTC category has no spread measure".into(),
        ));
    }
    Ok(CftcMeasure::Category { category, side })
}

fn parse_cftc_code(code: &str) -> Result<CftcKey, ProviderError> {
    check_common_chars(code)?;
    let mut parts = code.split('/');
    let report_s = parts
        .next()
        .ok_or_else(|| ProviderError::Unsupported("missing CFTC report".into()))?;
    let variant_s = parts
        .next()
        .ok_or_else(|| ProviderError::Unsupported("missing CFTC variant".into()))?;
    let contract = parts
        .next()
        .ok_or_else(|| ProviderError::Unsupported("missing CFTC contract code".into()))?;
    let measure_s = parts
        .next()
        .ok_or_else(|| ProviderError::Unsupported("missing CFTC measure".into()))?;
    if parts.next().is_some() {
        return Err(ProviderError::Unsupported(
            "unexpected extra segment in CFTC series id".into(),
        ));
    }
    let report = match report_s {
        "legacy" => CftcReport::Legacy,
        "disagg" => CftcReport::Disagg,
        "tff" => CftcReport::Tff,
        _ => return Err(ProviderError::Unsupported("unknown CFTC report".into())),
    };
    let variant = match variant_s {
        "fo" => CftcVariant::Fo,
        "fc" => CftcVariant::Fc,
        _ => return Err(ProviderError::Unsupported("unknown CFTC variant".into())),
    };
    // SoQL-injection guard: ^[0-9A-Z]{5}[0-9A-Z+]$ (§4.2.5).
    let code_val = CftcCode::new(contract)?;
    let measure = parse_cftc_measure(report, measure_s)?;
    let key = CftcKey {
        report,
        variant,
        code: code_val,
        measure,
    };
    check_canonical_len("cftc", &format_cftc_code(&key))?;
    Ok(key)
}

fn format_cftc_code(key: &CftcKey) -> String {
    format!(
        "{}/{}/{}/{}",
        key.report.as_str(),
        key.variant.as_str(),
        key.code,
        key.measure.format_segment()
    )
}

/// Applies the exact grammar of §4.2.1–§4.2.5 to the code after `PREFIX:`
/// (prefix matched case-insensitively). Returns the normalized code, never fetches.
pub fn normalize_us_code(prefix: &str, code: &str) -> Result<String, ProviderError> {
    if prefix.eq_ignore_ascii_case("BLS") {
        Ok(format_bls_code(&parse_bls_code(code)?))
    } else if prefix.eq_ignore_ascii_case("BEA") {
        Ok(format_bea_code(&parse_bea_code(code)?))
    } else if prefix.eq_ignore_ascii_case("EIA") {
        Ok(parse_eia_code(code)?.series_id)
    } else if prefix.eq_ignore_ascii_case("FISCAL") {
        Ok(format_fiscal_code(&parse_fiscal_code(code)?))
    } else if prefix.eq_ignore_ascii_case("CFTC") {
        Ok(format_cftc_code(&parse_cftc_code(code)?))
    } else {
        Err(ProviderError::Unsupported("unknown US macro prefix".into()))
    }
}

/// Parses any canonical id of `macro_us` (§4.2) into its typed form.
pub fn parse_series_id(id: &SeriesId) -> Result<UsSeriesKey, ProviderError> {
    let raw = id.as_str();
    let Some((ns, code)) = raw.split_once(':') else {
        return Err(ProviderError::Unsupported(
            "US macro series id must use <ns>:<code> canonical form".into(),
        ));
    };
    match ns {
        "bls" => Ok(UsSeriesKey::Bls(parse_bls_code(code)?)),
        "bea" => Ok(UsSeriesKey::Bea(parse_bea_code(code)?)),
        "eia" => Ok(UsSeriesKey::Eia(parse_eia_code(code)?)),
        "fiscal" => Ok(UsSeriesKey::Fiscal(parse_fiscal_code(code)?)),
        "cftc" => Ok(UsSeriesKey::Cftc(parse_cftc_code(code)?)),
        _ => Err(ProviderError::Unsupported(
            "unknown US macro namespace".into(),
        )),
    }
}

/// Formats a typed US macro key back into its canonical [`SeriesId`].
pub fn format_series_id(key: &UsSeriesKey) -> Result<SeriesId, ProviderError> {
    let s = match key {
        UsSeriesKey::Bls(k) => format!("bls:{}", format_bls_code(k)),
        UsSeriesKey::Bea(k) => format!("bea:{}", format_bea_code(k)),
        UsSeriesKey::Eia(k) => format!("eia:{}", k.series_id),
        UsSeriesKey::Fiscal(k) => format!("fiscal:{}", format_fiscal_code(k)),
        UsSeriesKey::Cftc(k) => format!("cftc:{}", format_cftc_code(k)),
    };
    SeriesId::new(s).map_err(ProviderError::from)
}

/// Parses a `bls:...` canonical [`SeriesId`] directly into a [`BlsKey`].
pub fn parse_bls_id(id: &SeriesId) -> Result<BlsKey, ProviderError> {
    match parse_series_id(id)? {
        UsSeriesKey::Bls(k) => Ok(k),
        _ => Err(ProviderError::Unsupported(
            "expected bls:<SERIESID> series id".into(),
        )),
    }
}

/// Parses a `bea:...` canonical [`SeriesId`] directly into a [`BeaKey`].
pub fn parse_bea_id(id: &SeriesId) -> Result<BeaKey, ProviderError> {
    match parse_series_id(id)? {
        UsSeriesKey::Bea(k) => Ok(k),
        _ => Err(ProviderError::Unsupported(
            "expected bea:<DataSetName>/<TableName>/<SeriesCode>/<F> series id".into(),
        )),
    }
}

/// Parses an `eia:...` canonical [`SeriesId`] directly into an [`EiaKey`].
pub fn parse_eia_id(id: &SeriesId) -> Result<EiaKey, ProviderError> {
    match parse_series_id(id)? {
        UsSeriesKey::Eia(k) => Ok(k),
        _ => Err(ProviderError::Unsupported(
            "expected eia:<V1SERIESID> series id".into(),
        )),
    }
}

/// Parses a `fiscal:...` canonical [`SeriesId`] directly into a [`FiscalKey`].
pub fn parse_fiscal_id(id: &SeriesId) -> Result<FiscalKey, ProviderError> {
    match parse_series_id(id)? {
        UsSeriesKey::Fiscal(k) => Ok(k),
        _ => Err(ProviderError::Unsupported(
            "expected fiscal:... series id".into(),
        )),
    }
}

/// Parses a `cftc:...` canonical [`SeriesId`] directly into a [`CftcKey`].
pub fn parse_cftc_id(id: &SeriesId) -> Result<CftcKey, ProviderError> {
    match parse_series_id(id)? {
        UsSeriesKey::Cftc(k) => Ok(k),
        _ => Err(ProviderError::Unsupported(
            "expected cftc:<report>/<variant>/<code>/<measure> series id".into(),
        )),
    }
}
