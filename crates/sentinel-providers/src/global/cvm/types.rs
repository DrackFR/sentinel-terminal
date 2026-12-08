//! Domain types, bitemporal filters, PIT selectors, and SHA-256 provenance helpers
//! for the CVM Dados Abertos connector (SPEC-0010 §4.4).

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{Cnpj, CvmCode, VintageId};
use sha2::{Digest, Sha256};

use crate::error::ProviderError;

pub(crate) const PROVIDER: &str = "cvm_dados_abertos";

/// Official CVM Dados Abertos datasets published under `dados.cvm.gov.br/dados/CIA_ABERTA/DOC/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CvmDataset {
    /// Demonstrações Financeiras Padronizadas (annual financial statements, since 2010).
    Dfp,
    /// Informações Trimestrais (quarterly financial statements, since 2011).
    Itr,
    /// Formulário de Referência.
    Fre,
    /// Formulário Cadastral.
    Fca,
    /// Informações Eventuais e Periódicas (earnings releases, fatos relevantes, presentations).
    Ipe,
}

impl CvmDataset {
    /// Lower-case canonical code (`dfp`, `itr`, `fre`, `fca`, `ipe`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dfp => "dfp",
            Self::Itr => "itr",
            Self::Fre => "fre",
            Self::Fca => "fca",
            Self::Ipe => "ipe",
        }
    }

    /// Upper-case directory segment on `dados.cvm.gov.br`.
    #[must_use]
    pub const fn dir_code(self) -> &'static str {
        match self {
            Self::Dfp => "DFP",
            Self::Itr => "ITR",
            Self::Fre => "FRE",
            Self::Fca => "FCA",
            Self::Ipe => "IPE",
        }
    }

    /// Official annual ZIP archive filename (e.g. `dfp_cia_aberta_2025.zip`).
    #[must_use]
    pub fn archive_file_name(self, year: i32) -> String {
        format!("{}_cia_aberta_{year:04}.zip", self.as_str())
    }

    /// Relative path under `DEFAULT_BASE_URL` (e.g. `DFP/DADOS/dfp_cia_aberta_2025.zip`).
    #[must_use]
    pub fn archive_relative_path(self, year: i32) -> String {
        format!("{}/DADOS/{}", self.dir_code(), self.archive_file_name(year))
    }

    /// Full archive URL given a base URL (ensuring single `/` join).
    #[must_use]
    pub fn archive_url(self, base_url: &str, year: i32) -> String {
        let base = base_url.trim_end_matches('/');
        format!("{base}/{}", self.archive_relative_path(year))
    }

    /// Whether this dataset contains accounting statement rows (`CD_CONTA`, `VL_CONTA`).
    #[must_use]
    pub const fn is_financial_statement(self) -> bool {
        matches!(self, Self::Dfp | Self::Itr)
    }
}

impl fmt::Display for CvmDataset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CvmDataset {
    type Err = ProviderError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "dfp" => Ok(Self::Dfp),
            "itr" => Ok(Self::Itr),
            "fre" => Ok(Self::Fre),
            "fca" => Ok(Self::Fca),
            "ipe" => Ok(Self::Ipe),
            _ => Err(ProviderError::Unsupported(format!(
                "unknown CVM dataset `{s}` (expected dfp, itr, fre, fca, or ipe)"
            ))),
        }
    }
}

/// Monetary scale declared in CVM `ESCALA_MOEDA`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CurrencyScale {
    /// `UNIDADE` (1x).
    Unit,
    /// `MIL` (1,000x).
    Thousand,
    /// `MILHAO` / `MILHÃO` (1,000,000x).
    Million,
}

impl CurrencyScale {
    /// Parses CVM `ESCALA_MOEDA` (case- and accent-tolerant).
    #[must_use]
    pub fn parse_cvm(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("MIL") {
            Self::Thousand
        } else if trimmed.eq_ignore_ascii_case("MILHAO")
            || trimmed.eq_ignore_ascii_case("MILHÃO")
            || trimmed.eq_ignore_ascii_case("MILHOES")
            || trimmed.eq_ignore_ascii_case("MILHÕES")
        {
            Self::Million
        } else {
            Self::Unit
        }
    }

    /// Scalar multiplier converting raw `VL_CONTA` into currency units.
    #[must_use]
    pub const fn multiplier(self) -> f64 {
        match self {
            Self::Unit => 1.0,
            Self::Thousand => 1_000.0,
            Self::Million => 1_000_000.0,
        }
    }
}

/// Exercise ordering declared in CVM `ORDEM_EXERC`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FiscalOrder {
    /// `ÚLTIMO` / `ULTIMO` — the current reporting period of the filing.
    Last,
    /// `PENÚLTIMO` / `PENULTIMO` — the comparative prior period restated alongside the filing.
    Penultimate,
    /// Any other / unrecognized value.
    Other,
}

