//! BCB Olinda OData services: PTAX, Focus and Selic auctions (SPEC-0028 §4.5.2).
//!
//! Olinda parameter dates are `'MM-DD-YYYY'` with single quotes; the Selic auction service
//! takes `'YYYY-MM-DD'`.

use jiff::civil::{Date, DateTime};
use jiff::Timestamp;
use serde::Deserialize;

use crate::error::ProviderError;
use crate::official::common::sao_paulo;

const PROVIDER: &str = "bcb";

/// Olinda service root.
pub const OLINDA_BASE_URL: &str = "https://olinda.bcb.gov.br/olinda/servico";

/// `'MM-DD-YYYY'` (Olinda parameter date, quoted).
#[must_use]
pub fn olinda_date(d: Date) -> String {
    format!("'{:02}-{:02}-{:04}'", d.month(), d.day(), d.year())
}

// ------------------------------------------------------------------------------ PTAX

/// A currency with a PTAX fixing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Currency {
    /// Australian dollar.
    Aud,
    /// Canadian dollar.
    Cad,
    /// Swiss franc.
    Chf,
    /// Danish krone.
    Dkk,
    /// Euro.
    Eur,
    /// Pound sterling.
    Gbp,
    /// Japanese yen.
    Jpy,
    /// Norwegian krone.
    Nok,
    /// Swedish krona.
    Sek,
    /// US dollar.
    Usd,
}

impl Currency {
    /// The 10 currencies with a PTAX fixing.
    pub const ALL: [Self; 10] = [
        Self::Aud,
        Self::Cad,
        Self::Chf,
        Self::Dkk,
        Self::Eur,
        Self::Gbp,
        Self::Jpy,
        Self::Nok,
        Self::Sek,
        Self::Usd,
    ];

    /// ISO 4217 code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Aud => "AUD",
            Self::Cad => "CAD",
            Self::Chf => "CHF",
            Self::Dkk => "DKK",
            Self::Eur => "EUR",
            Self::Gbp => "GBP",
            Self::Jpy => "JPY",
            Self::Nok => "NOK",
            Self::Sek => "SEK",
            Self::Usd => "USD",
        }
    }

    /// Parses an ISO code.
    pub fn parse(code: &str) -> Result<Self, ProviderError> {
        Self::ALL
            .into_iter()
            .find(|c| c.code() == code)
            .ok_or_else(|| ProviderError::Unsupported(format!("no PTAX fixing for `{code}`")))
    }
}

/// PTAX bulletin kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PtaxBulletin {
    /// `Abertura`.
    Open,
    /// `Intermediário`.
    Mid,
    /// `Fechamento` (the PTAX fixing).
    Close,
}

impl PtaxBulletin {
    /// Maps `tipoBoletim`; anything else is a `Parse` error.
    pub fn parse(s: &str) -> Result<Self, ProviderError> {
        match s {
            "Abertura" => Ok(Self::Open),
            "Intermediário" => Ok(Self::Mid),
            "Fechamento" => Ok(Self::Close),
            other => Err(ProviderError::parse(
                PROVIDER,
                format!("unknown PTAX tipoBoletim `{other}`"),
            )),
        }
    }
}

/// One PTAX bulletin quote.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PtaxQuote {
    /// Currency.
    pub currency: Currency,
    /// Bulletin kind.
    pub bulletin: PtaxBulletin,
    /// Bulletin instant (`known_at` with basis `Official`).
    pub quoted_at: Timestamp,
    /// BRL per unit, bid (`cotacaoCompra`).
    pub bid: f64,
    /// BRL per unit, ask (`cotacaoVenda`).
    pub ask: f64,
    /// Parity against USD, bid (`paridadeCompra`).
    pub parity_bid: f64,
    /// Parity against USD, ask (`paridadeVenda`).
    pub parity_ask: f64,
}

