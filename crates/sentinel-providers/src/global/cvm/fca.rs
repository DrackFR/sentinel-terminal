//! Streaming parsers for the CVM FCA archive (`fca_cia_aberta_YYYY.zip`, Formulário
//! Cadastral) and the B3 ticker → issuer link of vertical slice 2 (brief §2, SPEC-0010 note
//! of 2026-12-09).
//!
//! # Layout (verified against the real 2025 and 2026 archives and `META/fca_cia_aberta.zip`)
//!
//! The archive holds ten semicolon CSVs in Windows-1252 with CRLF line ends. This module
//! reads four of them and ignores the others (`auditor`, `canal_divulgacao`,
//! `departamento_acionistas`, `dri`, `escriturador`, `pais_estrangeiro_negociacao`):
//!
//! | Entry | Columns read |
//! |---|---|
//! | `fca_cia_aberta_YYYY.csv` (index) | `CNPJ_CIA`, `DT_REFER`, `VERSAO`, `DENOM_CIA`, `CD_CVM`, `ID_DOC`, `DT_RECEB`, `LINK_DOC` |
//! | `fca_cia_aberta_geral_YYYY.csv` | `CNPJ_Companhia`, `Data_Referencia`, `Versao`, `ID_Documento`, `Nome_Empresarial`, `Codigo_CVM`, `Categoria_Registro_CVM`, `Situacao_Registro_CVM`, `Setor_Atividade`, `Descricao_Atividade`, `Situacao_Emissor`, `Dia_Encerramento_Exercicio_Social`, `Mes_Encerramento_Exercicio_Social`, `Pagina_Web` |
//! | `fca_cia_aberta_endereco_YYYY.csv` | `CNPJ_Companhia`, `Data_Referencia`, `Versao`, `ID_Documento`, `Tipo_Endereco`, `Logradouro`, `Complemento`, `Bairro`, `Cidade`, `Sigla_UF`, `Pais`, `CEP` |
//! | `fca_cia_aberta_valor_mobiliario_YYYY.csv` | `CNPJ_Companhia`, `Data_Referencia`, `Versao`, `ID_Documento`, `Nome_Empresarial`, `Valor_Mobiliario`, `Sigla_Classe_Acao_Preferencial`, `Classe_Acao_Preferencial`, `Codigo_Negociacao`, `Composicao_BDR_Unit`, `Mercado`, `Sigla_Entidade_Administradora`, `Segmento`, `Data_Inicio_Negociacao`, `Data_Fim_Negociacao`, `Data_Inicio_Listagem`, `Data_Fim_Listagem` |
//!
//! The section CSVs carry **no** `CD_CVM` and **no** `DT_RECEB`: the CVM code of a security
//! row is joined from the index row of the same `(CNPJ, DT_REFER, VERSAO)` (falling back to
//! `geral.Codigo_CVM`), and the receipt date lives only in the index.
//!
//! # Rules
//! - **D1:** every CNPJ is validated into [`Cnpj`] and every CVM code into [`CvmCode`]; an
//!   invalid identifier fails the whole parse (fail closed, as the statement parser does).
//!   The ticker is never an identity: [`link_ticker_to_issuer`] returns the registry CNPJ.
//! - **D3:** the parser exposes the source dates as published (`DT_RECEB` as a date, plus
//!   the connector instant of the existing CVM rule, start of `DT_RECEB + 1` in
//!   `America/Sao_Paulo`). It stamps no capture time and invents no instant. The host
//!   applies SPEC-0029 rule (a), `known_at = max(source_known_at, captured_at, …)`.
//! - **Bounded memory:** each CSV entry is streamed row by row through the shared 64 KiB
//!   reader with reusable line buffers; only rows of the selected issuers are kept.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Cursor, Read};

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::fundamentals::lines::normalize_description;
use sentinel_core::{Cnpj, CvmCode};

use super::parser::{
    is_csv_entry_name, is_zip_archive, parse_cvm_date, parse_cvm_timestamp, parse_err,
    parse_u32_ascii, CnpjCache, StreamingSemicolonReader, IO_BUF_BYTES,
};
use super::types::{hex_encode, sha256_bytes};
use crate::error::ProviderError;

/// `Sigla_Entidade_Administradora` of the Brazilian exchange.
pub const B3_OPERATOR: &str = "B3";
/// Normalized `Mercado` of an exchange listing (`Bolsa`), as opposed to OTC (`Balcão …`).
pub const EXCHANGE_MARKET: &str = "bolsa";
/// Normalized `Tipo_Endereco` of the head office (`Endereço da Sede`).
pub const HEAD_OFFICE_ADDRESS: &str = "endereco da sede";

/// The four FCA CSVs this module reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FcaSection {
    /// `fca_cia_aberta_YYYY.csv`: one row per filed FCA document.
    Index,
    /// `fca_cia_aberta_geral_YYYY.csv`: company name, sector, website, fiscal year end.
    General,
    /// `fca_cia_aberta_endereco_YYYY.csv`: addresses.
    Address,
    /// `fca_cia_aberta_valor_mobiliario_YYYY.csv`: securities and trading codes.
    Securities,
}

impl FcaSection {
    /// Classifies a ZIP entry by its file name (`[dir/]fca_cia_aberta[_<section>]_YYYY.csv`).
    #[must_use]
    pub fn from_entry_name(name: &str) -> Option<Self> {
        if !is_csv_entry_name(name) {
            return None;
        }
        let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
        let lower = file.to_ascii_lowercase();
        let stem = lower.strip_suffix(".csv")?.strip_prefix("fca_cia_aberta")?;
        let (section, year) = stem.rsplit_once('_')?;
        if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        match section {
            "" => Some(Self::Index),
            "_geral" => Some(Self::General),
            "_endereco" => Some(Self::Address),
            "_valor_mobiliario" => Some(Self::Securities),
            _ => None,
        }
    }
}