impl FiscalOrder {
    /// Parses CVM `ORDEM_EXERC` (accent- and case-tolerant).
    #[must_use]
    pub fn parse_cvm(raw: &str) -> Self {
        let t = raw.trim();
        if t.eq_ignore_ascii_case("ÚLTIMO") || t.eq_ignore_ascii_case("ULTIMO") {
            Self::Last
        } else if t.eq_ignore_ascii_case("PENÚLTIMO") || t.eq_ignore_ascii_case("PENULTIMO") {
            Self::Penultimate
        } else {
            Self::Other
        }
    }
}

/// Computes the exact SHA-256 digest (32 bytes) of raw archive/document bytes (Rule D5).
#[must_use]
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Formats a 32-byte SHA-256 digest as 64 lowercase hexadecimal characters.
#[must_use]
pub fn hex_encode(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in digest {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

/// Computes the exact lowercase hexadecimal SHA-256 digest of raw bytes (Rule D5).
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(&sha256_bytes(bytes))
}

/// Formats a CVM filing's `(DT_REFER, VERSAO)` into a unique canonical [`VintageId`]
/// (e.g. `2024-03-31.v1`).
///
/// Including `DT_REFER` ensures comparative (`PENÚLTIMO`) rows reported for the same
/// `DT_FIM_EXERC` across successive quarterly/annual filings never collide on `v1` (Rule D3).
pub fn vintage_id_from_filing(
    reference_date: Date,
    version: u32,
) -> Result<VintageId, ProviderError> {
    Ok(VintageId::new(format!("{reference_date}.v{version}"))?)
}

/// Derives a canonical [`VintageId`] from a filing-unique CVM document key
/// (`Protocolo_Entrega` for IPE, `ID_DOC` for FRE/FCA/index metadata) when present and
/// valid as a [`VintageId`], falling back to `<DT_REFER>.v<VERSAO>` when absent or empty
/// (Rule D3 / SPEC-0010 A1).
///
/// Using `Protocolo_Entrega` / `ID_DOC` avoids collisions when an issuer files multiple
/// documents (e.g. two Fatos Relevantes) on the same reference date with `VERSAO = 1`.
pub fn vintage_id_from_doc_key(
    doc_key: &str,
    reference_date: Date,
    version: u32,
) -> Result<VintageId, ProviderError> {
    let trimmed = doc_key.trim();
    if !trimmed.is_empty() && trimmed != "-" {
        if let Ok(id) = VintageId::new(trimmed) {
            return Ok(id);
        }
    }
    vintage_id_from_filing(reference_date, version)
}

/// Formats a standalone CVM `VERSAO` integer into `v{version}`.
///
/// Prefer [`vintage_id_from_filing`] for bitemporal storage rows so comparative
/// (`PENÚLTIMO`) disclosures from different `DT_REFER` filings keep distinct `vintage_id`s.
pub fn vintage_id_from_version(version: u32) -> Result<VintageId, ProviderError> {
    Ok(VintageId::new(format!("v{version}"))?)
}

/// Compares two CVM [`VintageId`]s (`<DT_REFER>.v<VERSAO>` or `v<VERSAO>`) by filing
/// reference date first and numeric `VERSAO` second, so `v10` sorts after `v2`.
#[must_use]
pub fn compare_cvm_vintage_ids(a: &VintageId, b: &VintageId) -> std::cmp::Ordering {
    fn split_key(s: &str) -> Option<(&str, u32)> {
        if let Some((prefix, ver)) = s.rsplit_once(".v") {
            return ver.parse::<u32>().ok().map(|n| (prefix, n));
        }
        if let Some(ver) = s.strip_prefix('v') {
            return ver.parse::<u32>().ok().map(|n| ("", n));
        }
        None
    }
    match (split_key(a.as_str()), split_key(b.as_str())) {
        (Some((pa, va)), Some((pb, vb))) => pa.cmp(pb).then_with(|| va.cmp(&vb)),
        _ => a.as_str().cmp(b.as_str()),
    }
}

/// Zero-allocation borrowed view of one DFP/ITR accounting statement row emitted while streaming.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CvmStatementRowRef<'a> {
    /// Source dataset (`Dfp` or `Itr`).
    pub dataset: CvmDataset,
    /// Validated canonical Brazilian CNPJ (`CNPJ_CIA`, Rule D1).
    pub cnpj: &'a Cnpj,
    /// Validated canonical CVM issuer code (`CD_CVM`, Rule D1).
    pub cvm_code: &'a CvmCode,
    /// Company legal name (`DENOM_CIA`), decoded from Windows-1252 to UTF-8.
    pub company_name: &'a str,
    /// Filing reference date (`DT_REFER`).
    pub reference_date: Date,
    /// Observation period end date (`DT_FIM_EXERC`, falling back to `DT_REFER`).
    pub observation_date: Date,
    /// Optional observation period start date (`DT_INI_EXERC`).
    pub period_start: Option<Date>,
    /// Filing receipt timestamp (`DT_RECEB` -> `known_at`, Rule D3).
    pub known_at: Timestamp,
    /// Optional explicit delivery date (`DT_ENTREGA`).
    pub delivery_date: Option<Date>,
    /// Filing revision number (`VERSAO`, e.g. `1`, `2`).
    pub version: u32,
    /// Statement group (`GRUPO_DFP`, e.g. `"DF Consolidado - Demonstração do Resultado"`).
    pub statement_group: &'a str,
    /// Reported currency (`MOEDA`, e.g. `"REAL"`).
    pub currency: &'a str,
    /// Monetary scale (`ESCALA_MOEDA`).
    pub currency_scale: CurrencyScale,
    /// Exercise ordering (`ORDEM_EXERC`: `Last` vs `Penultimate`).
    pub fiscal_order: FiscalOrder,
    /// Accounting line code (`CD_CONTA`, e.g. `"3.01"`).
    pub account_code: &'a str,
    /// Accounting line description (`DS_CONTA`), decoded from Windows-1252 to UTF-8.
    pub account_name: &'a str,
    /// Raw reported figure (`VL_CONTA`, in `currency_scale` units).
    pub value: f64,
    /// Unit-normalized figure (`value * currency_scale.multiplier()`).
    pub scaled_value: f64,
    /// Whether the line is a fixed CVM taxonomy account (`ST_CONTA_FIXA`).
    pub fixed_account: Option<bool>,
    /// Equity movement column (`COLUNA_DF`, non-empty on DMPL statements; empty otherwise).
    pub equity_column: &'a str,
}

