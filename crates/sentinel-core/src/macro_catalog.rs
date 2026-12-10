//! The closed macro catalog of `ECO BR` / `ECO US` and `ECAL` (vertical slice 3).
//!
//! A static, closed list: the host syncs a region's whole catalog in one job and the UI
//! never sends free-form series ids (brief §7.3, TECHLEAD 2026-12-09). Ids follow the
//! connector conventions: `bcb.sgs.<code>`, `ibge.sidra.<agregado>.<variavel>`,
//! `fred.<ID>`, and the reference-pinned Focus ids `bcb.focus.anuais.<IND>.<YYYY>`.
//!
//! Also the Arrow contract of the monitor reader (`query_macro_monitor_arrow`).

use std::fmt;

use arrow_schema::{DataType, Field, Schema, TimeUnit};

use crate::bitemporal::SeriesId;
use crate::econ_calendar::ReleaseKind;
use crate::error::CoreError;

/// A macro region (`MECO` modifier, `ECAL` filter, `provider.trigger_macro_sync` region).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum MacroRegion {
    /// Brazil (BCB, IBGE; keyless).
    Br,
    /// United States (FRED/ALFRED; BYOK key).
    Us,
}

impl MacroRegion {
    /// Both regions, in display order.
    pub const ALL: [Self; 2] = [Self::Br, Self::Us];

    /// The wire value: `"BR"` or `"US"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Br => "BR",
            Self::Us => "US",
        }
    }

    /// The SPEC-0031 §4.6.1 Arrow literal: `"br"` or `"us"`.
    #[must_use]
    pub const fn arrow_literal(self) -> &'static str {
        match self {
            Self::Br => "br",
            Self::Us => "us",
        }
    }

    /// The region of a wire value (exact, case-sensitive); `None` otherwise.
    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|region| region.as_str() == value)
    }
}

impl fmt::Display for MacroRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The connector that serves a catalog series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MacroSource {
    /// BCB SGS time series (capture-basis `known_at`).
    BcbSgs,
    /// BCB Focus market expectations (Olinda; capture-basis `known_at`).
    BcbFocus,
    /// IBGE SIDRA aggregates (official 09:00 release basis when within the window).
    IbgeSidra,
    /// FRED/ALFRED (vintage dates; BYOK key).
    FredAlfred,
}

/// Observation frequency of a catalog series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MacroFrequency {
    Daily,
    Weekly,
    Monthly,
    Quarterly,
    Annual,
}

/// How the detail chart transforms the stored values (display only; storage keeps the
/// published values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChartTransform {
    /// The value as published.
    Level,
    /// Year-over-year change in percent of an index level.
    YoyPercent,
    /// Change against the previous observation, in the series unit.
    PeriodChange,
    /// Quarter-over-quarter change, annualized, in percent of a level.
    QoqAnnualizedPercent,
}

/// The release calendar that publishes a series: the caller-supplied mapping of
/// SPEC-0031 §4.3 (`series_links` are never invented by an adapter).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CalendarLink {
    /// An IBGE release-calendar product (`nome_produto`).
    IbgeProduct(&'static str),
    /// A FRED release id (`release/dates`). Filled by PR4 once each id is verified (PF-5).
    FredRelease(u32),
}

/// One closed-catalog series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacroSeriesSpec {
    /// Canonical series id (valid [`SeriesId`]).
    pub series_id: &'static str,
    pub region: MacroRegion,
    /// Short English label for the monitor.
    pub label: &'static str,
    /// Unit of the stored value.
    pub unit: &'static str,
    pub frequency: MacroFrequency,
    pub source: MacroSource,
    pub transform: ChartTransform,
    /// The calendar product that releases it, when one is known.
    pub calendar_link: Option<CalendarLink>,
}