/// Which issuers to keep. Both filters empty keeps every issuer of the archive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FcaFilter {
    /// Keep only this issuer.
    pub cnpj: Option<Cnpj>,
    /// Keep every issuer that lists this trading code in **any** of its FCA versions, with
    /// **all** of its rows (every version), so the latest-version rule of
    /// [`link_ticker_to_issuer`] still sees a newer version that dropped the ticker.
    pub ticker: Option<String>,
}

/// One row of the FCA index (`fca_cia_aberta_YYYY.csv`): one filed FCA document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcaFiling {
    pub cnpj: Cnpj,
    pub cvm_code: CvmCode,
    /// `DENOM_CIA`.
    pub company_name: String,
    /// `DT_REFER`.
    pub reference_date: Date,
    /// `VERSAO`.
    pub version: u32,
    /// `ID_DOC`.
    pub doc_id: String,
    /// `DT_RECEB` as published (date only in every real row).
    pub received_date: Date,
    /// Connector instant of `DT_RECEB` (start of the next day in `America/Sao_Paulo`). An
    /// input of SPEC-0029 rule (a), never a `known_at` on its own.
    pub source_known_at: Timestamp,
    /// `LINK_DOC`.
    pub link_doc: String,
}

/// One row of `fca_cia_aberta_geral_YYYY.csv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcaGeneral {
    pub cnpj: Cnpj,
    pub reference_date: Date,
    pub version: u32,
    pub doc_id: String,
    /// `Nome_Empresarial`.
    pub company_name: String,
    /// `Codigo_CVM` (`None` when blank).
    pub cvm_code: Option<CvmCode>,
    /// `Categoria_Registro_CVM` (`Categoria A`, `Categoria B`).
    pub registration_category: String,
    /// `Situacao_Registro_CVM` (`Ativo`, …).
    pub registration_status: String,
    /// `Setor_Atividade`.
    pub sector: String,
    /// `Descricao_Atividade`.
    pub activity: String,
    /// `Situacao_Emissor` (`Fase Operacional`, …).
    pub issuer_status: String,
    /// `Dia_Encerramento_Exercicio_Social`.
    pub fiscal_year_end_day: Option<u8>,
    /// `Mes_Encerramento_Exercicio_Social`.
    pub fiscal_year_end_month: Option<u8>,
    /// `Pagina_Web` (`None` when blank).
    pub website: Option<String>,
}

/// One row of `fca_cia_aberta_endereco_YYYY.csv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcaAddress {
    pub cnpj: Cnpj,
    pub reference_date: Date,
    pub version: u32,
    pub doc_id: String,
    /// `Tipo_Endereco` (`Endereço da Sede`, `Endereço para Correspondência`).
    pub address_type: String,
    /// `Logradouro`.
    pub street: String,
    /// `Complemento`.
    pub complement: String,
    /// `Bairro`.
    pub district: String,
    /// `Cidade`.
    pub city: String,
    /// `Sigla_UF`.
    pub state: String,
    /// `Pais`.
    pub country: String,
    /// `CEP`.
    pub postal_code: String,
}

impl FcaAddress {
    /// The head office (`Endereço da Sede`).
    #[must_use]
    pub fn is_head_office(&self) -> bool {
        normalize_description(&self.address_type) == HEAD_OFFICE_ADDRESS
    }

    /// One display line: street, complement, district, city, state, postal code, country
    /// (blank parts skipped).
    #[must_use]
    pub fn one_line(&self) -> String {
        [
            &self.street,
            &self.complement,
            &self.district,
            &self.city,
            &self.state,
            &self.postal_code,
            &self.country,
        ]
        .iter()
        .filter(|part| !part.is_empty())
        .map(|part| part.as_str())
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// One row of `fca_cia_aberta_valor_mobiliario_YYYY.csv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcaSecurity {
    pub cnpj: Cnpj,
    /// Joined from the index row of the same `(CNPJ, DT_REFER, VERSAO)`, else from
    /// `geral.Codigo_CVM` of the same version.
    pub cvm_code: Option<CvmCode>,
    pub reference_date: Date,
    pub version: u32,
    pub doc_id: String,
    pub company_name: String,
    /// `Valor_Mobiliario` (`Ações Ordinárias`, `Ações Preferenciais`, `Units`, `BDRs`, …).
    pub security_type: String,
    /// `Sigla_Classe_Acao_Preferencial` (`PNA`, `PNB`, `ONA`, … or blank).
    pub class_code: String,
    /// `Classe_Acao_Preferencial` (`Preferencial Classe A`, … or blank).
    pub class_name: String,
    /// `Codigo_Negociacao`, trimmed as published (may hold placeholders such as `N/A`).
    pub ticker: String,
    /// `Composicao_BDR_Unit`.
    pub unit_composition: String,
    /// `Mercado` (`Bolsa`, `Balcão Organizado`, `Balcão Não-Organizado`, or blank).
    pub market: String,
    /// `Sigla_Entidade_Administradora` (`B3` or blank).
    pub market_operator: String,
    /// `Segmento` (`Novo Mercado`, `Nível 2 de Governança Corporativa`, …).
    pub segment: String,
    /// `Data_Inicio_Negociacao`.
    pub trading_start: Option<Date>,
    /// `Data_Fim_Negociacao`.
    pub trading_end: Option<Date>,
    /// `Data_Inicio_Listagem`.
    pub listing_start: Option<Date>,
    /// `Data_Fim_Listagem`.
    pub listing_end: Option<Date>,
}

impl FcaSecurity {
    /// Share class of an equity row: the published class code when present (`PNA`, `ONB`,
    /// …), else `ON` / `PN` from `Valor_Mobiliario`; `UNT` for units and `BDR` for BDRs.
    /// `None` for every other security type (debentures, notes, …).
    #[must_use]
    pub fn share_class(&self) -> Option<String> {
        let kind = normalize_description(&self.security_type);
        let default = match kind.as_str() {
            "acoes ordinarias" => "ON",
            "acoes preferenciais" => "PN",
            "units" => return Some("UNT".to_owned()),
            "bdrs" => return Some("BDR".to_owned()),
            _ => return None,
        };
        let code = self.class_code.trim();
        if code.is_empty() {
            Some(default.to_owned())
        } else {
            Some(code.to_ascii_uppercase())
        }
    }