#[derive(Deserialize)]
struct PtaxEnvelope {
    value: Vec<PtaxRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtaxRow {
    paridade_compra: f64,
    paridade_venda: f64,
    cotacao_compra: f64,
    cotacao_venda: f64,
    data_hora_cotacao: String,
    tipo_boletim: String,
}

/// `dataHoraCotacao` (`"2026-10-27 13:05:26.521898"`, Brasília wall time) → UTC.
pub fn ptax_instant(s: &str) -> Result<Timestamp, ProviderError> {
    let dt: DateTime = s
        .trim()
        .replacen(' ', "T", 1)
        .parse()
        .map_err(|_| ProviderError::parse(PROVIDER, format!("bad dataHoraCotacao `{s}`")))?;
    sao_paulo()?
        .to_ambiguous_timestamp(dt)
        .later()
        .map_err(|e| ProviderError::parse(PROVIDER, e.to_string()))
}

/// Parses a `CotacaoMoedaPeriodo` answer (`{"value": [...]}`) for `currency`.
pub fn parse_ptax(currency: Currency, body: &[u8]) -> Result<Vec<PtaxQuote>, ProviderError> {
    let env: PtaxEnvelope = sonic_rs::from_slice(body)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("PTAX json: {e}")))?;
    let mut out = Vec::with_capacity(env.value.len());
    for row in env.value {
        let quote = PtaxQuote {
            currency,
            bulletin: PtaxBulletin::parse(&row.tipo_boletim)?,
            quoted_at: ptax_instant(&row.data_hora_cotacao)?,
            bid: row.cotacao_compra,
            ask: row.cotacao_venda,
            parity_bid: row.paridade_compra,
            parity_ask: row.paridade_venda,
        };
        if ![quote.bid, quote.ask, quote.parity_bid, quote.parity_ask]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(ProviderError::parse(PROVIDER, "non-finite PTAX value"));
        }
        out.push(quote);
    }
    out.sort_by_key(|q| q.quoted_at);
    Ok(out)
}

/// PTAX request URL (`CotacaoMoedaPeriodo`), optionally closing bulletins only.
#[must_use]
pub fn ptax_url(
    base: &str,
    currency: Currency,
    start: Date,
    end: Date,
    closing_only: bool,
) -> String {
    let mut url = format!(
        "{base}/PTAX/versao/v1/odata/CotacaoMoedaPeriodo(moeda=@moeda,dataInicial=@dataInicial,dataFinalCotacao=@dataFinalCotacao)?@moeda='{}'&@dataInicial={}&@dataFinalCotacao={}&$format=json",
        currency.code(),
        olinda_date(start),
        olinda_date(end)
    );
    if closing_only {
        url.push_str("&$filter=tipoBoletim%20eq%20'Fechamento'");
    }
    url
}

// ------------------------------------------------------------------------------ Focus

/// Focus market-expectations entity.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FocusEntity {
    /// `ExpectativaMercadoMensais` (monthly reference periods).
    Monthly,
    /// `ExpectativasMercadoAnuais` (calendar-year reference periods).
    Annual,
    /// `ExpectativasMercadoSelic`, one Copom meeting (`R<n>/<year>`).
    Selic {
        /// Meeting label, for example `R1/2027`.
        meeting: String,
    },
}

impl FocusEntity {
    /// OData entity set name.
    #[must_use]
    pub const fn entity_set(&self) -> &'static str {
        match self {
            Self::Monthly => "ExpectativaMercadoMensais",
            Self::Annual => "ExpectativasMercadoAnuais",
            Self::Selic { .. } => "ExpectativasMercadoSelic",
        }
    }
}

/// A parsed Focus series id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FocusSeries {
    /// Entity.
    pub entity: FocusEntity,
    /// Olinda `Indicador` as sent in the filter (always `Selic` for the Selic entity;
    /// `PIB Total` for the id token `PIB_Total`, see [`focus_indicator_name`]).
    pub indicator: String,
    /// The `[A-Za-z0-9_]` token of the series id (equal to `indicator` except for the
    /// aliased annual indicators). Used in `vintage_id`s.
    pub token: String,
    /// Reference-pinned annual ids (`anuais.<IND>.<YYYY>`): the `DataReferencia` year.
    /// The observation date of such a series is the **survey date** (`Data`), so each
    /// weekly median is its own observation (Rule D3, brief §3 problem 1).
    pub reference_year: Option<i16>,
    /// `baseCalculo`: 0 = answers of the last 30 days, 1 = of the last 5 business days.
    pub base_calculo: u8,
}