impl MacroSeriesSpec {
    /// The validated series id.
    ///
    /// # Errors
    /// Never for a catalog row (a unit test pins every id); [`CoreError`] otherwise.
    pub fn id(&self) -> Result<SeriesId, CoreError> {
        SeriesId::new(self.series_id)
    }
}

/// One closed-catalog FRED economic release for `ECAL` (brief §7.6; verified against
/// `api.stlouisfed.org/fred/release` and `/fred/series/release` on 2026-12-09 per
/// SPEC-0031 PF-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FredReleaseSpec {
    /// FRED numeric `release_id`.
    pub release_id: u32,
    /// Issuing US agency (`BLS`, `BEA`, `FRB`, `Census`).
    pub authority: &'static str,
    /// Official release title.
    pub title: &'static str,
    /// Release kind (`PolicyDecision` for FOMC; `IndicatorRelease` for data releases).
    pub kind: ReleaseKind,
}

/// Closed list of FRED releases synced into `ECAL` for US (`release/dates`).
/// Verified on 2026-12-09:
/// - 10: Consumer Price Index (`CPIAUCSL`, `CPILFESL`)
/// - 50: Employment Situation (`UNRATE`, `PAYEMS`, `CES0500000003`)
/// - 53: Gross Domestic Product (`GDPC1`)
/// - 54: Personal Income and Outlays (`PCEPILFE`, `PCEPI`)
/// - 18: H.15 Selected Interest Rates (`FEDFUNDS`, `DGS10`, `DGS2`)
/// - 9: Advance Monthly Sales for Retail and Food Services (`RSAFS`)
/// - 101: FOMC Press Release
pub static FRED_CALENDAR_RELEASES: &[FredReleaseSpec] = &[
    FredReleaseSpec {
        release_id: 10,
        authority: "BLS",
        title: "Consumer Price Index",
        kind: ReleaseKind::IndicatorRelease,
    },
    FredReleaseSpec {
        release_id: 50,
        authority: "BLS",
        title: "Employment Situation",
        kind: ReleaseKind::IndicatorRelease,
    },
    FredReleaseSpec {
        release_id: 53,
        authority: "BEA",
        title: "Gross Domestic Product",
        kind: ReleaseKind::IndicatorRelease,
    },
    FredReleaseSpec {
        release_id: 54,
        authority: "BEA",
        title: "Personal Income and Outlays",
        kind: ReleaseKind::IndicatorRelease,
    },
    FredReleaseSpec {
        release_id: 18,
        authority: "FRB",
        title: "H.15 Selected Interest Rates",
        kind: ReleaseKind::IndicatorRelease,
    },
    FredReleaseSpec {
        release_id: 9,
        authority: "Census",
        title: "Advance Monthly Sales for Retail and Food Services",
        kind: ReleaseKind::IndicatorRelease,
    },
    FredReleaseSpec {
        release_id: 101,
        authority: "FRB",
        title: "FOMC Press Release",
        kind: ReleaseKind::PolicyDecision,
    },
];

/// IBGE calendar product of IPCA (SIDRA 1737/7060).
pub const IBGE_PRODUCT_IPCA: &str = "Índice Nacional de Preços ao Consumidor Amplo";
/// IBGE calendar product of quarterly GDP (SIDRA 5932).
pub const IBGE_PRODUCT_QUARTERLY_ACCOUNTS: &str = "Sistema de Contas Nacionais Trimestrais";

#[allow(clippy::too_many_arguments)]
const fn spec(
    series_id: &'static str,
    region: MacroRegion,
    label: &'static str,
    unit: &'static str,
    frequency: MacroFrequency,
    source: MacroSource,
    transform: ChartTransform,
    calendar_link: Option<CalendarLink>,
) -> MacroSeriesSpec {
    MacroSeriesSpec {
        series_id,
        region,
        label,
        unit,
        frequency,
        source,
        transform,
        calendar_link,
    }
}