    /// Listed on the B3 exchange (`Mercado = Bolsa` and `Sigla_Entidade_Administradora =
    /// B3`); OTC rows (`Balcão …`) are not.
    #[must_use]
    pub fn is_b3_exchange(&self) -> bool {
        self.market_operator
            .trim()
            .eq_ignore_ascii_case(B3_OPERATOR)
            && normalize_description(&self.market) == EXCHANGE_MARKET
    }

    /// The trading window `[Data_Inicio_Negociacao, Data_Fim_Negociacao)` contains `date`.
    /// A row with no start date is never open. The end is exclusive so that a code closed
    /// and reopened on the same day (a segment change) has exactly one open row.
    #[must_use]
    pub fn trading_open_on(&self, date: Date) -> bool {
        self.trading_start.is_some_and(|start| start <= date)
            && self.trading_end.is_none_or(|end| date < end)
    }

    fn version_key(&self) -> (Date, u32) {
        (self.reference_date, self.version)
    }
}

/// Company profile fields of one issuer, from its latest FCA version in the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcaProfile {
    pub cnpj: Cnpj,
    pub cvm_code: Option<CvmCode>,
    pub name: String,
    pub sector: String,
    pub activity: String,
    pub website: Option<String>,
    pub fiscal_year_end_month: Option<u8>,
    /// Head-office address, else the first address of the version.
    pub address: Option<FcaAddress>,
    pub reference_date: Date,
    pub version: u32,
    pub doc_id: String,
    /// The index row of this version, when the archive has one (source dates for the
    /// host's rule (a); `None` never means "known now").
    pub filing: Option<FcaFiling>,
}

/// Streaming statistics of one FCA parse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FcaParseStats {
    /// CSV entries read (a ticker filter reads `valor_mobiliario` twice).
    pub files_read: u64,
    pub rows_seen: u64,
    pub rows_kept: u64,
}

/// The parsed rows of the selected issuers of one FCA archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcaArchive {
    pub archive_sha256: [u8; 32],
    pub archive_sha256_hex: String,
    pub filings: Vec<FcaFiling>,
    pub general: Vec<FcaGeneral>,
    pub addresses: Vec<FcaAddress>,
    pub securities: Vec<FcaSecurity>,
    pub stats: FcaParseStats,
}

impl FcaArchive {
    /// Latest FCA filing `(Data_Referencia, Versao)` of every issuer in the archive, taken
    /// across all four parsed sections (keyed by the 14-character CNPJ), so a newest
    /// filing that has index / `geral` rows but no `valor_mobiliario` rows still counts.
    #[must_use]
    pub fn latest_versions(&self) -> HashMap<&str, (Date, u32)> {
        let keys = self
            .filings
            .iter()
            .map(|f| (&f.cnpj, f.reference_date, f.version))
            .chain(
                self.general
                    .iter()
                    .map(|g| (&g.cnpj, g.reference_date, g.version)),
            )
            .chain(
                self.addresses
                    .iter()
                    .map(|a| (&a.cnpj, a.reference_date, a.version)),
            )
            .chain(
                self.securities
                    .iter()
                    .map(|s| (&s.cnpj, s.reference_date, s.version)),
            );
        let mut latest: HashMap<&str, (Date, u32)> = HashMap::new();
        for (cnpj, reference_date, version) in keys {
            let key = (reference_date, version);
            let entry = latest.entry(cnpj.as_str()).or_insert(key);
            *entry = (*entry).max(key);
        }
        latest
    }

    /// The index row of one FCA version.
    #[must_use]
    pub fn filing(&self, cnpj: &Cnpj, reference_date: Date, version: u32) -> Option<&FcaFiling> {
        self.filings
            .iter()
            .find(|f| &f.cnpj == cnpj && f.reference_date == reference_date && f.version == version)
    }

    /// Profile of `cnpj` from its latest `geral` version (highest `(DT_REFER, VERSAO)`),
    /// with the head-office address of that same version.
    #[must_use]
    pub fn profile(&self, cnpj: &Cnpj) -> Option<FcaProfile> {
        let general = self
            .general
            .iter()
            .filter(|g| &g.cnpj == cnpj)
            .max_by_key(|g| (g.reference_date, g.version))?;
        let same_version = |a: &&FcaAddress| {
            &a.cnpj == cnpj
                && a.reference_date == general.reference_date
                && a.version == general.version
        };
        let address = self
            .addresses
            .iter()
            .filter(same_version)
            .find(|a| a.is_head_office())
            .or_else(|| self.addresses.iter().find(same_version))
            .cloned();
        let filing = self
            .filing(cnpj, general.reference_date, general.version)
            .cloned();
        Some(FcaProfile {
            cnpj: cnpj.clone(),
            cvm_code: general
                .cvm_code
                .clone()
                .or_else(|| filing.as_ref().map(|f| f.cvm_code.clone())),
            name: general.company_name.clone(),
            sector: general.sector.clone(),
            activity: general.activity.clone(),
            website: general.website.clone(),
            fiscal_year_end_month: general.fiscal_year_end_month,
            address,
            reference_date: general.reference_date,
            version: general.version,
            doc_id: general.doc_id.clone(),
            filing,
        })
    }
}