fn valid_indicator(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The Olinda `Indicador` of an annual-expectations id token (`PIB_Total` →
/// `PIB Total`, `Cambio` → `Câmbio`, `IGP_M` → `IGP-M`; `IPCA` and `Selic` map to
/// themselves). The map is core's closed [`FOCUS_ANNUAL_INDICATORS`]: a token outside it
/// is `None` and never guessed.
///
/// [`FOCUS_ANNUAL_INDICATORS`]: sentinel_core::macro_catalog::FOCUS_ANNUAL_INDICATORS
#[must_use]
pub fn focus_indicator_name(token: &str) -> Option<&'static str> {
    sentinel_core::macro_catalog::FOCUS_ANNUAL_INDICATORS
        .iter()
        .find(|i| i.token == token)
        .map(|i| i.olinda_name)
}

/// The inverse of [`focus_indicator_name`]: the id token of an Olinda `Indicador`.
#[must_use]
pub fn focus_indicator_token(olinda_name: &str) -> Option<&'static str> {
    sentinel_core::macro_catalog::FOCUS_ANNUAL_INDICATORS
        .iter()
        .find(|i| i.olinda_name == olinda_name)
        .map(|i| i.token)
}

/// Percent-encodes an OData query value: every byte outside `[A-Za-z0-9-._~',:$]` as
/// `%XX` (so a space is `%20`, never `+`: Olinda answers HTTP 400 to a `+`).
fn odata_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~',:$".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `url?k1=v1&k2=v2…` with [`odata_encode`]d values (Olinda rejects the `+` that a
/// form-encoded query uses for a space).
#[must_use]
pub fn odata_url(url: &str, params: &[(&str, &str)]) -> String {
    let query: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{k}={}", odata_encode(v)))
        .collect();
    format!("{url}?{}", query.join("&"))
}

impl FocusSeries {
    /// Parses the part of a series id after `bcb.focus.`:
    ///
    /// - `<IND>` → monthly entity (the pre-existing ids keep their meaning);
    /// - `anuais.<IND>` → annual entity;
    /// - `anuais.<TOKEN>.<YYYY>` → annual entity pinned to reference year `YYYY`, where
    ///   `TOKEN` must be in the closed alias map ([`focus_indicator_name`]);
    /// - `selic.<YYYY>r<N>` → Selic entity, meeting `R<N>/<YYYY>`;
    ///
    /// each optionally suffixed `:b1` to select `baseCalculo eq 1`.
    pub fn parse(rest: &str) -> Result<Self, ProviderError> {
        let bad = || ProviderError::Unsupported(format!("unknown Focus series `bcb.focus.{rest}`"));
        let (body, base_calculo) = match rest.strip_suffix(":b1") {
            Some(b) => (b, 1),
            None => (rest, 0),
        };
        if let Some((token, year)) = body
            .strip_prefix("anuais.")
            .and_then(|pinned| pinned.split_once('.'))
        {
            let year: i16 = year
                .parse()
                .ok()
                .filter(|y| (1900..=9999).contains(y) && year.len() == 4)
                .ok_or_else(bad)?;
            if !valid_indicator(token) {
                return Err(bad());
            }
            let name = focus_indicator_name(token).ok_or_else(bad)?;
            return Ok(Self {
                entity: FocusEntity::Annual,
                indicator: name.to_owned(),
                token: token.to_owned(),
                reference_year: Some(year),
                base_calculo,
            });
        }
        let (entity, indicator) = if let Some(ind) = body.strip_prefix("anuais.") {
            (FocusEntity::Annual, ind.to_owned())
        } else if let Some(m) = body.strip_prefix("selic.") {
            let (year, n) = m.split_once('r').ok_or_else(bad)?;
            let year: u16 = year.parse().map_err(|_| bad())?;
            let n: u8 = n.parse().map_err(|_| bad())?;
            if !(1..=8).contains(&n) {
                return Err(bad());
            }
            (
                FocusEntity::Selic {
                    meeting: format!("R{n}/{year}"),
                },
                "Selic".to_owned(),
            )
        } else {
            (FocusEntity::Monthly, body.to_owned())
        };
        if !valid_indicator(&indicator) {
            return Err(bad());
        }
        Ok(Self {
            entity,
            token: indicator.clone(),
            indicator,
            reference_year: None,
            base_calculo,
        })
    }

    /// The OData `$filter` of a survey-date window.
    #[must_use]
    pub fn filter(&self, start: Date, end: Date) -> String {
        let mut f = format!(
            "Indicador eq '{}' and baseCalculo eq {}",
            self.indicator, self.base_calculo
        );
        if let FocusEntity::Selic { meeting } = &self.entity {
            f.push_str(&format!(" and Reuniao eq '{meeting}'"));
        }
        if let Some(year) = self.reference_year {
            f.push_str(&format!(" and DataReferencia eq '{year}'"));
        }
        f.push_str(&format!(" and Data ge '{start}' and Data le '{end}'"));
        f
    }