use ChartTransform::{Level, PeriodChange, QoqAnnualizedPercent, YoyPercent};
use MacroFrequency::{Daily, Monthly, Quarterly};
use MacroRegion::{Br, Us};
use MacroSource::{BcbSgs, FredAlfred, IbgeSidra};

/// The closed monitor catalog (Focus expectations are in [`FOCUS_ANNUAL_INDICATORS`]).
/// SIDRA 1737 variables 63/2265 and 5932 variable 6564 verified against the SIDRA
/// metadata API on 2026-12-09; SGS codes are rows of the provider `SGS_CATALOG`.
pub static MACRO_CATALOG: &[MacroSeriesSpec] = &[
    spec(
        "ibge.sidra.1737.63",
        Br,
        "IPCA m/m",
        "% m/m",
        Monthly,
        IbgeSidra,
        Level,
        Some(CalendarLink::IbgeProduct(IBGE_PRODUCT_IPCA)),
    ),
    spec(
        "ibge.sidra.1737.2265",
        Br,
        "IPCA 12m",
        "%",
        Monthly,
        IbgeSidra,
        Level,
        Some(CalendarLink::IbgeProduct(IBGE_PRODUCT_IPCA)),
    ),
    spec(
        "ibge.sidra.5932.6564",
        Br,
        "GDP q/q (SA)",
        "% q/q",
        Quarterly,
        IbgeSidra,
        Level,
        Some(CalendarLink::IbgeProduct(IBGE_PRODUCT_QUARTERLY_ACCOUNTS)),
    ),
    spec(
        "bcb.sgs.432",
        Br,
        "Selic target",
        "% p.a.",
        Daily,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.189",
        Br,
        "IGP-M m/m",
        "% m/m",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.24364",
        Br,
        "IBC-Br (SA)",
        "index",
        Monthly,
        BcbSgs,
        YoyPercent,
        None,
    ),
    spec(
        "bcb.sgs.24369",
        Br,
        "Unemployment rate",
        "%",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.1",
        Br,
        "USD/BRL PTAX (sell)",
        "BRL/USD",
        Daily,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.22707",
        Br,
        "Trade balance",
        "USD mn",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.4513",
        Br,
        "Public sector net debt",
        "% GDP",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.4466",
        Br,
        "IPCA core (smoothed trimmed means)",
        "% m/m",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.11428",
        Br,
        "IPCA free prices",
        "% m/m",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.4449",
        Br,
        "IPCA administered prices",
        "% m/m",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.10844",
        Br,
        "IPCA services",
        "% m/m",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.7478",
        Br,
        "IPCA-15 m/m",
        "% m/m",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.188",
        Br,
        "INPC m/m",
        "% m/m",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.190",
        Br,
        "IGP-DI m/m",
        "% m/m",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.4389",
        Br,
        "CDI (annualized)",
        "% p.a.",
        Daily,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.28503",
        Br,
        "Industrial production (SA)",
        "index",
        Monthly,
        BcbSgs,
        YoyPercent,
        None,
    ),
    spec(
        "bcb.sgs.1455",
        Br,
        "Retail sales volume",
        "index",
        Monthly,
        BcbSgs,
        YoyPercent,
        None,
    ),
    spec(
        "bcb.sgs.28553",
        Br,
        "Heavy-vehicle toll traffic (ABCR, SA)",
        "index",
        Monthly,
        BcbSgs,
        YoyPercent,
        None,
    ),
    spec(
        "bcb.sgs.13621",
        Br,
        "International reserves",
        "USD mn",
        Daily,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.22701",
        Br,
        "Current account",
        "USD mn",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.23079",
        Br,
        "Current account, 12 months",
        "% GDP",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.22885",
        Br,
        "Direct investment in the country",
        "USD mn",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.13762",
        Br,
        "General government gross debt",
        "% GDP",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.5793",
        Br,
        "Primary borrowing requirement, 12 months",
        "% GDP",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.20714",
        Br,
        "Average credit rate",
        "% p.a.",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "bcb.sgs.20539",
        Br,
        "Credit portfolio balance",
        "BRL mn",
        Monthly,
        BcbSgs,
        YoyPercent,
        None,
    ),
    spec(
        "bcb.sgs.21082",
        Br,
        "Credit delinquency",
        "%",
        Monthly,
        BcbSgs,
        Level,
        None,
    ),
    spec(
        "fred.CPIAUCSL",
        Us,
        "CPI",
        "index 1982-84=100",
        Monthly,
        FredAlfred,
        YoyPercent,
        Some(CalendarLink::FredRelease(10)),
    ),
    spec(
        "fred.CPILFESL",
        Us,
        "Core CPI",
        "index 1982-84=100",
        Monthly,
        FredAlfred,
        YoyPercent,
        Some(CalendarLink::FredRelease(10)),
    ),
    spec(
        "fred.PCEPILFE",
        Us,
        "Core PCE price index",
        "index 2017=100",
        Monthly,
        FredAlfred,
        YoyPercent,
        Some(CalendarLink::FredRelease(54)),
    ),
    spec(
        "fred.UNRATE",
        Us,
        "Unemployment rate",
        "%",
        Monthly,
        FredAlfred,
        Level,
        Some(CalendarLink::FredRelease(50)),
    ),
    spec(
        "fred.PAYEMS",
        Us,
        "Nonfarm payrolls",
        "thousands",
        Monthly,
        FredAlfred,
        PeriodChange,
        Some(CalendarLink::FredRelease(50)),
    ),
    spec(
        "fred.GDPC1",
        Us,
        "Real GDP",
        "bn chained 2017 USD",
        Quarterly,
        FredAlfred,
        QoqAnnualizedPercent,
        Some(CalendarLink::FredRelease(53)),
    ),
    spec(
        "fred.FEDFUNDS",
        Us,
        "Fed funds effective rate",
        "%",
        Monthly,
        FredAlfred,
        Level,
        Some(CalendarLink::FredRelease(18)),
    ),
    spec(
        "fred.DGS10",
        Us,
        "10-year Treasury yield",
        "%",
        Daily,
        FredAlfred,
        Level,
        Some(CalendarLink::FredRelease(18)),
    ),
    spec(
        "fred.RSAFS",
        Us,
        "Retail and food services sales",
        "USD mn",
        Monthly,
        FredAlfred,
        YoyPercent,
        Some(CalendarLink::FredRelease(9)),
    ),
    spec(
        "fred.PCEPI",
        Us,
        "PCE price index",
        "index 2017=100",
        Monthly,
        FredAlfred,
        YoyPercent,
        Some(CalendarLink::FredRelease(54)),
    ),
    spec(
        "fred.CES0500000003",
        Us,
        "Average hourly earnings",
        "USD",
        Monthly,
        FredAlfred,
        YoyPercent,
        Some(CalendarLink::FredRelease(50)),
    ),
    spec(
        "fred.DGS2",
        Us,
        "2-year Treasury yield",
        "%",
        Daily,
        FredAlfred,
        Level,
        Some(CalendarLink::FredRelease(18)),
    ),
];