/// Column positions of one section CSV, resolved from its upper-cased header.
struct Columns<'h> {
    headers: &'h [String],
    section: &'static str,
}

impl Columns<'_> {
    fn required(&self, name: &str) -> Result<usize, ProviderError> {
        self.optional(name)
            .ok_or_else(|| parse_err(format!("FCA {} CSV missing column `{name}`", self.section)))
    }

    fn optional(&self, name: &str) -> Option<usize> {
        self.headers.iter().position(|h| h == name)
    }
}

/// Shared identity columns of the three section CSVs.
#[derive(Clone, Copy)]
struct KeyColumns {
    cnpj: usize,
    reference_date: usize,
    version: usize,
    doc_id: usize,
}

impl KeyColumns {
    fn resolve(cols: &Columns<'_>) -> Result<Self, ProviderError> {
        Ok(Self {
            cnpj: cols.required("CNPJ_COMPANHIA")?,
            reference_date: cols.required("DATA_REFERENCIA")?,
            version: cols.required("VERSAO")?,
            doc_id: cols.required("ID_DOCUMENTO")?,
        })
    }
}

/// Which issuers pass, as 14-character CNPJ strings (`None` keeps everyone).
struct Selection(Option<HashSet<String>>);

impl Selection {
    fn keeps(&self, cnpj: &Cnpj) -> bool {
        self.0
            .as_ref()
            .is_none_or(|set| set.contains(cnpj.as_str()))
    }
}

fn optional_date(field: &str, what: &str, line: u64) -> Result<Option<Date>, ProviderError> {
    if field.is_empty() {
        return Ok(None);
    }
    parse_cvm_date(field.as_bytes())
        .map(Some)
        .map_err(|e| parse_err(format!("FCA row {line} {what}: {e}")))
}

fn required_date(field: &str, what: &str, line: u64) -> Result<Date, ProviderError> {
    optional_date(field, what, line)?
        .ok_or_else(|| parse_err(format!("FCA row {line}: missing {what}")))
}

fn optional_small(field: &str, what: &str, line: u64) -> Result<Option<u8>, ProviderError> {
    if field.is_empty() {
        return Ok(None);
    }
    let value =
        parse_u32_ascii(field).map_err(|e| parse_err(format!("FCA row {line} {what}: {e}")))?;
    u8::try_from(value)
        .map(Some)
        .map_err(|_| parse_err(format!("FCA row {line} {what}: `{field}` out of range")))
}

fn optional_text(field: &str) -> Option<String> {
    (!field.is_empty()).then(|| field.to_owned())
}

fn parse_cvm_code(field: &str, line: u64) -> Result<CvmCode, ProviderError> {
    CvmCode::parse(field)
        .map_err(|e| parse_err(format!("FCA row {line}: invalid CVM code `{field}`: {e}")))
}

/// Normalizes a trading code for comparison: trimmed, upper-case ASCII alphanumerics,
/// 1–12 characters (`Codigo_Negociacao` is `varchar(12)`).
fn normalize_ticker(ticker: &str) -> Option<String> {
    let t = ticker.trim();
    (!t.is_empty() && t.len() <= 12 && t.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| t.to_ascii_uppercase())
}