    /// The OData `$select`.
    #[must_use]
    pub const fn select(&self) -> &'static str {
        match self.entity {
            FocusEntity::Selic { .. } => "Indicador,Data,Reuniao,Mediana,baseCalculo",
            _ => "Indicador,Data,DataReferencia,Mediana,baseCalculo",
        }
    }

    /// Entity URL under the Olinda root.
    #[must_use]
    pub fn url(&self, olinda_base: &str) -> String {
        format!(
            "{olinda_base}/Expectativas/versao/v1/odata/{}",
            self.entity.entity_set()
        )
    }

    /// The full request URL of a survey-date window on `entity_url` (`$filter`,
    /// `$format`, `$select`; values `%20`-encoded, see [`odata_url`]).
    #[must_use]
    pub fn request_url(&self, entity_url: &str, start: Date, end: Date) -> String {
        odata_url(
            entity_url,
            &[
                ("$filter", &self.filter(start, end)),
                ("$format", "json"),
                ("$select", self.select()),
            ],
        )
    }

    /// The vintage tag of this series (`IPCA`, `anuais-IPCA`, `anuais-PIB_Total-2027`,
    /// `selic-R1-2027`, each with `-b1` for `baseCalculo` 1).
    #[must_use]
    pub fn vintage_tag(&self) -> String {
        let tag = match (&self.entity, self.reference_year) {
            (FocusEntity::Monthly, _) => self.token.clone(),
            (FocusEntity::Annual, None) => format!("anuais-{}", self.token),
            (FocusEntity::Annual, Some(year)) => format!("anuais-{}-{year}", self.token),
            (FocusEntity::Selic { meeting }, _) => format!("selic-{}", meeting.replace('/', "-")),
        };
        if self.base_calculo == 1 {
            format!("{tag}-b1")
        } else {
            tag
        }
    }
}

/// Checks a response row's `baseCalculo` against the request: a differing value is a
/// `Parse` error. A row without the field (older `$select`) is accepted, because the
/// request filter already constrains it server-side.
pub fn check_base_calculo(requested: u8, got: Option<i64>) -> Result<(), ProviderError> {
    match got {
        Some(b) if b != i64::from(requested) => Err(ProviderError::parse(
            PROVIDER,
            format!("Focus baseCalculo {b} differs from the requested {requested}"),
        )),
        _ => Ok(()),
    }
}

// ------------------------------------------------------------------------------ Selic auctions

/// The 8 path aliases of `leiloesTitulosPublicos`, all required (HTTP 400 otherwise).
pub const SELIC_AUCTION_ALIASES: [&str; 8] = [
    "dataMovimentoInicio",
    "dataMovimentoFim",
    "dataLiquidacao",
    "codigoTitulo",
    "dataVencimento",
    "edital",
    "tipoPublico",
    "tipoOferta",
];

/// Selic auction URL: every alias in the path; the movement window bound as
/// `'YYYY-MM-DD'`, the unused aliases bound to empty values.
#[must_use]
pub fn selic_auction_url(olinda_base: &str, start: Date, end: Date) -> String {
    let path: Vec<String> = SELIC_AUCTION_ALIASES
        .iter()
        .map(|a| format!("{a}=@{a}"))
        .collect();
    let binds: Vec<String> = SELIC_AUCTION_ALIASES
        .iter()
        .map(|a| match *a {
            "dataMovimentoInicio" => format!("@{a}='{start}'"),
            "dataMovimentoFim" => format!("@{a}='{end}'"),
            _ => format!("@{a}=''"),
        })
        .collect();
    format!(
        "{olinda_base}/leiloes_selic/versao/v1/odata/leiloesTitulosPublicos({})?{}&$format=json",
        path.join(","),
        binds.join("&")
    )
}

/// Federal public bond by Selic code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PublicBond {
    /// LTN (100000).
    Ltn,
    /// NTN-F (950199).
    NtnF,
    /// NTN-B (760199).
    NtnB,
    /// LFT (210100).
    Lft,
    /// Any other Selic code.
    Other(u32),
}