/// The catalog rows of `region`, in catalog order.
pub fn catalog_for(region: MacroRegion) -> impl Iterator<Item = &'static MacroSeriesSpec> {
    MACRO_CATALOG.iter().filter(move |row| row.region == region)
}

/// The catalog row of `series_id`, if any.
#[must_use]
pub fn catalog_entry(series_id: &str) -> Option<&'static MacroSeriesSpec> {
    MACRO_CATALOG.iter().find(|row| row.series_id == series_id)
}

/// One Focus annual indicator: its ASCII id token and the BCB Olinda `Indicador` name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusIndicator {
    /// `[A-Za-z0-9_]` token used in the series id (`PIB_Total`).
    pub token: &'static str,
    /// The Olinda `Indicador` value (`PIB Total`).
    pub olinda_name: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
}

/// The `ECO BR` Expectations matrix rows (Focus annual medians).
pub static FOCUS_ANNUAL_INDICATORS: [FocusIndicator; 5] = [
    FocusIndicator {
        token: "IPCA",
        olinda_name: "IPCA",
        label: "IPCA",
        unit: "%",
    },
    FocusIndicator {
        token: "PIB_Total",
        olinda_name: "PIB Total",
        label: "GDP",
        unit: "%",
    },
    FocusIndicator {
        token: "Cambio",
        olinda_name: "Câmbio",
        label: "USD/BRL",
        unit: "BRL/USD",
    },
    FocusIndicator {
        token: "Selic",
        olinda_name: "Selic",
        label: "Selic",
        unit: "% p.a.",
    },
    FocusIndicator {
        token: "IGP_M",
        olinda_name: "IGP-M",
        label: "IGP-M",
        unit: "%",
    },
];

