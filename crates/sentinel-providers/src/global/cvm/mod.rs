//! CVM Dados Abertos connector (`dados.cvm.gov.br`, SPEC-0010 §4.4).
//!
//! Supports official Brazilian regulatory filing ZIP/CSV datasets:
//! - **DFP** (annual financial statements, since 2010)
//! - **ITR** (quarterly financial statements, since 2011)
//! - **FRE** (Formulário de Referência)
//! - **FCA** (Formulário Cadastral)
//! - **IPE** (earnings releases, fatos relevantes, presentations, `LINK_DOC` URLs)
//!
//! # Rules enforced
//! - **D1 (Canonical Identity):** Every `CNPJ_CIA` is validated into [`sentinel_core::Cnpj`]
//!   and every `CD_CVM` into [`sentinel_core::CvmCode`] at ingestion.
//! - **D3 (Bitemporal PIT):** `DT_RECEB` maps to `known_at` (date-only -> start of
//!   `DT_RECEB + 1` in `America/Sao_Paulo`; local wall-clock -> `America/Sao_Paulo` via
//!   `jiff`), `DT_FIM_EXERC` (or `DT_REFER`) maps to `observation_date`, and `vintage_id`
//!   uniquely identifies each filing (`<DT_REFER>.v<VERSAO>` for DFP/ITR statements,
//!   `Protocolo_Entrega` for IPE, and `ID_DOC` for FRE/FCA/index metadata when present,
//!   falling back to `<DT_REFER>.v<VERSAO>`). Strict `known_at <= as_of_date` filtering
//!   excludes revisions filed after the cutoff.
//!   **Official CVM archive limitation (PIT gap):** CVM Dados Abertos ZIP archives retain only
//!   the **latest** revision (`VERSAO`) of each filing. When an issuer restates a historical
//!   period *after* `as_of_date`, the superseded revision (`VERSAO = 1`) is absent from the
//!   current official ZIP, so a strict `known_at <= as_of_date` query yields **no row** (an
//!   explicit PIT gap) rather than leaking the later revision or fabricating the prior figure;
//!   continuous historical PIT across restatements requires capturing earlier archives into
//!   local bitemporal storage prior to restatement.
//! - **License:** ODbL 1.0 (Portal Dados Abertos CVM).
//! - **D4 / D5 (Streaming & Provenance):** ZIP archives are decompressed and decoded from
//!   ISO-8859-1 / Windows-1252 via [`encoding_rs::WINDOWS_1252`] row-by-row with bounded memory
//!   (`< 32 MB`), and every archive carries its exact SHA-256 digest (`snapshot_sha256`).
//! - **FCA cadastral sections ([`fca`]):** streaming parsers for the `geral`, `endereco` and
//!   `valor_mobiliario` CSVs of `fca_cia_aberta_YYYY.zip` and the pure B3 ticker → CNPJ link
//!   [`link_ticker_to_issuer`] (vertical slice 2; layout verified against the real archives).
//! - **S2 / S5 (Hygiene):** Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held
//!   across `.await` in production code.

pub mod fca;
pub mod fre;
pub mod funds;
pub mod parser;
pub mod types;

use std::sync::Arc;

use arrow::array::{
    ArrayRef, Date32Array, FixedSizeBinaryBuilder, StringArray, TimestampNanosecondArray,
};
use arrow::datatypes::{DataType, Field, Schema, TimeUnit};
use arrow::record_batch::RecordBatch;
use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    AnalyticalBatch, Cnpj, CoreError, CvmCode, DataHubTopic, DataProvider, EntityResolver,
    MacroObservation, ProviderId, ProviderManifest, ProviderOutput, ProviderRequest, SeriesId,
};