impl PublicBond {
    /// Maps a Selic `codigoTitulo`.
    #[must_use]
    pub const fn from_code(code: u32) -> Self {
        match code {
            100_000 => Self::Ltn,
            950_199 => Self::NtnF,
            760_199 => Self::NtnB,
            210_100 => Self::Lft,
            other => Self::Other(other),
        }
    }
}

/// Auction side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OfferKind {
    /// `Venda`: the Treasury sells.
    Sale,
    /// `Compra`: buyback.
    Buyback,
    /// `Troca`: exchange.
    Exchange,
}

impl OfferKind {
    /// Maps `tipoOferta`; anything else is a `Parse` error.
    pub fn parse(s: &str) -> Result<Self, ProviderError> {
        match s {
            "Venda" => Ok(Self::Sale),
            "Compra" => Ok(Self::Buyback),
            "Troca" => Ok(Self::Exchange),
            other => Err(ProviderError::parse(
                PROVIDER,
                format!("unknown tipoOferta `{other}`"),
            )),
        }
    }
}

/// One (auction, maturity) row. Provider-local; not D3 macro data.
#[derive(Debug, Clone, PartialEq)]
pub struct SelicAuctionRow {
    /// `dataMovimento`.
    pub movement_date: Date,
    /// `dataLiquidacao`.
    pub settlement_date: Date,
    /// `codigoTitulo`.
    pub title: PublicBond,
    /// `dataVencimento`.
    pub maturity: Date,
    /// `edital`.
    pub edital: String,
    /// `tipoOferta`.
    pub offer: OfferKind,
    /// `quantidadeOfertada`.
    pub offered: f64,
    /// `quantidadeAceita`.
    pub accepted: f64,
    /// `taxaMedia`; `None` when nothing was accepted.
    pub avg_rate: Option<f64>,
    /// `cotacaoMedia` (PU); `None` when nothing was accepted.
    pub avg_pu: Option<f64>,
    /// `accepted / offered`; `None` when nothing was offered.
    pub accept_ratio: Option<f64>,
}

#[derive(Deserialize)]
struct AuctionEnvelope {
    value: Vec<AuctionRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuctionRow {
    data_movimento: String,
    data_liquidacao: String,
    codigo_titulo: sonic_rs::Value,
    data_vencimento: String,
    edital: sonic_rs::Value,
    tipo_oferta: String,
    quantidade_ofertada: Option<f64>,
    quantidade_aceita: Option<f64>,
    taxa_media: Option<f64>,
    cotacao_media: Option<f64>,
}

fn iso_prefix(s: &str) -> Result<Date, ProviderError> {
    s.get(..10)
        .and_then(|d| d.parse().ok())
        .ok_or_else(|| ProviderError::parse(PROVIDER, format!("bad auction date `{s}`")))
}

fn value_text(v: &sonic_rs::Value) -> String {
    use sonic_rs::JsonValueTrait;
    match v.as_str() {
        Some(s) => s.to_owned(),
        None => v.to_string(),
    }
}

/// Parses a `leiloesTitulosPublicos` answer.
pub fn parse_selic_auctions(body: &[u8]) -> Result<Vec<SelicAuctionRow>, ProviderError> {
    let env: AuctionEnvelope = sonic_rs::from_slice(body)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("auction json: {e}")))?;
    let mut out = Vec::with_capacity(env.value.len());
    for row in env.value {
        let code_text = value_text(&row.codigo_titulo);
        let code: u32 = code_text.trim().parse().map_err(|_| {
            ProviderError::parse(PROVIDER, format!("bad codigoTitulo `{code_text}`"))
        })?;
        let offered = row.quantidade_ofertada.unwrap_or(0.0);
        let accepted = row.quantidade_aceita.unwrap_or(0.0);
        let awarded = |v: Option<f64>| v.filter(|x| accepted != 0.0 && x.is_finite());
        out.push(SelicAuctionRow {
            movement_date: iso_prefix(&row.data_movimento)?,
            settlement_date: iso_prefix(&row.data_liquidacao)?,
            title: PublicBond::from_code(code),
            maturity: iso_prefix(&row.data_vencimento)?,
            edital: value_text(&row.edital),
            offer: OfferKind::parse(&row.tipo_oferta)?,
            offered,
            accepted,
            avg_rate: awarded(row.taxa_media),
            avg_pu: awarded(row.cotacao_media),
            accept_ratio: (offered != 0.0).then(|| accepted / offered),
        });
    }
    Ok(out)
}