/// Prefix of the reference-pinned Focus annual ids.
pub const FOCUS_ANNUAL_PREFIX: &str = "bcb.focus.anuais.";

/// Reference years shown per indicator: `Y`, `Y+1`, `Y+2`.
pub const FOCUS_REFERENCE_YEARS: i16 = 3;

/// `bcb.focus.anuais.<token>.<YYYY>` for a [`FOCUS_ANNUAL_INDICATORS`] token.
///
/// # Errors
/// [`CoreError::InvalidIdentifier`] for an unknown token or a year outside `1900..=9999`.
pub fn focus_annual_series_id(token: &str, reference_year: i16) -> Result<SeriesId, CoreError> {
    if !FOCUS_ANNUAL_INDICATORS
        .iter()
        .any(|indicator| indicator.token == token)
    {
        return Err(CoreError::identifier(
            "FocusIndicator",
            "not in the closed catalog",
        ));
    }
    if !(1900..=9999).contains(&reference_year) {
        return Err(CoreError::identifier(
            "FocusIndicator",
            "reference year out of range",
        ));
    }
    SeriesId::new(format!("{FOCUS_ANNUAL_PREFIX}{token}.{reference_year}"))
}

/// Every Focus annual id for reference years `base_year..base_year + 3`, indicator-major.
///
/// # Errors
/// As [`focus_annual_series_id`].
pub fn focus_annual_series(base_year: i16) -> Result<Vec<SeriesId>, CoreError> {
    let mut ids = Vec::with_capacity(FOCUS_ANNUAL_INDICATORS.len() * 3);
    for indicator in &FOCUS_ANNUAL_INDICATORS {
        for offset in 0..FOCUS_REFERENCE_YEARS {
            let year = base_year
                .checked_add(offset)
                .ok_or_else(|| CoreError::identifier("FocusIndicator", "year overflow"))?;
            ids.push(focus_annual_series_id(indicator.token, year)?);
        }
    }
    Ok(ids)
}

fn utc_ns() -> DataType {
    DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()))
}