pub use self::fca::{
    link_ticker_to_issuer, parse_fca_zip, FcaAddress, FcaArchive, FcaFiling, FcaFilter, FcaGeneral,
    FcaParseStats, FcaProfile, FcaSection, FcaSecurity, IssuerLink, LinkError,
};
pub use self::parser::{
    for_each_filing_meta_row_csv, for_each_filing_meta_row_zip, for_each_ipe_row_csv,
    for_each_ipe_row_zip, for_each_statement_row_csv, for_each_statement_row_zip, parse_cvm_date,
    parse_cvm_timestamp, parse_filing_meta_zip, parse_ipe_zip, parse_statement_zip,
    MetaReceiptIndex,
};
pub use self::types::{
    canonical_statement_series_id, compare_cvm_vintage_ids, hex_encode, select_pit_filing_meta,
    select_pit_ipe_documents, select_pit_statements, sha256_bytes, sha256_hex,
    statement_group_codes, statement_period_code, vintage_id_from_doc_key, vintage_id_from_filing,
    vintage_id_from_version, CurrencyScale, CvmDataset, CvmFilingMeta, CvmFilingMetaArchive,
    CvmFilingMetaRef, CvmIpeArchive, CvmIpeDocument, CvmIpeDocumentRef, CvmIpeFilter,
    CvmParseStats, CvmRawArchive, CvmStatementArchive, CvmStatementFilter, CvmStatementRow,
    CvmStatementRowRef, FiscalOrder,
};

use self::types::PROVIDER;
use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::manifest::parse_manifest;
use crate::official::common::{days_from_civil, provider_id, timestamp_date};

/// Embedded declarative `provider.toml` manifest for CVM Dados Abertos.
pub const CVM_TOML: &str = include_str!("provider.toml");

/// Official public root URL for CVM Dados Abertos company filings.
pub const DEFAULT_BASE_URL: &str = "https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/";

/// Vendor-native query derived from a canonical [`ProviderRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CvmQuery {
    /// Originating canonical series identifier (e.g. `cvm.dfp.9512.3.01` or `cvm.ipe.2025`).
    pub series_id: SeriesId,
    /// Target CVM dataset (`dfp`, `itr`, `fre`, `fca`, `ipe`).
    pub dataset: CvmDataset,
    /// Calendar year of the ZIP archive to download.
    pub year: i32,
    /// Optional canonical CNPJ issuer filter.
    pub cnpj: Option<Cnpj>,
    /// Optional canonical CVM code issuer filter.
    pub cvm_code: Option<CvmCode>,
    /// Optional exact `CD_CONTA` filter (for DFP/ITR).
    pub account_code: Option<String>,
    /// Inclusive observation-date lower bound.
    pub start: Option<Date>,
    /// Inclusive observation-date upper bound.
    pub end: Option<Date>,
    /// Mandatory point-in-time knowledge cutoff (`known_at <= as_of`).
    pub as_of: Timestamp,
}

/// Raw ZIP/CSV archive payload returned by `extract_raw`.
#[derive(Debug, Clone)]
pub struct CvmPayload {
    /// Raw downloaded archive bytes.
    pub bytes: Vec<u8>,
    /// Exact SHA-256 digest of `bytes` (Rule D5).
    pub archive_sha256: [u8; 32],
    /// Originating query.
    pub query: CvmQuery,
}

/// CVM Dados Abertos provider (`dados.cvm.gov.br`, free, redistributable, PIT-aware).
#[derive(Debug, Clone)]
pub struct CvmDadosAbertos {
    manifest: ProviderManifest,
    id: ProviderId,
    gateway: Arc<HttpGateway>,
    base_url: String,
}

impl CvmDadosAbertos {
    /// Connector with the bundled manifest and official `dados.cvm.gov.br` root URL.
    pub fn new(gateway: Arc<HttpGateway>) -> Result<Self, ProviderError> {
        Self::with_base_url(gateway, DEFAULT_BASE_URL)
    }

    /// Connector with a custom base URL (tests / mirrors).
    pub fn with_base_url(gateway: Arc<HttpGateway>, base_url: &str) -> Result<Self, ProviderError> {
        Ok(Self {
            manifest: parse_manifest(CVM_TOML)?,
            id: provider_id(PROVIDER)?,
            gateway,
            base_url: base_url.to_owned(),
        })
    }