/// Streams one CSV entry: resolves the column layout from the header, then calls
/// `on_row(layout, reader, line_no)` for every data row.
fn stream_csv<R: Read, C>(
    reader: R,
    section: &'static str,
    stats: &mut FcaParseStats,
    layout: impl FnOnce(&Columns<'_>) -> Result<C, ProviderError>,
    mut on_row: impl FnMut(&C, &StreamingSemicolonReader<R>, u64) -> Result<(), ProviderError>,
) -> Result<(), ProviderError> {
    let mut csv = StreamingSemicolonReader::new(reader, IO_BUF_BYTES);
    if !csv.next_row()? {
        return Err(parse_err(format!("empty FCA {section} CSV")));
    }
    let headers = csv.header_names_upper();
    let cols = layout(&Columns {
        headers: &headers,
        section,
    })?;
    stats.files_read += 1;
    let mut line_no = 1u64;
    while csv.next_row()? {
        line_no += 1;
        stats.rows_seen += 1;
        on_row(&cols, &csv, line_no)?;
    }
    Ok(())
}

type FcaZip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

fn open_archive(bytes: &[u8]) -> Result<(FcaZip<'_>, HashMap<FcaSection, usize>), ProviderError> {
    if !is_zip_archive(bytes) {
        return Err(parse_err("FCA payload is not a ZIP archive"));
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| parse_err(format!("invalid FCA zip archive: {e}")))?;
    let mut by_section = HashMap::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| parse_err(format!("bad FCA zip entry {i}: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| parse_err(format!("bad FCA zip entry name {i}: {e}")))?;
        if let Some(section) = FcaSection::from_entry_name(name.as_ref()) {
            if by_section.insert(section, i).is_some() {
                return Err(parse_err(format!(
                    "FCA zip archive has two {section:?} CSVs"
                )));
            }
        }
    }
    if !by_section.contains_key(&FcaSection::Securities) {
        return Err(parse_err(
            "FCA zip archive has no fca_cia_aberta_valor_mobiliario CSV",
        ));
    }
    Ok((archive, by_section))
}

fn entry<'z, 'a>(
    archive: &'z mut FcaZip<'a>,
    idx: usize,
) -> Result<zip::read::ZipFile<'z, Cursor<&'a [u8]>>, ProviderError> {
    archive
        .by_index(idx)
        .map_err(|e| parse_err(format!("bad FCA zip entry {idx}: {e}")))
}

/// Pass 1 of a ticker filter: every CNPJ listing `ticker` in any version (narrowed to
/// `cnpj` when both filters are set).
fn issuers_listing<R: Read>(
    reader: R,
    ticker: &str,
    cnpj: Option<&Cnpj>,
    stats: &mut FcaParseStats,
) -> Result<HashSet<String>, ProviderError> {
    let mut found = HashSet::new();
    let mut cache = CnpjCache::new();
    stream_csv(
        reader,
        "valor_mobiliario",
        stats,
        |c| {
            Ok((
                c.required("CNPJ_COMPANHIA")?,
                c.required("CODIGO_NEGOCIACAO")?,
            ))
        },
        |&(cnpj_col, ticker_col), csv, line| {
            if !csv.field(ticker_col).eq_ignore_ascii_case(ticker) {
                return Ok(());
            }
            let row_cnpj = cache
                .parse_cached(csv.field(cnpj_col))
                .map_err(|e| parse_err(format!("FCA row {line}: {e}")))?;
            if cnpj.is_none_or(|c| c == row_cnpj) {
                found.insert(row_cnpj.as_str().to_owned());
            }
            Ok(())
        },
    )?;
    Ok(found)
}

/// Parses an FCA ZIP (`fca_cia_aberta_YYYY.zip`) into the rows of the issuers selected by
/// `filter`, streaming each CSV with bounded memory. The index, `geral`, `endereco` and
/// `valor_mobiliario` CSVs are read; `valor_mobiliario` is required, the other three are
/// read when present. A missing column, an invalid CNPJ / CVM code or a malformed date
/// fails the parse (`ProviderError::Parse`).
pub fn parse_fca_zip(bytes: &[u8], filter: &FcaFilter) -> Result<FcaArchive, ProviderError> {
    let digest = sha256_bytes(bytes);
    let (mut archive, sections) = open_archive(bytes)?;
    let mut stats = FcaParseStats::default();

    let wanted_ticker = match &filter.ticker {
        Some(t) => Some(
            normalize_ticker(t)
                .ok_or_else(|| parse_err(format!("invalid FCA ticker filter `{t}`")))?,
        ),
        None => None,
    };
    let securities_idx = sections
        .get(&FcaSection::Securities)
        .copied()
        .ok_or_else(|| parse_err("FCA zip archive has no valor_mobiliario CSV"))?;

    let selection = match (&filter.cnpj, &wanted_ticker) {
        (None, None) => Selection(None),
        (Some(cnpj), None) => Selection(Some(HashSet::from([cnpj.as_str().to_owned()]))),
        (cnpj, Some(ticker)) => Selection(Some(issuers_listing(
            entry(&mut archive, securities_idx)?,
            ticker,
            cnpj.as_ref(),
            &mut stats,
        )?)),
    };

    let mut filings = Vec::new();
    if let Some(&idx) = sections.get(&FcaSection::Index) {
        filings = read_index(entry(&mut archive, idx)?, &selection, &mut stats)?;
    }
    let mut general = Vec::new();
    if let Some(&idx) = sections.get(&FcaSection::General) {
        general = read_general(entry(&mut archive, idx)?, &selection, &mut stats)?;
    }
    let mut addresses = Vec::new();
    if let Some(&idx) = sections.get(&FcaSection::Address) {
        addresses = read_addresses(entry(&mut archive, idx)?, &selection, &mut stats)?;
    }
    let mut securities =
        read_securities(entry(&mut archive, securities_idx)?, &selection, &mut stats)?;

    // Join the CVM code: index row of the same version, else `geral` of the same version.
    let index_codes: HashMap<(&str, Date, u32), &CvmCode> = filings
        .iter()
        .map(|f| ((f.cnpj.as_str(), f.reference_date, f.version), &f.cvm_code))
        .collect();
    let general_codes: HashMap<(&str, Date, u32), &CvmCode> = general
        .iter()
        .filter_map(|g| {
            g.cvm_code
                .as_ref()
                .map(|code| ((g.cnpj.as_str(), g.reference_date, g.version), code))
        })
        .collect();
    for security in &mut securities {
        let key = (
            security.cnpj.as_str(),
            security.reference_date,
            security.version,
        );
        security.cvm_code = index_codes
            .get(&key)
            .or_else(|| general_codes.get(&key))
            .map(|code| (*code).clone());
    }

    stats.rows_kept = (filings.len() + general.len() + addresses.len() + securities.len()) as u64;
    Ok(FcaArchive {
        archive_sha256: digest,
        archive_sha256_hex: hex_encode(&digest),
        filings,
        general,
        addresses,
        securities,
        stats,
    })
}

fn read_index<R: Read>(
    reader: R,
    selection: &Selection,
    stats: &mut FcaParseStats,
) -> Result<Vec<FcaFiling>, ProviderError> {
    struct Cols {
        cnpj: usize,
        reference_date: usize,
        version: usize,
        name: Option<usize>,
        cvm_code: usize,
        doc_id: usize,
        received: usize,
        link: Option<usize>,
    }
    let mut cache = CnpjCache::new();
    let mut out = Vec::new();
    stream_csv(
        reader,
        "index",
        stats,
        |c| {
            Ok(Cols {
                cnpj: c.required("CNPJ_CIA")?,
                reference_date: c.required("DT_REFER")?,
                version: c.required("VERSAO")?,
                name: c.optional("DENOM_CIA"),
                cvm_code: c.required("CD_CVM")?,
                doc_id: c.required("ID_DOC")?,
                received: c.required("DT_RECEB")?,
                link: c.optional("LINK_DOC"),
            })
        },
        |c, csv, line| {
            let cnpj = cache
                .parse_cached(csv.field(c.cnpj))
                .map_err(|e| parse_err(format!("FCA index row {line}: {e}")))?;
            if !selection.keeps(cnpj) {
                return Ok(());
            }
            let cnpj = cnpj.clone();
            let received_raw = csv.field(c.received);
            let received_date = required_date(received_raw, "DT_RECEB", line)?;
            let source_known_at = parse_cvm_timestamp(received_raw.as_bytes())
                .map_err(|e| parse_err(format!("FCA index row {line} DT_RECEB: {e}")))?;
            out.push(FcaFiling {
                cnpj,
                cvm_code: parse_cvm_code(csv.field(c.cvm_code), line)?,
                company_name: c.name.map_or("", |i| csv.field(i)).to_owned(),
                reference_date: required_date(csv.field(c.reference_date), "DT_REFER", line)?,
                version: parse_u32_ascii(csv.field(c.version))
                    .map_err(|e| parse_err(format!("FCA index row {line} VERSAO: {e}")))?,
                doc_id: csv.field(c.doc_id).to_owned(),
                received_date,
                source_known_at,
                link_doc: c.link.map_or("", |i| csv.field(i)).to_owned(),
            });
            Ok(())
        },
    )?;
    Ok(out)
}

/// The shared key of a section row.
struct RowKey {
    cnpj: Cnpj,
    reference_date: Date,
    version: u32,
    doc_id: String,
}

/// Parses the shared key columns of a section row; `None` when the issuer is filtered out.
fn section_key<R: Read>(
    csv: &StreamingSemicolonReader<R>,
    key: KeyColumns,
    cache: &mut CnpjCache,
    selection: &Selection,
    line: u64,
) -> Result<Option<RowKey>, ProviderError> {
    let cnpj = cache
        .parse_cached(csv.field(key.cnpj))
        .map_err(|e| parse_err(format!("FCA row {line}: {e}")))?;
    if !selection.keeps(cnpj) {
        return Ok(None);
    }
    let cnpj = cnpj.clone();
    Ok(Some(RowKey {
        cnpj,
        reference_date: required_date(csv.field(key.reference_date), "Data_Referencia", line)?,
        version: parse_u32_ascii(csv.field(key.version))
            .map_err(|e| parse_err(format!("FCA row {line} Versao: {e}")))?,
        doc_id: csv.field(key.doc_id).to_owned(),
    }))
}

fn read_general<R: Read>(
    reader: R,
    selection: &Selection,
    stats: &mut FcaParseStats,
) -> Result<Vec<FcaGeneral>, ProviderError> {
    struct Cols {
        key: KeyColumns,
        name: usize,
        cvm_code: usize,
        category: Option<usize>,
        registration_status: Option<usize>,
        sector: usize,
        activity: Option<usize>,
        issuer_status: Option<usize>,
        fye_day: Option<usize>,
        fye_month: Option<usize>,
        website: usize,
    }
    let mut cache = CnpjCache::new();
    let mut out = Vec::new();
    stream_csv(
        reader,
        "geral",
        stats,
        |c| {
            Ok(Cols {
                key: KeyColumns::resolve(c)?,
                name: c.required("NOME_EMPRESARIAL")?,
                cvm_code: c.required("CODIGO_CVM")?,
                category: c.optional("CATEGORIA_REGISTRO_CVM"),
                registration_status: c.optional("SITUACAO_REGISTRO_CVM"),
                sector: c.required("SETOR_ATIVIDADE")?,
                activity: c.optional("DESCRICAO_ATIVIDADE"),
                issuer_status: c.optional("SITUACAO_EMISSOR"),
                fye_day: c.optional("DIA_ENCERRAMENTO_EXERCICIO_SOCIAL"),
                fye_month: c.optional("MES_ENCERRAMENTO_EXERCICIO_SOCIAL"),
                website: c.required("PAGINA_WEB")?,
            })
        },
        |c, csv, line| {
            let Some(key) = section_key(csv, c.key, &mut cache, selection, line)? else {
                return Ok(());
            };
            let field = |i: Option<usize>| i.map_or("", |i| csv.field(i));
            let code = csv.field(c.cvm_code);
            out.push(FcaGeneral {
                cnpj: key.cnpj,
                reference_date: key.reference_date,
                version: key.version,
                doc_id: key.doc_id,
                company_name: csv.field(c.name).to_owned(),
                cvm_code: if code.is_empty() {
                    None
                } else {
                    Some(parse_cvm_code(code, line)?)
                },
                registration_category: field(c.category).to_owned(),
                registration_status: field(c.registration_status).to_owned(),
                sector: csv.field(c.sector).to_owned(),
                activity: field(c.activity).to_owned(),
                issuer_status: field(c.issuer_status).to_owned(),
                fiscal_year_end_day: optional_small(
                    field(c.fye_day),
                    "Dia_Encerramento_Exercicio_Social",
                    line,
                )?,
                fiscal_year_end_month: optional_small(
                    field(c.fye_month),
                    "Mes_Encerramento_Exercicio_Social",
                    line,
                )?,
                website: optional_text(csv.field(c.website)),
            });
            Ok(())
        },
    )?;
    Ok(out)
}

fn read_addresses<R: Read>(
    reader: R,
    selection: &Selection,
    stats: &mut FcaParseStats,
) -> Result<Vec<FcaAddress>, ProviderError> {
    struct Cols {
        key: KeyColumns,
        address_type: usize,
        street: usize,
        complement: Option<usize>,
        district: Option<usize>,
        city: usize,
        state: Option<usize>,
        country: Option<usize>,
        postal_code: Option<usize>,
    }
    let mut cache = CnpjCache::new();
    let mut out = Vec::new();
    stream_csv(
        reader,
        "endereco",
        stats,
        |c| {
            Ok(Cols {
                key: KeyColumns::resolve(c)?,
                address_type: c.required("TIPO_ENDERECO")?,
                street: c.required("LOGRADOURO")?,
                complement: c.optional("COMPLEMENTO"),
                district: c.optional("BAIRRO"),
                city: c.required("CIDADE")?,
                state: c.optional("SIGLA_UF"),
                country: c.optional("PAIS"),
                postal_code: c.optional("CEP"),
            })
        },
        |c, csv, line| {
            let Some(key) = section_key(csv, c.key, &mut cache, selection, line)? else {
                return Ok(());
            };
            let text = |i: Option<usize>| i.map_or("", |i| csv.field(i)).to_owned();
            out.push(FcaAddress {
                cnpj: key.cnpj,
                reference_date: key.reference_date,
                version: key.version,
                doc_id: key.doc_id,
                address_type: csv.field(c.address_type).to_owned(),
                street: csv.field(c.street).to_owned(),
                complement: text(c.complement),
                district: text(c.district),
                city: csv.field(c.city).to_owned(),
                state: text(c.state),
                country: text(c.country),
                postal_code: text(c.postal_code),
            });
            Ok(())
        },
    )?;
    Ok(out)
}

fn read_securities<R: Read>(
    reader: R,
    selection: &Selection,
    stats: &mut FcaParseStats,
) -> Result<Vec<FcaSecurity>, ProviderError> {
    struct Cols {
        key: KeyColumns,
        name: Option<usize>,
        security_type: usize,
        class_code: usize,
        class_name: Option<usize>,
        ticker: usize,
        unit_composition: Option<usize>,
        market: usize,
        operator: usize,
        segment: Option<usize>,
        trading_start: usize,
        trading_end: usize,
        listing_start: Option<usize>,
        listing_end: Option<usize>,
    }
    let mut cache = CnpjCache::new();
    let mut out = Vec::new();
    stream_csv(
        reader,
        "valor_mobiliario",
        stats,
        |c| {
            Ok(Cols {
                key: KeyColumns::resolve(c)?,
                name: c.optional("NOME_EMPRESARIAL"),
                security_type: c.required("VALOR_MOBILIARIO")?,
                class_code: c.required("SIGLA_CLASSE_ACAO_PREFERENCIAL")?,
                class_name: c.optional("CLASSE_ACAO_PREFERENCIAL"),
                ticker: c.required("CODIGO_NEGOCIACAO")?,
                unit_composition: c.optional("COMPOSICAO_BDR_UNIT"),
                market: c.required("MERCADO")?,
                operator: c.required("SIGLA_ENTIDADE_ADMINISTRADORA")?,
                segment: c.optional("SEGMENTO"),
                trading_start: c.required("DATA_INICIO_NEGOCIACAO")?,
                trading_end: c.required("DATA_FIM_NEGOCIACAO")?,
                listing_start: c.optional("DATA_INICIO_LISTAGEM"),
                listing_end: c.optional("DATA_FIM_LISTAGEM"),
            })
        },
        |c, csv, line| {
            let Some(key) = section_key(csv, c.key, &mut cache, selection, line)? else {
                return Ok(());
            };
            let field = |i: Option<usize>| i.map_or("", |i| csv.field(i));
            out.push(FcaSecurity {
                cnpj: key.cnpj,
                cvm_code: None,
                reference_date: key.reference_date,
                version: key.version,
                doc_id: key.doc_id,
                company_name: field(c.name).to_owned(),
                security_type: csv.field(c.security_type).to_owned(),
                class_code: csv.field(c.class_code).to_owned(),
                class_name: field(c.class_name).to_owned(),
                ticker: csv.field(c.ticker).to_owned(),
                unit_composition: field(c.unit_composition).to_owned(),
                market: csv.field(c.market).to_owned(),
                market_operator: csv.field(c.operator).to_owned(),
                segment: field(c.segment).to_owned(),
                trading_start: optional_date(
                    csv.field(c.trading_start),
                    "Data_Inicio_Negociacao",
                    line,
                )?,
                trading_end: optional_date(csv.field(c.trading_end), "Data_Fim_Negociacao", line)?,
                listing_start: optional_date(field(c.listing_start), "Data_Inicio_Listagem", line)?,
                listing_end: optional_date(field(c.listing_end), "Data_Fim_Listagem", line)?,
            });
            Ok(())
        },
    )?;
    Ok(out)
}

/// The registry issuer behind a B3 trading code (brief §2 "Links FIGI→issuer — BR").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuerLink {
    pub cnpj: Cnpj,
    pub cvm_code: Option<CvmCode>,
    /// The normalized trading code (`PETR4`).
    pub ticker: String,
    /// `ON`, `PN`, `PNA`, `UNT`, … ([`FcaSecurity::share_class`]).
    pub share_class: Option<String>,
    pub security_type: String,
    pub market: String,
    pub segment: String,
    /// The FCA version the link was read from.
    pub reference_date: Date,
    pub version: u32,
    pub doc_id: String,
    pub trading_start: Option<Date>,
    pub trading_end: Option<Date>,
}

/// Why a trading code has no unique issuer. The host maps every variant to
/// `IDENTITY_MISMATCH` and fetches nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("`{0}` is not a B3 trading code")]
    InvalidTicker(String),
    #[error("no issuer lists `{ticker}` on B3 in its latest FCA version")]
    NotFound {
        ticker: String,
        /// Some issuer listed it on B3 in an older FCA version only.
        in_older_version: bool,
    },
    #[error("`{ticker}` is listed on B3 but no trading window is open on {as_of_date}")]
    NoOpenTradingWindow { ticker: String, as_of_date: Date },
    #[error("`{ticker}` is open on B3 for {} issuers", cnpjs.len())]
    Ambiguous { ticker: String, cnpjs: Vec<Cnpj> },
    #[error("`{ticker}` has conflicting share classes {classes:?} for issuer {cnpj}")]
    ConflictingShareClass {
        ticker: String,
        cnpj: Cnpj,
        classes: Vec<Option<String>>,
    },
}