/// Arrow contract of `query_macro_monitor_arrow`: per series, its last two observation
/// dates knowable at `as_of` (`rank` 1 = latest, 2 = prior), each with the PIT-latest
/// vintage (`known_at`, `vintage_id`, `value`, `is_preliminary`), the first vintage of
/// that date (`first_known_at`, `first_vintage_id`: the "Released" column) and the
/// SPEC-0031 §4.5 revision count (`revisions`).
#[must_use]
pub fn macro_monitor_arrow_schema() -> Schema {
    Schema::new(vec![
        Field::new("series_id", DataType::Utf8, false),
        Field::new("rank", DataType::Int32, false),
        Field::new("observation_date", DataType::Date32, false),
        Field::new("value", DataType::Float64, false),
        Field::new("is_preliminary", DataType::Boolean, false),
        Field::new("known_at", utc_ns(), false),
        Field::new("vintage_id", DataType::Utf8, false),
        Field::new("first_known_at", utc_ns(), false),
        Field::new("first_vintage_id", DataType::Utf8, false),
        Field::new("revisions", DataType::Int32, false),
    ])
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn catalog_ids_are_valid_unique_and_closed() {
        let mut seen = HashSet::new();
        for row in MACRO_CATALOG {
            assert!(row.id().is_ok(), "{}", row.series_id);
            assert!(seen.insert(row.series_id), "{}", row.series_id);
            let prefix_ok = match row.source {
                MacroSource::BcbSgs => row.series_id.starts_with("bcb.sgs."),
                MacroSource::IbgeSidra => row.series_id.starts_with("ibge.sidra."),
                MacroSource::FredAlfred => row.series_id.starts_with("fred."),
                MacroSource::BcbFocus => row.series_id.starts_with(FOCUS_ANNUAL_PREFIX),
            };
            assert!(prefix_ok, "{}", row.series_id);
            assert_eq!(
                row.region == MacroRegion::Us,
                row.source == MacroSource::FredAlfred
            );
        }
        assert_eq!(catalog_for(MacroRegion::Br).count(), 30);
        assert_eq!(catalog_for(MacroRegion::Us).count(), 12);
        assert_eq!(FRED_CALENDAR_RELEASES.len(), 7);
        let mut release_ids = HashSet::new();
        for rel in FRED_CALENDAR_RELEASES {
            assert!(release_ids.insert(rel.release_id), "{}", rel.release_id);
            assert!(!rel.authority.is_empty() && rel.authority.len() <= 32);
            assert!(!rel.title.is_empty() && rel.title.len() <= 256);
            assert_eq!(rel.title.trim(), rel.title);
        }
        for row in catalog_for(MacroRegion::Us) {
            let Some(CalendarLink::FredRelease(id)) = row.calendar_link else {
                panic!(
                    "US row {} must carry a verified FRED release link",
                    row.series_id
                );
            };
            assert!(
                release_ids.contains(&id),
                "US row {} links unknown release {id}",
                row.series_id
            );
        }
        assert_eq!(
            catalog_entry("bcb.sgs.432").map(|r| r.label),
            Some("Selic target")
        );
        assert!(catalog_entry("bcb.sgs.433").is_none());
    }

    #[test]
    fn regions_round_trip_exactly() {
        for region in MacroRegion::ALL {
            assert_eq!(MacroRegion::from_wire(region.as_str()), Some(region));
            assert_eq!(region.to_string(), region.as_str());
        }
        for bad in ["br", "Us", "", "BRA", " BR"] {
            assert_eq!(MacroRegion::from_wire(bad), None, "{bad:?}");
        }
        assert_eq!(MacroRegion::Br.arrow_literal(), "br");
    }

    #[test]
    fn focus_ids_are_reference_pinned() {
        let ids = focus_annual_series(2026).unwrap();
        assert_eq!(ids.len(), 15);
        assert_eq!(ids[0].as_str(), "bcb.focus.anuais.IPCA.2026");
        assert_eq!(ids[5].as_str(), "bcb.focus.anuais.PIB_Total.2028");
        for indicator in &FOCUS_ANNUAL_INDICATORS {
            assert!(indicator
                .token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_'));
        }
        assert!(focus_annual_series_id("PIB Total", 2026).is_err());
        assert!(focus_annual_series_id("IPCA", 1899).is_err());
    }

    #[test]
    fn monitor_schema_is_pinned() {
        let names: Vec<_> = macro_monitor_arrow_schema()
            .fields()
            .iter()
            .map(|f| f.name().clone())
            .collect();
        assert_eq!(
            names,
            [
                "series_id",
                "rank",
                "observation_date",
                "value",
                "is_preliminary",
                "known_at",
                "vintage_id",
                "first_known_at",
                "first_vintage_id",
                "revisions"
            ]
        );
    }
}