    /// Downloads a raw CVM dataset ZIP archive through the rate-limited [`HttpGateway`]
    /// and computes its SHA-256 audit digest.
    pub async fn fetch_archive(
        &self,
        dataset: CvmDataset,
        year: i32,
    ) -> Result<CvmRawArchive, ProviderError> {
        let url = dataset.archive_url(&self.base_url, year);
        let req = GatewayRequest::new(PROVIDER, &url)?;
        let resp = self.gateway.get(&req).await?;
        let archive_sha256 = sha256_bytes(&resp.body);
        Ok(CvmRawArchive {
            dataset,
            year,
            bytes: resp.body,
            archive_sha256,
            archive_sha256_hex: hex_encode(&archive_sha256),
        })
    }

    /// Downloads and streams a DFP/ITR ZIP archive into filtered [`CvmStatementArchive`].
    pub async fn fetch_statements(
        &self,
        dataset: CvmDataset,
        year: i32,
        filter: &CvmStatementFilter,
    ) -> Result<CvmStatementArchive, ProviderError> {
        if !dataset.is_financial_statement() {
            return Err(ProviderError::Unsupported(format!(
                "dataset `{dataset}` is not a financial statement dataset (use dfp or itr)"
            )));
        }
        let raw = self.fetch_archive(dataset, year).await?;
        parse_statement_zip(dataset, &raw.bytes, filter)
    }

    /// Downloads and streams an IPE ZIP archive into filtered [`CvmIpeArchive`].
    pub async fn fetch_ipe(
        &self,
        year: i32,
        filter: &CvmIpeFilter,
    ) -> Result<CvmIpeArchive, ProviderError> {
        let raw = self.fetch_archive(CvmDataset::Ipe, year).await?;
        parse_ipe_zip(&raw.bytes, filter)
    }

    /// Downloads and streams a FRE/FCA/index ZIP archive into [`CvmFilingMetaArchive`].
    pub async fn fetch_filing_meta(
        &self,
        dataset: CvmDataset,
        year: i32,
        as_of: Option<Timestamp>,
    ) -> Result<CvmFilingMetaArchive, ProviderError> {
        let raw = self.fetch_archive(dataset, year).await?;
        parse_filing_meta_zip(dataset, &raw.bytes, as_of, None, None)
    }
}

fn resolve_query_year(req: &ProviderRequest) -> Result<i32, ProviderError> {
    let as_of_year = i32::from(timestamp_date(req.as_of_date)?.year());
    match (req.start, req.end) {
        (Some(s), Some(e)) if s.year() != e.year() => Err(ProviderError::Unsupported(format!(
            "CVM archive windows must stay within one calendar year ({s}..{e}); request each year separately"
        ))),
        (Some(s), _) => Ok(i32::from(s.year())),
        (None, Some(e)) => Ok(i32::from(e.year())),
        (None, None) => Ok(as_of_year),
    }
}