/// Links a B3 trading code to its issuer: **exactly one** CNPJ must list `ticker` on the
/// B3 exchange ([`FcaSecurity::is_b3_exchange`]), with a trading window open on
/// `as_of_date` ([`FcaSecurity::trading_open_on`]), in that issuer's latest FCA **filing**
/// ([`FcaArchive::latest_versions`]: highest `(Data_Referencia, Versao)` across the index,
/// `geral`, `endereco` and `valor_mobiliario` rows of that CNPJ). A newest filing with no
/// `valor_mobiliario` rows (e.g. after a delisting) therefore lists no code at all. Zero or
/// several issuers is an error; so is one issuer whose open rows disagree on the share class.
///
/// `archive` must hold every version of each candidate issuer, as [`parse_fca_zip`] with a
/// ticker filter returns it. The function is pure.
pub fn link_ticker_to_issuer(
    archive: &FcaArchive,
    ticker: &str,
    as_of_date: Date,
) -> Result<IssuerLink, LinkError> {
    let wanted =
        normalize_ticker(ticker).ok_or_else(|| LinkError::InvalidTicker(ticker.to_owned()))?;

    let rows = &archive.securities;
    let latest = archive.latest_versions();
    let is_latest = |row: &FcaSecurity| latest.get(row.cnpj.as_str()) == Some(&row.version_key());

    let on_b3: Vec<&FcaSecurity> = rows
        .iter()
        .filter(|r| r.ticker.eq_ignore_ascii_case(&wanted) && r.is_b3_exchange())
        .collect();
    let in_latest: Vec<&FcaSecurity> = on_b3.iter().copied().filter(|r| is_latest(r)).collect();
    if in_latest.is_empty() {
        return Err(LinkError::NotFound {
            ticker: wanted,
            in_older_version: !on_b3.is_empty(),
        });
    }
    let open: Vec<&FcaSecurity> = in_latest
        .into_iter()
        .filter(|r| r.trading_open_on(as_of_date))
        .collect();

    let cnpjs: BTreeSet<&Cnpj> = open.iter().map(|r| &r.cnpj).collect();
    if cnpjs.len() > 1 {
        return Err(LinkError::Ambiguous {
            ticker: wanted,
            cnpjs: cnpjs.into_iter().cloned().collect(),
        });
    }
    // Several open rows of one issuer: the most recently opened window describes it.
    let Some(row) = open.iter().max_by_key(|r| r.trading_start) else {
        return Err(LinkError::NoOpenTradingWindow {
            ticker: wanted,
            as_of_date,
        });
    };
    let classes: BTreeSet<Option<String>> = open.iter().map(|r| r.share_class()).collect();
    if classes.len() > 1 {
        return Err(LinkError::ConflictingShareClass {
            ticker: wanted,
            cnpj: row.cnpj.clone(),
            classes: classes.into_iter().collect(),
        });
    }
    Ok(IssuerLink {
        cnpj: row.cnpj.clone(),
        cvm_code: row.cvm_code.clone(),
        ticker: wanted,
        share_class: row.share_class(),
        security_type: row.security_type.clone(),
        market: row.market.clone(),
        segment: row.segment.clone(),
        reference_date: row.reference_date,
        version: row.version,
        doc_id: row.doc_id.clone(),
        trading_start: row.trading_start,
        trading_end: row.trading_end,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn entry_names_classify_by_section() {
        let cases = [
            ("fca_cia_aberta_2026.csv", Some(FcaSection::Index)),
            ("fca_cia_aberta_geral_2026.csv", Some(FcaSection::General)),
            (
                "fca_cia_aberta_endereco_2025.csv",
                Some(FcaSection::Address),
            ),
            (
                "dir/FCA_CIA_ABERTA_VALOR_MOBILIARIO_2026.CSV",
                Some(FcaSection::Securities),
            ),
            ("fca_cia_aberta_dri_2026.csv", None),
            ("fca_cia_aberta_escriturador_2026.csv", None),
            ("fca_cia_aberta_geral_26.csv", None),
            ("fca_cia_aberta_geral_2026.txt", None),
        ];
        for (name, want) in cases {
            assert_eq!(FcaSection::from_entry_name(name), want, "{name}");
        }
    }

    #[test]
    fn tickers_normalize_or_are_rejected() {
        assert_eq!(normalize_ticker(" petr4 ").as_deref(), Some("PETR4"));
        assert_eq!(normalize_ticker("TAEE11").as_deref(), Some("TAEE11"));
        assert_eq!(normalize_ticker("N/A"), None);
        assert_eq!(normalize_ticker(""), None);
        assert_eq!(normalize_ticker("ABCDEFGHIJKLM"), None);
    }
}
