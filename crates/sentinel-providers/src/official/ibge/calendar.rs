//! IBGE release calendar (`/api/v3/calendario/`, SPEC-0028 §4.5.3).
//!
//! `data_divulgacao` (`"DD/MM/YYYY HH:MM:SS"`) is **UTC**: a 09:00 BRT release prints
//! `12:00:00`. It is never reinterpreted as São Paulo wall time. A time that, viewed in
//! `America/Sao_Paulo`, falls on another date than the printed one or before 09:00 local
//! is a placeholder or a server-clock error (D3): the printed date is then date-only and
//! `released_at` is the start of the next São Paulo day.
//!
//! X-31-01 subset (vertical slice 3): every [`IbgeRelease`] also keeps the
//! `printed_date` and whether its printed time is trusted (`time_trusted`), so a schedule
//! view shows an untrusted row as date-only instead of at the conservative D3 instant, and
//! the reference-period end (`ref_end`) when the source states one.

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use serde::Deserialize;

use crate::error::ProviderError;
use crate::official::common::{date_known_at, sao_paulo};

const PROVIDER: &str = "ibge";

/// Release-calendar endpoint.
pub const CALENDAR_URL: &str = "https://servicodados.ibge.gov.br/api/v3/calendario/";
/// Rows per page (`qtd`).
pub const CALENDAR_PAGE_SIZE: u32 = 500;
/// Page cap: an 11th page is never requested.
pub const CALENDAR_MAX_PAGES: u32 = 10;

/// Earliest trusted local release time (IBGE releases at 09:00 Brasília or later).
const FIRST_RELEASE_HOUR: i8 = 9;

/// `(agregado, nome_produto)`: the calendar product that releases each aggregate. An
/// aggregate without a row has no official release instant (basis `Fetch`).
pub const IBGE_RELEASE_PRODUCTS: &[(u32, &str)] = &[
    (1737, "Índice Nacional de Preços ao Consumidor Amplo"),
    (7060, "Índice Nacional de Preços ao Consumidor Amplo"),
    (7062, "Índice Nacional de Preços ao Consumidor Amplo 15"),
    (7063, "Índice Nacional de Preços ao Consumidor"),
    (5932, "Sistema de Contas Nacionais Trimestrais"),
    (1620, "Sistema de Contas Nacionais Trimestrais"),
    (1621, "Sistema de Contas Nacionais Trimestrais"),
];

/// One calendar release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IbgeRelease {
    /// `nome_produto`.
    pub product: String,
    /// `(ano_referencia_inicio, mes_referencia_inicio)`.
    pub ref_start: (i16, Option<i8>),
    /// `(ano_referencia_fim, mes_referencia_fim)`, when the source states it (a zero
    /// year means absent).
    pub ref_end: Option<(i16, Option<i8>)>,
    /// Official release instant (`known_at` with basis `Official`). For an untrusted
    /// time this is the conservative start of the next São Paulo day.
    pub released_at: Timestamp,
    /// The civil date printed in `data_divulgacao`.
    pub printed_date: Date,
    /// `false` when the printed time is a placeholder (another São Paulo date or before
    /// 09:00 local): the row is then date-only for scheduling.
    pub time_trusted: bool,
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    data_divulgacao: String,
    nome_produto: Option<String>,
    ano_referencia_inicio: Option<i64>,
    mes_referencia_inicio: Option<i64>,
    ano_referencia_fim: Option<i64>,
    mes_referencia_fim: Option<i64>,
}

/// One parsed `data_divulgacao`: the printed civil date, the release instant (D3) and
/// whether the printed time is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Divulgacao {
    /// The printed civil date.
    pub printed_date: Date,
    /// The release instant: the printed UTC instant when trusted, else the start of the
    /// next São Paulo day.
    pub released_at: Timestamp,
    /// Whether the printed time is the release time.
    pub time_trusted: bool,
}

/// `data_divulgacao` → release instant, applying the untrusted-time rule.
pub fn parse_divulgacao(s: &str) -> Result<Timestamp, ProviderError> {
    parse_divulgacao_full(s).map(|d| d.released_at)
}