/// Parses a canonical CVM `SeriesId`:
/// - `cvm.<dataset>`
/// - `cvm.<dataset>.<YYYY>`
/// - `cvm.<dataset>.<cvm_code_or_cnpj>`
/// - `cvm.<dataset>.<cvm_code_or_cnpj>.<account_code>`
fn parse_cvm_series_query(req: &ProviderRequest) -> Result<CvmQuery, ProviderError> {
    let DataHubTopic::MacroPit(series_id) = &req.topic else {
        return Err(ProviderError::Unsupported(
            "cvm_dados_abertos serves macro:pit:cvm.<dataset>... topics only".into(),
        ));
    };

    let rest = series_id.as_str().strip_prefix("cvm.").ok_or_else(|| {
        ProviderError::Unsupported(format!(
            "unknown CVM series `{series_id}` (expected `cvm.*`)"
        ))
    })?;

    let mut parts = rest.splitn(3, '.');
    let ds_str = parts.next().unwrap_or("");
    let dataset: CvmDataset = ds_str.parse()?;

    let second = parts.next();
    let third = parts.next();

    let mut explicit_year: Option<i32> = None;
    let mut cnpj: Option<Cnpj> = None;
    let mut cvm_code: Option<CvmCode> = None;
    let mut account_code: Option<String> = None;

    match (second, third) {
        (None, _) => {}
        (Some(seg), None) => {
            if seg.len() == 4 && seg.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(y) = seg.parse::<i32>() {
                    if (1990..=2100).contains(&y) {
                        explicit_year = Some(y);
                    }
                }
            }
            if explicit_year.is_none() {
                parse_issuer_segment(seg, &mut cnpj, &mut cvm_code)?;
            }
        }
        (Some(seg), Some(acct)) => {
            if acct.is_empty() {
                return Err(ProviderError::Unsupported(format!(
                    "empty account code in CVM series `{series_id}`"
                )));
            }
            parse_issuer_segment(seg, &mut cnpj, &mut cvm_code)?;
            account_code = Some(acct.to_owned());
        }
    }

    let year = match explicit_year {
        Some(y) => y,
        None => resolve_query_year(req)?,
    };

    Ok(CvmQuery {
        series_id: series_id.clone(),
        dataset,
        year,
        cnpj,
        cvm_code,
        account_code,
        start: req.start,
        end: req.end,
        as_of: req.as_of_date,
    })
}

fn parse_issuer_segment(
    seg: &str,
    cnpj: &mut Option<Cnpj>,
    cvm_code: &mut Option<CvmCode>,
) -> Result<(), ProviderError> {
    if seg.len() == 14 {
        *cnpj = Some(Cnpj::parse(seg).map_err(|e| {
            ProviderError::Unsupported(format!("invalid CNPJ segment `{seg}`: {e}"))
        })?);
        Ok(())
    } else if !seg.is_empty() && seg.len() <= 6 && seg.bytes().all(|b| b.is_ascii_digit()) {
        *cvm_code = Some(CvmCode::parse(seg).map_err(|e| {
            ProviderError::Unsupported(format!("invalid CVM code segment `{seg}`: {e}"))
        })?);
        Ok(())
    } else {
        Err(ProviderError::Unsupported(format!(
            "unrecognized CVM selector `{seg}` (expected 4-digit year, 1-6 digit CVM code, or 14-char CNPJ)"
        )))
    }
}

fn date_to_epoch_days_i32(d: Date) -> Result<i32, ProviderError> {
    let days = days_from_civil(i32::from(d.year()), d.month() as u32, d.day() as u32);
    i32::try_from(days)
        .map_err(|_| ProviderError::parse(PROVIDER, format!("date {d} out of Date32 range")))
}

fn timestamp_to_ns_i64(ts: Timestamp) -> Result<i64, ProviderError> {
    i64::try_from(ts.as_nanosecond())
        .map_err(|_| ProviderError::parse(PROVIDER, "timestamp overflows i64 nanoseconds"))
}