impl CvmStatementRowRef<'_> {
    /// Materializes an owned [`CvmStatementRow`] carrying the archive SHA-256 digest.
    pub fn to_owned_row(&self, archive_sha256: [u8; 32]) -> Result<CvmStatementRow, ProviderError> {
        Ok(CvmStatementRow {
            dataset: self.dataset,
            cnpj: self.cnpj.clone(),
            cvm_code: self.cvm_code.clone(),
            company_name: self.company_name.to_owned(),
            reference_date: self.reference_date,
            observation_date: self.observation_date,
            period_start: self.period_start,
            known_at: self.known_at,
            delivery_date: self.delivery_date,
            version: self.version,
            vintage_id: vintage_id_from_filing(self.reference_date, self.version)?,
            statement_group: self.statement_group.to_owned(),
            currency: self.currency.to_owned(),
            currency_scale: self.currency_scale,
            fiscal_order: self.fiscal_order,
            account_code: self.account_code.to_owned(),
            account_name: self.account_name.to_owned(),
            value: self.value,
            scaled_value: self.scaled_value,
            fixed_account: self.fixed_account,
            equity_column: self.equity_column.to_owned(),
            archive_sha256,
        })
    }
}

/// Owned DFP/ITR accounting statement row with canonical identity and bitemporal provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct CvmStatementRow {
    /// Source dataset (`Dfp` or `Itr`).
    pub dataset: CvmDataset,
    /// Validated canonical Brazilian CNPJ (`CNPJ_CIA`).
    pub cnpj: Cnpj,
    /// Validated canonical CVM issuer code (`CD_CVM`).
    pub cvm_code: CvmCode,
    /// Company legal name (`DENOM_CIA`), UTF-8.
    pub company_name: String,
    /// Filing reference date (`DT_REFER`).
    pub reference_date: Date,
    /// Observation period end date (`DT_FIM_EXERC`).
    pub observation_date: Date,
    /// Optional observation period start date (`DT_INI_EXERC`).
    pub period_start: Option<Date>,
    /// Filing receipt timestamp (`DT_RECEB` -> `known_at`).
    pub known_at: Timestamp,
    /// Optional explicit delivery date (`DT_ENTREGA`).
    pub delivery_date: Option<Date>,
    /// Filing revision number (`VERSAO`).
    pub version: u32,
    /// Canonical vintage identifier (`<DT_REFER>.v<VERSAO>`, e.g. `2024-12-31.v1`).
    pub vintage_id: VintageId,
    /// Statement group (`GRUPO_DFP`).
    pub statement_group: String,
    /// Reported currency (`MOEDA`).
    pub currency: String,
    /// Monetary scale (`ESCALA_MOEDA`).
    pub currency_scale: CurrencyScale,
    /// Exercise ordering (`ORDEM_EXERC`).
    pub fiscal_order: FiscalOrder,
    /// Accounting line code (`CD_CONTA`).
    pub account_code: String,
    /// Accounting line description (`DS_CONTA`), UTF-8.
    pub account_name: String,
    /// Raw reported figure (`VL_CONTA`).
    pub value: f64,
    /// Unit-normalized figure (`value * currency_scale.multiplier()`).
    pub scaled_value: f64,
    /// Whether the account is fixed (`ST_CONTA_FIXA`).
    pub fixed_account: Option<bool>,
    /// Equity movement column (`COLUNA_DF`, non-empty on DMPL statements; empty otherwise).
    pub equity_column: String,
    /// SHA-256 digest of the source ZIP archive (Rule D5).
    pub archive_sha256: [u8; 32],
}