/// `data_divulgacao` → [`Divulgacao`] (printed date, instant and trust).
pub fn parse_divulgacao_full(s: &str) -> Result<Divulgacao, ProviderError> {
    let bad = || ProviderError::parse(PROVIDER, format!("bad data_divulgacao `{s}`"));
    let (day, time) = s.trim().split_once(' ').ok_or_else(bad)?;
    let mut dmy = day.split('/');
    let mut field = || dmy.next().and_then(|p| p.parse::<i16>().ok());
    let (d, m, y) = (field(), field(), field());
    let (Some(d), Some(m), Some(y)) = (d, m, y) else {
        return Err(bad());
    };
    let printed = Date::new(
        y,
        i8::try_from(m).map_err(|_| bad())?,
        i8::try_from(d).map_err(|_| bad())?,
    )
    .map_err(|_| bad())?;
    let time: Time = time.parse().map_err(|_| bad())?;
    let instant = TimeZone::UTC
        .to_timestamp(DateTime::from_parts(printed, time))
        .map_err(|_| bad())?;
    let tz = sao_paulo()?;
    let local = tz.to_datetime(instant);
    if local.date() != printed || local.hour() < FIRST_RELEASE_HOUR {
        return Ok(Divulgacao {
            printed_date: printed,
            released_at: date_known_at(printed, tz)?,
            time_trusted: false,
        });
    }
    Ok(Divulgacao {
        printed_date: printed,
        released_at: instant,
        time_trusted: true,
    })
}

fn reference_month(month: Option<i64>) -> Result<Option<i8>, ProviderError> {
    match month {
        None | Some(0) => Ok(None),
        Some(m @ 1..=12) => Ok(Some(m as i8)),
        Some(m) => Err(ProviderError::parse(
            PROVIDER,
            format!("bad reference month {m}"),
        )),
    }
}

/// Parses one calendar page. Returns the releases and the page's raw item count (a page
/// with items but no usable release is not the end of the calendar).
pub fn parse_calendar_page(body: &[u8]) -> Result<(Vec<IbgeRelease>, usize), ProviderError> {
    let page: Page = sonic_rs::from_slice(body)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("calendario json: {e}")))?;
    let items = page.items.len();
    let mut out = Vec::with_capacity(items);
    for item in page.items {
        let (Some(product), Some(year)) = (item.nome_produto, item.ano_referencia_inicio) else {
            continue;
        };
        let year = i16::try_from(year)
            .map_err(|_| ProviderError::parse(PROVIDER, format!("bad reference year {year}")))?;
        let month = reference_month(item.mes_referencia_inicio)?;
        let ref_end = match item.ano_referencia_fim {
            None | Some(0) => None,
            Some(end) => Some((
                i16::try_from(end).map_err(|_| {
                    ProviderError::parse(PROVIDER, format!("bad reference year {end}"))
                })?,
                reference_month(item.mes_referencia_fim)?,
            )),
        };
        let when = parse_divulgacao_full(&item.data_divulgacao)?;
        out.push(IbgeRelease {
            product,
            ref_start: (year, month),
            ref_end,
            released_at: when.released_at,
            printed_date: when.printed_date,
            time_trusted: when.time_trusted,
        });
    }
    Ok((out, items))
}

/// The earliest official release instant of `agregado`'s period starting at
/// `observation_date` (first day of the reference month / quarter), if the calendar has it.
#[must_use]
pub fn release_known_at(
    releases: &[IbgeRelease],
    agregado: u32,
    observation_date: Date,
) -> Option<Timestamp> {
    let product = IBGE_RELEASE_PRODUCTS
        .iter()
        .find(|(a, _)| *a == agregado)
        .map(|(_, p)| *p)?;
    let key = (observation_date.year(), Some(observation_date.month()));
    releases
        .iter()
        .filter(|r| r.product == product && r.ref_start == key)
        .map(|r| r.released_at)
        .min()
}