fn build_ipe_arrow_batch(archive: &CvmIpeArchive) -> Result<AnalyticalBatch, ProviderError> {
    let n = archive.documents.len();
    let schema = Arc::new(Schema::new(vec![
        Field::new("cnpj", DataType::Utf8, false),
        Field::new("cvm_code", DataType::Utf8, false),
        Field::new("company_name", DataType::Utf8, false),
        Field::new("observation_date", DataType::Date32, false),
        Field::new(
            "known_at",
            DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into())),
            false,
        ),
        Field::new("vintage_id", DataType::Utf8, false),
        Field::new("category", DataType::Utf8, false),
        Field::new("doc_type", DataType::Utf8, false),
        Field::new("species", DataType::Utf8, false),
        Field::new("subject", DataType::Utf8, false),
        Field::new("link_doc", DataType::Utf8, false),
        Field::new("archive_sha256", DataType::FixedSizeBinary(32), false),
    ]));

    let mut cnpjs = Vec::with_capacity(n);
    let mut cvm_codes = Vec::with_capacity(n);
    let mut names = Vec::with_capacity(n);
    let mut obs_dates = Vec::with_capacity(n);
    let mut known_ats = Vec::with_capacity(n);
    let mut vintages = Vec::with_capacity(n);
    let mut categories = Vec::with_capacity(n);
    let mut doc_types = Vec::with_capacity(n);
    let mut species = Vec::with_capacity(n);
    let mut subjects = Vec::with_capacity(n);
    let mut links = Vec::with_capacity(n);
    let mut sha_builder = FixedSizeBinaryBuilder::with_capacity(n, 32);

    for doc in &archive.documents {
        cnpjs.push(doc.cnpj.as_str());
        cvm_codes.push(doc.cvm_code.as_str());
        names.push(doc.company_name.as_str());
        obs_dates.push(date_to_epoch_days_i32(doc.observation_date)?);
        known_ats.push(timestamp_to_ns_i64(doc.known_at)?);
        vintages.push(doc.vintage_id.as_str());
        categories.push(doc.category.as_str());
        doc_types.push(doc.doc_type.as_str());
        species.push(doc.species.as_str());
        subjects.push(doc.subject.as_str());
        links.push(doc.link_doc.as_str());
        sha_builder
            .append_value(doc.archive_sha256)
            .map_err(|e| ProviderError::parse(PROVIDER, format!("arrow sha256 error: {e}")))?;
    }

    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(cnpjs)),
        Arc::new(StringArray::from(cvm_codes)),
        Arc::new(StringArray::from(names)),
        Arc::new(Date32Array::from(obs_dates)),
        Arc::new(TimestampNanosecondArray::from(known_ats).with_timezone("UTC")),
        Arc::new(StringArray::from(vintages)),
        Arc::new(StringArray::from(categories)),
        Arc::new(StringArray::from(doc_types)),
        Arc::new(StringArray::from(species)),
        Arc::new(StringArray::from(subjects)),
        Arc::new(StringArray::from(links)),
        Arc::new(sha_builder.finish()),
    ];

    let batch = RecordBatch::try_new(schema, columns)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("arrow IPE batch error: {e}")))?;
    Ok(AnalyticalBatch::new(batch))
}

fn build_meta_arrow_batch(
    archive: &CvmFilingMetaArchive,
) -> Result<AnalyticalBatch, ProviderError> {
    let n = archive.filings.len();
    let schema = Arc::new(Schema::new(vec![
        Field::new("cnpj", DataType::Utf8, false),
        Field::new("cvm_code", DataType::Utf8, false),
        Field::new("company_name", DataType::Utf8, false),
        Field::new("observation_date", DataType::Date32, false),
        Field::new(
            "known_at",
            DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into())),
            false,
        ),
        Field::new("vintage_id", DataType::Utf8, false),
        Field::new("category", DataType::Utf8, false),
        Field::new("doc_id", DataType::Utf8, false),
        Field::new("link_doc", DataType::Utf8, false),
        Field::new("archive_sha256", DataType::FixedSizeBinary(32), false),
    ]));

    let mut cnpjs = Vec::with_capacity(n);
    let mut cvm_codes = Vec::with_capacity(n);
    let mut names = Vec::with_capacity(n);
    let mut obs_dates = Vec::with_capacity(n);
    let mut known_ats = Vec::with_capacity(n);
    let mut vintages = Vec::with_capacity(n);
    let mut categories = Vec::with_capacity(n);
    let mut doc_ids = Vec::with_capacity(n);
    let mut links = Vec::with_capacity(n);
    let mut sha_builder = FixedSizeBinaryBuilder::with_capacity(n, 32);

    for filing in &archive.filings {
        cnpjs.push(filing.cnpj.as_str());
        cvm_codes.push(filing.cvm_code.as_str());
        names.push(filing.company_name.as_str());
        obs_dates.push(date_to_epoch_days_i32(filing.observation_date)?);
        known_ats.push(timestamp_to_ns_i64(filing.known_at)?);
        vintages.push(filing.vintage_id.as_str());
        categories.push(filing.category.as_str());
        doc_ids.push(filing.doc_id.as_str());
        links.push(filing.link_doc.as_str());
        sha_builder
            .append_value(filing.archive_sha256)
            .map_err(|e| ProviderError::parse(PROVIDER, format!("arrow sha256 error: {e}")))?;
    }

    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(cnpjs)),
        Arc::new(StringArray::from(cvm_codes)),
        Arc::new(StringArray::from(names)),
        Arc::new(Date32Array::from(obs_dates)),
        Arc::new(TimestampNanosecondArray::from(known_ats).with_timezone("UTC")),
        Arc::new(StringArray::from(vintages)),
        Arc::new(StringArray::from(categories)),
        Arc::new(StringArray::from(doc_ids)),
        Arc::new(StringArray::from(links)),
        Arc::new(sha_builder.finish()),
    ];

    let batch = RecordBatch::try_new(schema, columns)
        .map_err(|e| ProviderError::parse(PROVIDER, format!("arrow meta batch error: {e}")))?;
    Ok(AnalyticalBatch::new(batch))
}