impl CvmStatementRow {
    /// Pure look-ahead guard: `known_at <= as_of`.
    #[must_use]
    pub fn is_visible_as_of(&self, as_of: Timestamp) -> bool {
        self.known_at <= as_of
    }
}

/// Zero-allocation borrowed view of one IPE document row emitted while streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CvmIpeDocumentRef<'a> {
    /// Validated canonical Brazilian CNPJ (`CNPJ_CIA` / `CNPJ_Companhia`).
    pub cnpj: &'a Cnpj,
    /// Validated canonical CVM issuer code (`CD_CVM` / `Codigo_CVM`).
    pub cvm_code: &'a CvmCode,
    /// Company legal name (`DENOM_CIA` / `Nome_Companhia`), UTF-8.
    pub company_name: &'a str,
    /// Reference date (`DT_REFER` / `Data_Referencia`).
    pub observation_date: Date,
    /// Filing receipt/delivery timestamp (`DT_RECEB` / `DT_ENTREGA` / `Data_Entrega` -> `known_at`).
    pub known_at: Timestamp,
    /// Filing delivery date (`DT_ENTREGA` / `Data_Entrega` / `DT_RECEB`).
    pub delivery_date: Date,
    /// Filing revision number (`VERSAO` / `Versao`).
    pub version: u32,
    /// Document category (`CATEGORIA` / `Categoria`, e.g. `"Dados Econômico-Financeiros"`).
    pub category: &'a str,
    /// Document type (`TIPO` / `Tipo`, e.g. `"Press-release"`).
    pub doc_type: &'a str,
    /// Document species (`ESPECIE` / `Especie`).
    pub species: &'a str,
    /// Document subject (`ASSUNTO` / `Assunto`).
    pub subject: &'a str,
    /// Presentation type (`Tipo_Apresentacao`, optional).
    pub presentation_type: &'a str,
    /// CVM delivery protocol (`Protocolo_Entrega`, optional).
    pub protocol: &'a str,
    /// Official CVM document download link (`LINK_DOC` / `Link_Download`).
    pub link_doc: &'a str,
}

impl CvmIpeDocumentRef<'_> {
    /// Materializes an owned [`CvmIpeDocument`] carrying the archive SHA-256 digest.
    pub fn to_owned_doc(&self, archive_sha256: [u8; 32]) -> Result<CvmIpeDocument, ProviderError> {
        Ok(CvmIpeDocument {
            cnpj: self.cnpj.clone(),
            cvm_code: self.cvm_code.clone(),
            company_name: self.company_name.to_owned(),
            observation_date: self.observation_date,
            known_at: self.known_at,
            delivery_date: self.delivery_date,
            version: self.version,
            vintage_id: vintage_id_from_doc_key(
                self.protocol,
                self.observation_date,
                self.version,
            )?,
            category: self.category.to_owned(),
            doc_type: self.doc_type.to_owned(),
            species: self.species.to_owned(),
            subject: self.subject.to_owned(),
            presentation_type: self.presentation_type.to_owned(),
            protocol: self.protocol.to_owned(),
            link_doc: self.link_doc.to_owned(),
            archive_sha256,
        })
    }
}

/// Owned IPE document entry (earnings releases, fatos relevantes, presentations).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CvmIpeDocument {
    /// Validated canonical Brazilian CNPJ.
    pub cnpj: Cnpj,
    /// Validated canonical CVM issuer code.
    pub cvm_code: CvmCode,
    /// Company legal name (UTF-8).
    pub company_name: String,
    /// Reference date (`DT_REFER`).
    pub observation_date: Date,
    /// Filing receipt timestamp (`known_at`).
    pub known_at: Timestamp,
    /// Filing delivery date.
    pub delivery_date: Date,
    /// Filing revision number (`VERSAO`).
    pub version: u32,
    /// Canonical vintage identifier (`Protocolo_Entrega` when present, else `<DT_REFER>.v<VERSAO>`).
    pub vintage_id: VintageId,
    /// Document category (`CATEGORIA`).
    pub category: String,
    /// Document type (`TIPO`).
    pub doc_type: String,
    /// Document species (`ESPECIE`).
    pub species: String,
    /// Document subject (`ASSUNTO`).
    pub subject: String,
    /// Presentation type (`Tipo_Apresentacao`).
    pub presentation_type: String,
    /// CVM delivery protocol (`Protocolo_Entrega`).
    pub protocol: String,
    /// Official CVM document URL (`LINK_DOC`) for downstream audit/XLSX/Docling pipeline.
    pub link_doc: String,
    /// SHA-256 digest of the source ZIP archive (Rule D5).
    pub archive_sha256: [u8; 32],
}

impl CvmIpeDocument {
    /// Pure look-ahead guard: `known_at <= as_of`.
    #[must_use]
    pub fn is_visible_as_of(&self, as_of: Timestamp) -> bool {
        self.known_at <= as_of
    }
}

/// Zero-allocation borrowed view of one FRE/FCA/DFP-index/ITR-index filing metadata row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CvmFilingMetaRef<'a> {
    /// Source dataset (`Fre`, `Fca`, `Dfp`, or `Itr`).
    pub dataset: CvmDataset,
    /// Validated canonical Brazilian CNPJ (`CNPJ_CIA`).
    pub cnpj: &'a Cnpj,
    /// Validated canonical CVM issuer code (`CD_CVM`).
    pub cvm_code: &'a CvmCode,
    /// Company legal name (`DENOM_CIA`), UTF-8.
    pub company_name: &'a str,
    /// Reference date (`DT_REFER`).
    pub observation_date: Date,
    /// Filing receipt timestamp (`DT_RECEB` -> `known_at`).
    pub known_at: Timestamp,
    /// Filing revision number (`VERSAO`).
    pub version: u32,
    /// Document category (`CATEG_DOC`, e.g. `"FRE"`, `"FCA"`, `"DFP"`).
    pub category: &'a str,
    /// CVM document identifier (`ID_DOC`).
    pub doc_id: &'a str,
    /// Official CVM filing download URL (`LINK_DOC`).
    pub link_doc: &'a str,
}

impl CvmFilingMetaRef<'_> {
    /// Materializes an owned [`CvmFilingMeta`] carrying the archive SHA-256 digest.
    pub fn to_owned_meta(&self, archive_sha256: [u8; 32]) -> Result<CvmFilingMeta, ProviderError> {
        Ok(CvmFilingMeta {
            dataset: self.dataset,
            cnpj: self.cnpj.clone(),
            cvm_code: self.cvm_code.clone(),
            company_name: self.company_name.to_owned(),
            observation_date: self.observation_date,
            known_at: self.known_at,
            version: self.version,
            vintage_id: vintage_id_from_doc_key(self.doc_id, self.observation_date, self.version)?,
            category: self.category.to_owned(),
            doc_id: self.doc_id.to_owned(),
            link_doc: self.link_doc.to_owned(),
            archive_sha256,
        })
    }
}

/// Owned filing metadata row for FRE, FCA, or DFP/ITR index files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CvmFilingMeta {
    /// Source dataset.
    pub dataset: CvmDataset,
    /// Validated canonical Brazilian CNPJ.
    pub cnpj: Cnpj,
    /// Validated canonical CVM issuer code.
    pub cvm_code: CvmCode,
    /// Company legal name (UTF-8).
    pub company_name: String,
    /// Reference date (`DT_REFER`).
    pub observation_date: Date,
    /// Filing receipt timestamp (`DT_RECEB` -> `known_at`).
    pub known_at: Timestamp,
    /// Filing revision number (`VERSAO`).
    pub version: u32,
    /// Canonical vintage identifier (`ID_DOC` when present, else `<DT_REFER>.v<VERSAO>`).
    pub vintage_id: VintageId,
    /// Document category (`CATEG_DOC`).
    pub category: String,
    /// Document ID (`ID_DOC`).
    pub doc_id: String,
    /// Official download URL (`LINK_DOC`).
    pub link_doc: String,
    /// SHA-256 digest of the source ZIP archive (Rule D5).
    pub archive_sha256: [u8; 32],
}

impl CvmFilingMeta {
    /// Pure look-ahead guard: `known_at <= as_of`.
    #[must_use]
    pub fn is_visible_as_of(&self, as_of: Timestamp) -> bool {
        self.known_at <= as_of
    }
}