impl DataProvider for CvmDadosAbertos {
    type VendorQuery = CvmQuery;
    type RawPayload = CvmPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        Ok(parse_cvm_series_query(req)?)
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let url = query.dataset.archive_url(&self.base_url, query.year);
        let request = GatewayRequest::new(PROVIDER, &url)?;
        let resp = self.gateway.get(&request).await?;
        let archive_sha256 = sha256_bytes(&resp.body);
        Ok(CvmPayload {
            bytes: resp.body,
            archive_sha256,
            query: query.clone(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        _resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let q = &raw.query;
        match q.dataset {
            CvmDataset::Dfp | CvmDataset::Itr => {
                let filter = CvmStatementFilter {
                    as_of_date: Some(q.as_of),
                    cnpj: q.cnpj.clone(),
                    cvm_code: q.cvm_code.clone(),
                    account_code: q.account_code.clone(),
                    fiscal_order: None,
                    start_observation: q.start,
                    end_observation: q.end,
                };
                let mut observations = Vec::new();
                for_each_statement_row_zip(q.dataset, &raw.bytes, |row| {
                    if row.known_at > q.as_of {
                        return Ok(());
                    }
                    if !filter.matches_attributes(row) {
                        return Ok(());
                    }
                    // Always emit the disambiguated canonical SeriesId encoding consolidation
                    // (`con`/`ind`), statement (`dre`/`dfc_md`/`dfc_mi`/`dmpl`/...), period
                    // class (`3M`/`9M`/`12M`/`I`), and optional DMPL column so distinct rows
                    // sharing `(CD_CONTA, DT_FIM_EXERC, VERSAO)` never collide (Rules D1/D3).
                    let series_id = canonical_statement_series_id(
                        q.dataset,
                        row.cvm_code,
                        row.statement_group,
                        row.account_code,
                        row.period_start,
                        row.observation_date,
                        row.equity_column,
                    )?;
                    observations.push(MacroObservation {
                        series_id,
                        observation_date: row.observation_date,
                        known_at: row.known_at,
                        realtime_end: None,
                        vintage_id: vintage_id_from_filing(row.reference_date, row.version)?,
                        value: row.scaled_value,
                        is_preliminary: false,
                        source_provider: self.id.clone(),
                        snapshot_sha256: Some(raw.archive_sha256),
                    });
                    Ok(())
                })?;
                Ok(ProviderOutput::MacroObservations(observations))
            }
            CvmDataset::Ipe => {
                let filter = CvmIpeFilter {
                    as_of_date: Some(q.as_of),
                    cnpj: q.cnpj.clone(),
                    cvm_code: q.cvm_code.clone(),
                    start_observation: q.start,
                    end_observation: q.end,
                };
                let archive = parse_ipe_zip(&raw.bytes, &filter)?;
                let batch = build_ipe_arrow_batch(&archive)?;
                Ok(ProviderOutput::Analytical(batch))
            }
            CvmDataset::Fre | CvmDataset::Fca => {
                let mut archive =
                    parse_filing_meta_zip(q.dataset, &raw.bytes, Some(q.as_of), q.start, q.end)?;
                if q.cnpj.is_some() || q.cvm_code.is_some() {
                    archive.filings.retain(|f| {
                        q.cnpj.as_ref().is_none_or(|c| &f.cnpj == c)
                            && q.cvm_code.as_ref().is_none_or(|c| &f.cvm_code == c)
                    });
                }
                let batch = build_meta_arrow_batch(&archive)?;
                Ok(ProviderOutput::Analytical(batch))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use sentinel_core::{AssetClass, Protocol, RateLimitKind};

    use super::*;

    #[test]
    fn manifest_toml_parses_strictly() {
        let m = ProviderManifest::from_toml_str(CVM_TOML).unwrap();
        assert_eq!(m.id.as_str(), "cvm_dados_abertos");
        assert_eq!(m.region, "BR");
        assert_eq!(m.asset_classes, vec![AssetClass::Eq, AssetClass::Bnd]);
        assert_eq!(m.protocols, vec![Protocol::Rest, Protocol::PositionalFile]);
        assert!(m.pit_vintages);
        assert!(!m.byok_required);
        assert!(m.commercial_redistribution_allowed);
        assert_eq!(
            m.contract_tests,
            vec!["tests/cvm_dados_abertos_contract.rs".to_owned()]
        );
        assert_eq!(m.rate_limit.kind, RateLimitKind::TokenBucket);
    }

    #[test]
    fn dataset_archive_urls_follow_official_cvm_layout() {
        assert_eq!(
            CvmDataset::Dfp.archive_url(DEFAULT_BASE_URL, 2025),
            "https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/DFP/DADOS/dfp_cia_aberta_2025.zip"
        );
        assert_eq!(
            CvmDataset::Itr.archive_url(DEFAULT_BASE_URL, 2025),
            "https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/ITR/DADOS/itr_cia_aberta_2025.zip"
        );
        assert_eq!(
            CvmDataset::Fre.archive_url(DEFAULT_BASE_URL, 2025),
            "https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/FRE/DADOS/fre_cia_aberta_2025.zip"
        );
        assert_eq!(
            CvmDataset::Fca.archive_url(DEFAULT_BASE_URL, 2025),
            "https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/FCA/DADOS/fca_cia_aberta_2025.zip"
        );
        assert_eq!(
            CvmDataset::Ipe.archive_url(DEFAULT_BASE_URL, 2025),
            "https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/IPE/DADOS/ipe_cia_aberta_2025.zip"
        );
    }

    #[test]
    fn sha256_empty_matches_standard_vector() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn parse_cvm_dates_and_timestamps() {
        assert_eq!(
            parse_cvm_date(b"2025-03-27").unwrap(),
            jiff::civil::date(2025, 3, 27)
        );
        assert_eq!(
            parse_cvm_date(b"27/03/2025").unwrap(),
            jiff::civil::date(2025, 3, 27)
        );
        assert!(parse_cvm_date(b"2025-02-30").is_err());

        // SPEC-0010 A1 / R3-3 required vectors:
        let ts_date = parse_cvm_timestamp(b"2024-03-28").unwrap();
        assert_eq!(
            ts_date,
            "2024-03-29T03:00:00Z".parse::<Timestamp>().unwrap()
        );
        let ts_brst = parse_cvm_timestamp(b"2018-02-10").unwrap();
        assert_eq!(
            ts_brst,
            "2018-02-11T02:00:00Z".parse::<Timestamp>().unwrap()
        );
        let ts_dt = parse_cvm_timestamp(b"2024-03-28 18:30:15").unwrap();
        assert_eq!(ts_dt, "2024-03-28T21:30:15Z".parse::<Timestamp>().unwrap());
        let ts_rfc = parse_cvm_timestamp(b"2024-03-28T21:30:15Z").unwrap();
        assert_eq!(ts_rfc, ts_dt);
    }
}