/// Streaming parse statistics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CvmParseStats {
    /// Number of CSV entries read from the archive.
    pub files_read: usize,
    /// Total data rows parsed across CSV entries.
    pub rows_seen: u64,
    /// Rows passing filters and emitted to the caller.
    pub rows_emitted: u64,
    /// Rows excluded because `known_at > as_of_date`.
    pub rows_filtered_pit: u64,
}

/// Filter applied while streaming DFP/ITR statement rows.
#[derive(Debug, Clone, Default)]
pub struct CvmStatementFilter {
    /// Optional point-in-time knowledge cutoff (`known_at <= as_of_date`).
    pub as_of_date: Option<Timestamp>,
    /// Optional issuer CNPJ filter.
    pub cnpj: Option<Cnpj>,
    /// Optional issuer CVM code filter.
    pub cvm_code: Option<CvmCode>,
    /// Optional exact `CD_CONTA` filter (e.g. `"3.01"`).
    pub account_code: Option<String>,
    /// Optional `ORDEM_EXERC` filter (e.g. `Some(FiscalOrder::Last)`).
    pub fiscal_order: Option<FiscalOrder>,
    /// Inclusive lower bound on `observation_date`.
    pub start_observation: Option<Date>,
    /// Inclusive upper bound on `observation_date`.
    pub end_observation: Option<Date>,
}

impl CvmStatementFilter {
    /// Checks non-PIT predicates against a borrowed row.
    #[must_use]
    pub fn matches_attributes(&self, row: &CvmStatementRowRef<'_>) -> bool {
        self.cnpj.as_ref().is_none_or(|c| row.cnpj == c)
            && self.cvm_code.as_ref().is_none_or(|c| row.cvm_code == c)
            && self
                .account_code
                .as_deref()
                .is_none_or(|a| row.account_code == a)
            && self.fiscal_order.is_none_or(|o| row.fiscal_order == o)
            && self
                .start_observation
                .is_none_or(|s| row.observation_date >= s)
            && self
                .end_observation
                .is_none_or(|e| row.observation_date <= e)
    }
}

/// Filter applied while streaming IPE document rows.
#[derive(Debug, Clone, Default)]
pub struct CvmIpeFilter {
    /// Optional point-in-time knowledge cutoff (`known_at <= as_of_date`).
    pub as_of_date: Option<Timestamp>,
    /// Optional issuer CNPJ filter.
    pub cnpj: Option<Cnpj>,
    /// Optional issuer CVM code filter.
    pub cvm_code: Option<CvmCode>,
    /// Inclusive lower bound on `observation_date`.
    pub start_observation: Option<Date>,
    /// Inclusive upper bound on `observation_date`.
    pub end_observation: Option<Date>,
}

impl CvmIpeFilter {
    /// Checks non-PIT predicates against a borrowed row.
    #[must_use]
    pub fn matches_attributes(&self, row: &CvmIpeDocumentRef<'_>) -> bool {
        self.cnpj.as_ref().is_none_or(|c| row.cnpj == c)
            && self.cvm_code.as_ref().is_none_or(|c| row.cvm_code == c)
            && self
                .start_observation
                .is_none_or(|s| row.observation_date >= s)
            && self
                .end_observation
                .is_none_or(|e| row.observation_date <= e)
    }
}

/// Parsed DFP/ITR archive with immutable SHA-256 provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct CvmStatementArchive {
    /// Dataset parsed.
    pub dataset: CvmDataset,
    /// Raw archive SHA-256 digest (32 bytes).
    pub archive_sha256: [u8; 32],
    /// Raw archive SHA-256 lowercase hex digest (64 chars).
    pub archive_sha256_hex: String,
    /// Parsed statement rows.
    pub rows: Vec<CvmStatementRow>,
    /// Streaming statistics.
    pub stats: CvmParseStats,
}

/// Parsed IPE archive with immutable SHA-256 provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CvmIpeArchive {
    /// Raw archive SHA-256 digest (32 bytes).
    pub archive_sha256: [u8; 32],
    /// Raw archive SHA-256 lowercase hex digest (64 chars).
    pub archive_sha256_hex: String,
    /// Parsed IPE document rows.
    pub documents: Vec<CvmIpeDocument>,
    /// Streaming statistics.
    pub stats: CvmParseStats,
}

/// Parsed FRE/FCA/index metadata archive with immutable SHA-256 provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CvmFilingMetaArchive {
    /// Dataset parsed.
    pub dataset: CvmDataset,
    /// Raw archive SHA-256 digest (32 bytes).
    pub archive_sha256: [u8; 32],
    /// Raw archive SHA-256 lowercase hex digest (64 chars).
    pub archive_sha256_hex: String,
    /// Parsed filing metadata rows.
    pub filings: Vec<CvmFilingMeta>,
    /// Streaming statistics.
    pub stats: CvmParseStats,
}

/// Raw downloaded CVM ZIP archive with its precomputed SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CvmRawArchive {
    /// Dataset downloaded.
    pub dataset: CvmDataset,
    /// Archive year.
    pub year: i32,
    /// Raw ZIP bytes.
    pub bytes: Vec<u8>,
    /// Exact SHA-256 digest of `bytes`.
    pub archive_sha256: [u8; 32],
    /// Lowercase hexadecimal SHA-256 digest of `bytes`.
    pub archive_sha256_hex: String,
}

/// Derives `(consolidation_code, statement_code)` from a CVM `GRUPO_DFP` / `GRUPO_ITR`
/// header (e.g. `"DF Consolidado - Demonstração do Resultado"` -> `("con", "dre")`,
/// `"DF Individual - Demonstração do Fluxo de Caixa (Método Indireto)"` -> `("ind", "dfc_mi")`).
#[must_use]
pub fn statement_group_codes(group: &str) -> (&'static str, &'static str) {
    let lower = group.to_ascii_lowercase();
    let cons = if lower.contains("consolidado") {
        "con"
    } else if lower.contains("individual") {
        "ind"
    } else {
        "oth"
    };
    let stmt = if lower.contains("ativo") && lower.contains("balan") {
        "bpa"
    } else if lower.contains("passivo") && lower.contains("balan") {
        "bpp"
    } else if lower.contains("resultado abrangente") {
        "dra"
    } else if lower.contains("resultado") {
        "dre"
    } else if lower.contains("fluxo de caixa") && lower.contains("indireto") {
        "dfc_mi"
    } else if lower.contains("fluxo de caixa") && lower.contains("direto") {
        "dfc_md"
    } else if lower.contains("fluxo de caixa") {
        "dfc"
    } else if lower.contains("valor adicionado") {
        "dva"
    } else if lower.contains("muta") && lower.contains("patrim") {
        "dmpl"
    } else {
        "oth"
    };
    (cons, stmt)
}

/// Derives a duration class (`I`, `3M`, `6M`, `9M`, `12M`, or `D<days>`) from
/// `DT_INI_EXERC` -> `DT_FIM_EXERC` so 3-month quarterly and year-to-date ITR rows
/// ending on the same date never share a canonical `SeriesId`.
#[must_use]
pub fn statement_period_code(start: Option<Date>, end: Date) -> String {
    let Some(s) = start else {
        return "I".to_owned();
    };
    let start_days = crate::official::common::days_from_civil(
        i32::from(s.year()),
        s.month() as u32,
        s.day() as u32,
    );
    let end_days = crate::official::common::days_from_civil(
        i32::from(end.year()),
        end.month() as u32,
        end.day() as u32,
    );
    let days = (end_days - start_days + 1).max(0);
    match days {
        84..=98 => "3M".to_owned(),
        175..=190 => "6M".to_owned(),
        266..=285 => "9M".to_owned(),
        357..=373 => "12M".to_owned(),
        d => format!("D{d}"),
    }
}

/// Builds a unique, collision-free canonical [`SeriesId`] for one CVM DFP/ITR row.
///
/// Format: `cvm.<dataset>.<cvm_code>.<cons>.<stmt>.<account>.<period>[.<col_hash>]`
/// where `<cons>` is `con`/`ind`/`oth`, `<stmt>` distinguishes `bpa`/`bpp`/`dre`/`dra`/
/// `dfc_md`/`dfc_mi`/`dva`/`dmpl`, `<period>` separates 3M vs 9M YTD vs 12M vs instant,
/// and `<col_hash>` disambiguates DMPL `COLUNA_DF` columns when present.
pub fn canonical_statement_series_id(
    dataset: CvmDataset,
    cvm_code: &CvmCode,
    statement_group: &str,
    account_code: &str,
    period_start: Option<Date>,
    observation_date: Date,
    equity_column: &str,
) -> Result<sentinel_core::SeriesId, ProviderError> {
    let (cons, stmt) = statement_group_codes(statement_group);
    let period = statement_period_code(period_start, observation_date);
    let col_suffix = if equity_column.trim().is_empty() {
        String::new()
    } else {
        let digest = sha256_bytes(equity_column.trim().as_bytes());
        format!(
            ".c{:02x}{:02x}{:02x}{:02x}",
            digest[0], digest[1], digest[2], digest[3]
        )
    };
    let raw = format!(
        "cvm.{}.{}.{}.{}.{}.{}{}",
        dataset.as_str(),
        cvm_code,
        cons,
        stmt,
        account_code,
        period,
        col_suffix
    );
    if raw.len() <= 128 {
        return Ok(sentinel_core::SeriesId::new(raw)?);
    }
    let digest = sha256_bytes(raw.as_bytes());
    let compact = format!(
        "cvm.{}.{}.{}.{}.h{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}.{}",
        dataset.as_str(),
        cvm_code,
        cons,
        stmt,
        digest[0],
        digest[1],
        digest[2],
        digest[3],
        digest[4],
        digest[5],
        period
    );
    Ok(sentinel_core::SeriesId::new(compact)?)
}

type PitStatementKey<'a> = (
    &'a str,
    &'a str,
    &'a str,
    Option<Date>,
    Date,
    FiscalOrder,
    &'a str,
);

/// Pure bitemporal point-in-time selector for DFP/ITR statements (Rule D3).
///
/// Keeps only rows with `known_at <= as_of`, then per
/// `(cnpj, statement_group, account_code, period_start, observation_date, fiscal_order, equity_column)`
/// selects the latest visible vintage ordered by `(known_at, version)` so later restatements
/// (`VERSAO = 2`) never leak into earlier `as_of` queries while 3M vs YTD and DMPL columns
/// remain distinct.
///
/// **Official CVM archive limitation (PIT gap):** CVM Dados Abertos ZIP files keep only the
/// **latest** revision (`VERSAO`) of each filing. If a period was restated *after* `as_of`,
/// the superseded revision (`VERSAO = 1`) is absent from the current official ZIP, so a
/// strict `known_at <= as_of` query returns **no row** for that restated period (an explicit
/// PIT gap rather than fabricating or leaking the later revision) unless earlier snapshots
/// were captured into local bitemporal storage before the restatement.
#[must_use]
pub fn select_pit_statements(rows: &[CvmStatementRow], as_of: Timestamp) -> Vec<&CvmStatementRow> {
    let mut best: BTreeMap<PitStatementKey<'_>, &CvmStatementRow> = BTreeMap::new();
    for row in rows {
        if !row.is_visible_as_of(as_of) {
            continue;
        }
        let key = (
            row.cnpj.as_str(),
            row.statement_group.as_str(),
            row.account_code.as_str(),
            row.period_start,
            row.observation_date,
            row.fiscal_order,
            row.equity_column.as_str(),
        );
        match best.get(&key) {
            Some(existing)
                if (existing.known_at, existing.version) > (row.known_at, row.version) => {}
            _ => {
                best.insert(key, row);
            }
        }
    }
    best.into_values().collect()
}

/// Pure bitemporal point-in-time selector for IPE documents (Rule D3).
///
/// Filters to `known_at <= as_of` and deduplicates revisions per
/// `(cnpj, observation_date, category, doc_type, subject)` by greatest `(known_at, version)`.
#[must_use]
pub fn select_pit_ipe_documents(docs: &[CvmIpeDocument], as_of: Timestamp) -> Vec<&CvmIpeDocument> {
    let mut best: BTreeMap<(&str, Date, &str, &str, &str), &CvmIpeDocument> = BTreeMap::new();
    for doc in docs {
        if !doc.is_visible_as_of(as_of) {
            continue;
        }
        let key = (
            doc.cnpj.as_str(),
            doc.observation_date,
            doc.category.as_str(),
            doc.doc_type.as_str(),
            doc.subject.as_str(),
        );
        match best.get(&key) {
            Some(existing)
                if (existing.known_at, existing.version) > (doc.known_at, doc.version) => {}
            _ => {
                best.insert(key, doc);
            }
        }
    }
    best.into_values().collect()
}

/// Pure bitemporal point-in-time selector for FRE/FCA/index filing metadata (Rule D3).
///
/// Filters to `known_at <= as_of` and per `(cnpj, observation_date, category)` keeps the
/// latest visible vintage by `(known_at, version)`.
#[must_use]
pub fn select_pit_filing_meta(filings: &[CvmFilingMeta], as_of: Timestamp) -> Vec<&CvmFilingMeta> {
    let mut best: BTreeMap<(&str, Date, &str), &CvmFilingMeta> = BTreeMap::new();
    for filing in filings {
        if !filing.is_visible_as_of(as_of) {
            continue;
        }
        let key = (
            filing.cnpj.as_str(),
            filing.observation_date,
            filing.category.as_str(),
        );
        match best.get(&key) {
            Some(existing)
                if (existing.known_at, existing.version) > (filing.known_at, filing.version) => {}
            _ => {
                best.insert(key, filing);
            }
        }
    }
    best.into_values().collect()
}
