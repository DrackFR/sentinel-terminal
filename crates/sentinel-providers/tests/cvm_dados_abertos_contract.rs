//! Offline contract tests & 100k-row streaming benchmark for the CVM Dados Abertos
//! connector (SPEC-0010 §4.4, §5, §7).
//!
//! 100% offline: uses in-memory synthetic Windows-1252 ZIP archives and `ScriptedTransport`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use std::io::{Cursor, Write};
use std::path::Path;
use std::time::Instant;

use arrow::array::{Array, FixedSizeBinaryArray, StringArray};
use common::{date, gateway, ts, StubResolver};
use encoding_rs::WINDOWS_1252;
use jiff::civil::Date;
use sentinel_core::{
    select_pit_series, AssetClass, Cnpj, CvmCode, DataHubTopic, DataProvider, PointInTimeQuery,
    Protocol, ProviderManifest, ProviderOutput, ProviderRequest, RateLimitKind, SeriesId,
};
use sentinel_providers::global::cvm::{
    compare_cvm_vintage_ids, for_each_statement_row_zip, link_ticker_to_issuer,
    parse_cvm_timestamp, parse_fca_zip, parse_filing_meta_zip, parse_ipe_zip, parse_statement_zip,
    select_pit_ipe_documents, select_pit_statements, sha256_bytes, sha256_hex,
    vintage_id_from_filing, CurrencyScale, CvmDadosAbertos, CvmDataset, CvmIpeFilter,
    CvmStatementFilter, FcaArchive, FcaFilter, FiscalOrder, IssuerLink, LinkError, CVM_TOML,
};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sha2::{Digest, Sha256};

const CNPJ_PETROBRAS_MASKED: &str = "33.000.167/0001-01";
const CNPJ_PETROBRAS_RAW: &str = "33000167000101";
const CVM_PETROBRAS: &str = "9512";

const CNPJ_SMARTFIT_MASKED: &str = "07.594.978/0001-78";
const CNPJ_SMARTFIT_RAW: &str = "07594978000178";
const CVM_SMARTFIT: &str = "25780";

const CNPJ_VALE_MASKED: &str = "33.592.510/0001-54";
const CNPJ_VALE_RAW: &str = "33592510000154";
const CVM_VALE: &str = "4170";

/// Encodes a UTF-8 CSV string into Windows-1252 (ISO-8859-1 superset) bytes.
fn encode_win1252(text: &str) -> Vec<u8> {
    let (cow, _, had_unmappable) = WINDOWS_1252.encode(text);
    assert!(
        !had_unmappable,
        "test fixture contains characters outside Windows-1252"
    );
    cow.into_owned()
}

/// Builds an in-memory deflated ZIP archive from `(entry_name, utf8_csv_content)` pairs
/// encoded in Windows-1252.
fn build_win1252_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut out));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in entries {
            zw.start_file(*name, opts).unwrap();
            let raw = encode_win1252(content);
            zw.write_all(&raw).unwrap();
        }
        zw.finish().unwrap();
    }
    assert!(out.starts_with(b"PK\x03\x04"));
    out
}

#[test]
fn manifest_parses_strictly_and_matches_file_on_disk() {
    let embedded = ProviderManifest::from_toml_str(CVM_TOML).unwrap();
    assert_eq!(embedded.id.as_str(), "cvm_dados_abertos");
    assert_eq!(embedded.region, "BR");
    assert_eq!(
        embedded.asset_classes,
        vec![AssetClass::Eq, AssetClass::Bnd]
    );
    assert_eq!(
        embedded.protocols,
        vec![Protocol::Rest, Protocol::PositionalFile]
    );
    assert!(embedded.pit_vintages);
    assert!(!embedded.byok_required);
    assert!(embedded.commercial_redistribution_allowed);
    assert_eq!(
        embedded.contract_tests,
        vec!["tests/cvm_dados_abertos_contract.rs".to_owned()]
    );
    assert!(matches!(
        embedded.rate_limit.kind,
        RateLimitKind::TokenBucket | RateLimitKind::SequentialBurstOne
    ));

    let disk_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/global/cvm/provider.toml");
    let on_disk_text = std::fs::read_to_string(&disk_path).unwrap();
    let on_disk = ProviderManifest::from_toml_str(&on_disk_text).unwrap();
    assert_eq!(embedded, on_disk);
}

#[test]
fn decodes_latin1_and_windows1252_portuguese_accents_losslessly() {
    let csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;DT_ENTREGA;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\r\n",
        "33.000.167/0001-01;2024-12-31;1;PETRÓLEO BRASILEIRO S.A. – PETROBRAS;9512;DF Consolidado - DEMONSTRAÇÃO DO RESULTADO;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;2025-03-27;2025-03-27;3.01;RECEITA LÍQUIDA DE VENDAS E SERVIÇOS;490829000.50;S\r\n",
        "33.000.167/0001-01;2024-12-31;1;PETRÓLEO BRASILEIRO S.A. – PETROBRAS;9512;DF Consolidado - Balanço Patrimonial;REAL;MILHÃO;PENÚLTIMO;2023-01-01;2023-12-31;2025-03-27;2025-03-27;2.03.05;AÇÕES EM TESOURARIA — ÁGIO E CRÉDITO ÔNUS ÊXITO;125,75;N\r\n",
        "33.000.167/0001-01;2024-12-31;1;\"PETRÓLEO; \"\"BRASILEIRO\"\" S.A.\";9512;DF Consolidado - DEMONSTRAÇÃO DO RESULTADO;REAL;UNIDADE;ÚLTIMO;2024-01-01;2024-12-31;2025-03-27;2025-03-27;3.99;\"OUTRAS RECEITAS; \"\"OPERACIONAIS\"\"\";-42.25;N\r\n",
    );
    let zip_bytes = build_win1252_zip(&[("dfp_cia_aberta_DRE_con_2024.csv", csv)]);

    let archive =
        parse_statement_zip(CvmDataset::Dfp, &zip_bytes, &CvmStatementFilter::default()).unwrap();
    assert_eq!(archive.rows.len(), 3);

    let r0 = &archive.rows[0];
    assert_eq!(r0.cnpj.as_str(), CNPJ_PETROBRAS_RAW);
    assert_eq!(r0.cvm_code.as_str(), CVM_PETROBRAS);
    assert_eq!(r0.company_name, "PETRÓLEO BRASILEIRO S.A. – PETROBRAS");
    assert_eq!(
        r0.statement_group,
        "DF Consolidado - DEMONSTRAÇÃO DO RESULTADO"
    );
    assert_eq!(r0.account_name, "RECEITA LÍQUIDA DE VENDAS E SERVIÇOS");
    assert_eq!(r0.currency_scale, CurrencyScale::Thousand);
    assert_eq!(r0.fiscal_order, FiscalOrder::Last);
    assert_eq!(r0.fixed_account, Some(true));
    assert!((r0.value - 490_829_000.50).abs() < 1e-6);
    assert!((r0.scaled_value - 490_829_000_500.0).abs() < 1e-3);

    let r1 = &archive.rows[1];
    assert_eq!(
        r1.account_name,
        "AÇÕES EM TESOURARIA — ÁGIO E CRÉDITO ÔNUS ÊXITO"
    );
    assert_eq!(r1.currency_scale, CurrencyScale::Million);
    assert_eq!(r1.fiscal_order, FiscalOrder::Penultimate);
    assert_eq!(r1.fixed_account, Some(false));
    assert!((r1.value - 125.75).abs() < 1e-9);
    assert!((r1.scaled_value - 125_750_000.0).abs() < 1e-3);

    let r2 = &archive.rows[2];
    assert_eq!(r2.company_name, "PETRÓLEO; \"BRASILEIRO\" S.A.");
    assert_eq!(r2.account_name, "OUTRAS RECEITAS; \"OPERACIONAIS\"");
    assert_eq!(r2.currency_scale, CurrencyScale::Unit);
    assert!((r2.value - (-42.25)).abs() < 1e-9);
}

#[test]
fn validates_canonical_cnpj_and_cvm_code_and_rejects_malformed_ids() {
    // Accepts alphanumeric CNPJ (IN RFB 2.229/2024) and valid CVM code.
    let valid_csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA\n",
        "12.ABC.345/01DE-35;2025-12-31;1;EMPRESA ALFANUMÉRICA S.A.;012345;2025-12-31;2026-03-10;3.01;RECEITA LÍQUIDA;1000.00\n",
    );
    let zip_ok = build_win1252_zip(&[("dfp.csv", valid_csv)]);
    let parsed =
        parse_statement_zip(CvmDataset::Dfp, &zip_ok, &CvmStatementFilter::default()).unwrap();
    assert_eq!(parsed.rows[0].cnpj, Cnpj::parse("12ABC34501DE35").unwrap());
    assert_eq!(parsed.rows[0].cvm_code, CvmCode::parse("012345").unwrap());

    // Rejects invalid CNPJ check digit.
    let bad_cnpj_csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA\n",
        "33.000.167/0001-99;2025-12-31;1;BAD CNPJ;9512;2025-12-31;2026-03-10;3.01;RECEITA;100.0\n",
    );
    let zip_bad_cnpj = build_win1252_zip(&[("dfp.csv", bad_cnpj_csv)]);
    let err = parse_statement_zip(
        CvmDataset::Dfp,
        &zip_bad_cnpj,
        &CvmStatementFilter::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("invalid CNPJ"), "{err}");

    // Rejects invalid CVM code (> 6 digits).
    let bad_cvm_csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA\n",
        "33.000.167/0001-01;2025-12-31;1;BAD CVM;1234567;2025-12-31;2026-03-10;3.01;RECEITA;100.0\n",
    );
    let zip_bad_cvm = build_win1252_zip(&[("dfp.csv", bad_cvm_csv)]);
    let err = parse_statement_zip(
        CvmDataset::Dfp,
        &zip_bad_cvm,
        &CvmStatementFilter::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("invalid CD_CVM"), "{err}");
}

#[test]
fn sha256_zip_digest_is_deterministic_and_attached_to_every_row() {
    let csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA\n",
        "33.592.510/0001-54;2024-12-31;1;VALE S.A.;4170;2024-12-31;2025-02-20;3.01;RECEITA LÍQUIDA;210000.00\n",
    );
    let zip_bytes = build_win1252_zip(&[("dfp_cia_aberta_DRE_con_2024.csv", csv)]);

    let expected_bytes: [u8; 32] = Sha256::digest(&zip_bytes).into();
    let expected_hex = expected_bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();

    assert_eq!(sha256_bytes(&zip_bytes), expected_bytes);
    assert_eq!(sha256_hex(&zip_bytes), expected_hex);
    assert_eq!(sha256_hex(&zip_bytes), sha256_hex(&zip_bytes));

    let archive =
        parse_statement_zip(CvmDataset::Dfp, &zip_bytes, &CvmStatementFilter::default()).unwrap();
    assert_eq!(archive.archive_sha256, expected_bytes);
    assert_eq!(archive.archive_sha256_hex, expected_hex);
    assert_eq!(archive.rows[0].archive_sha256, expected_bytes);
    assert_eq!(archive.rows[0].cnpj.as_str(), CNPJ_VALE_RAW);
}

#[test]
fn ipe_extracts_smartfit_earnings_releases_and_fatos_relevantes_in_both_header_styles() {
    // 1. Official CVM mixed-case IPE CSV headers.
    let ipe_official = concat!(
        "CNPJ_Companhia;Nome_Companhia;Codigo_CVM;Data_Referencia;Categoria;Tipo;Especie;Assunto;Data_Entrega;Tipo_Apresentacao;Protocolo_Entrega;Versao;Link_Download\r\n",
        "07.594.978/0001-78;SMARTFIT ESCOLA DE GINÁSTICA E DANÇA S.A.;25780;2025-03-31;Dados Econômico-Financeiros;Press-release;Divulgação de Resultados;Release de Resultados 1T25 – Smart Fit (SMFT3);2025-05-08;AP - Apresentação;025780IPE080520250100123456-77;1;https://www.rad.cvm.gov.br/ENET/frmDownloadDocumento.aspx?Tela=ext&numSequencia=123456\r\n",
        "07.594.978/0001-78;SMARTFIT ESCOLA DE GINÁSTICA E DANÇA S.A.;25780;2025-06-15;Fato Relevante;-;Aquisição;Expansão de Academias na América Latina;2025-06-16;AP - Apresentação;025780IPE160620250100999888-11;2;https://www.rad.cvm.gov.br/ENET/frmDownloadDocumento.aspx?Tela=ext&numSequencia=999888\r\n",
    );
    let zip_official = build_win1252_zip(&[("ipe_cia_aberta_2025.csv", ipe_official)]);

    let parsed = parse_ipe_zip(&zip_official, &CvmIpeFilter::default()).unwrap();
    assert_eq!(parsed.documents.len(), 2);
    assert_eq!(parsed.archive_sha256_hex, sha256_hex(&zip_official));

    let d0 = &parsed.documents[0];
    assert_eq!(d0.cnpj.as_str(), CNPJ_SMARTFIT_RAW);
    assert_eq!(d0.cvm_code.as_str(), CVM_SMARTFIT);
    assert_eq!(d0.company_name, "SMARTFIT ESCOLA DE GINÁSTICA E DANÇA S.A.");
    assert_eq!(d0.observation_date, date(2025, 3, 31));
    assert_eq!(d0.delivery_date, date(2025, 5, 8));
    // Date-only `Data_Entrega = 2025-05-08` -> start of 2025-05-09 in America/Sao_Paulo (03:00Z).
    assert_eq!(d0.known_at, ts("2025-05-09T03:00:00Z"));
    assert_eq!(d0.version, 1);
    // F4: IPE uses `Protocolo_Entrega` as `vintage_id` when present.
    assert_eq!(d0.vintage_id.as_str(), "025780IPE080520250100123456-77");
    assert_eq!(d0.category, "Dados Econômico-Financeiros");
    assert_eq!(d0.doc_type, "Press-release");
    assert_eq!(d0.species, "Divulgação de Resultados");
    assert_eq!(d0.subject, "Release de Resultados 1T25 – Smart Fit (SMFT3)");
    assert_eq!(
        d0.link_doc,
        "https://www.rad.cvm.gov.br/ENET/frmDownloadDocumento.aspx?Tela=ext&numSequencia=123456"
    );

    // PIT filter at 2025-05-20 hides the 2025-06-16 Fato Relevante.
    let pit_docs = select_pit_ipe_documents(&parsed.documents, ts("2025-05-20T00:00:00Z"));
    assert_eq!(pit_docs.len(), 1);
    assert_eq!(pit_docs[0].doc_type, "Press-release");

    // 2. Standard uppercase CVM headers (CNPJ_CIA, CD_CVM, DT_REFER, DT_RECEB, LINK_DOC).
    let ipe_upper = concat!(
        "CNPJ_CIA;DENOM_CIA;CD_CVM;DT_REFER;DT_RECEB;VERSAO;CATEGORIA;TIPO;ESPECIE;ASSUNTO;LINK_DOC\n",
        "07.594.978/0001-78;SMARTFIT S.A.;25780;2025-03-31;2025-05-08;1;Apresentação a Analistas;Apresentação;Resultados Trimestrais;Apresentação 1T25;https://dados.cvm.gov.br/doc/smft3_1t25.pdf\n",
    );
    let zip_upper = build_win1252_zip(&[("ipe_upper.csv", ipe_upper)]);
    let parsed_upper = parse_ipe_zip(&zip_upper, &CvmIpeFilter::default()).unwrap();
    assert_eq!(parsed_upper.documents.len(), 1);
    // Without `Protocolo_Entrega`, IPE falls back to `<DT_REFER>.v<VERSAO>`.
    assert_eq!(
        parsed_upper.documents[0].vintage_id.as_str(),
        "2025-03-31.v1"
    );
    assert_eq!(
        parsed_upper.documents[0].link_doc,
        "https://dados.cvm.gov.br/doc/smft3_1t25.pdf"
    );
}

#[test]
fn fre_and_fca_metadata_and_multifile_dfp_receipt_index_work() {
    // FRE multi-file ZIP: metadata CSV + auxiliary detail CSV (without DT_RECEB).
    let fre_meta = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\n",
        "33.000.167/0001-01;2025-01-01;1;PETROBRAS S.A.;9512;FRE;140001;2025-05-30;https://rad.cvm.gov.br/fre/140001\n",
        "33.000.167/0001-01;2025-01-01;2;PETROBRAS S.A.;9512;FRE;140999;2025-08-14;https://rad.cvm.gov.br/fre/140999\n",
    );
    let fre_detail =
        "CNPJ_CIA;DT_REFER;VERSAO;CAPITAL_SOCIAL\n33.000.167/0001-01;2025-01-01;1;205432000000\n";
    let fre_zip = build_win1252_zip(&[
        ("fre_cia_aberta_2025.csv", fre_meta),
        ("fre_cia_aberta_capital_social_2025.csv", fre_detail),
    ]);

    let fre_early = parse_filing_meta_zip(
        CvmDataset::Fre,
        &fre_zip,
        Some(ts("2025-06-15T00:00:00Z")),
        None,
        None,
    )
    .unwrap();
    assert_eq!(fre_early.filings.len(), 1);
    // F4: FRE/FCA metadata uses `ID_DOC` as `vintage_id` when present.
    assert_eq!(fre_early.filings[0].vintage_id.as_str(), "140001");
    assert_eq!(fre_early.stats.rows_filtered_pit, 1);

    // FCA metadata ZIP.
    let fca_meta = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\n",
        "07.594.978/0001-78;2025-01-01;3;SMARTFIT S.A.;25780;FCA;200555;2025-04-10;https://rad.cvm.gov.br/fca/200555\n",
    );
    let fca_zip = build_win1252_zip(&[("fca_cia_aberta_2025.csv", fca_meta)]);
    let fca = parse_filing_meta_zip(CvmDataset::Fca, &fca_zip, None, None, None).unwrap();
    assert_eq!(fca.filings.len(), 1);
    assert_eq!(fca.filings[0].cvm_code.as_str(), CVM_SMARTFIT);
    assert_eq!(fca.filings[0].vintage_id.as_str(), "200555");

    // Multi-file official CVM DFP ZIP where DT_RECEB lives ONLY in the root metadata CSV.
    let dfp_index = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\n",
        "33.000.167/0001-01;2024-12-31;1;PETROBRAS S.A.;9512;DFP;300100;2025-03-27;https://rad.cvm.gov.br/dfp/300100\n",
        "33.000.167/0001-01;2024-12-31;2;PETROBRAS S.A.;9512;DFP;300999;2025-05-15;https://rad.cvm.gov.br/dfp/300999\n",
    );
    let dfp_dre = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n",
        "33.000.167/0001-01;2024-12-31;1;PETROBRAS S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;3.01;Receita Líquida;1000.00;S\n",
        "33.000.167/0001-01;2024-12-31;2;PETROBRAS S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;3.01;Receita Líquida;1050.00;S\n",
    );
    let dfp_multifile = build_win1252_zip(&[
        ("dfp_cia_aberta_2024.csv", dfp_index),
        ("dfp_cia_aberta_DRE_con_2024.csv", dfp_dre),
    ]);

    let pit_before_restatement = parse_statement_zip(
        CvmDataset::Dfp,
        &dfp_multifile,
        &CvmStatementFilter {
            as_of_date: Some(ts("2025-04-01T00:00:00Z")),
            ..CvmStatementFilter::default()
        },
    )
    .unwrap();
    assert_eq!(pit_before_restatement.rows.len(), 1);
    assert_eq!(pit_before_restatement.rows[0].version, 1);
    assert_eq!(pit_before_restatement.rows[0].scaled_value, 1_000_000.0);
    assert_eq!(pit_before_restatement.stats.rows_filtered_pit, 1);
}

#[test]
fn bitemporal_restatement_pit_never_leaks_future_version() {
    let csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n",
        "33.000.167/0001-01;2024-12-31;1;PETROBRAS S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;2025-03-27;3.01;Receita Líquida;1250000.00;S\n",
        "33.000.167/0001-01;2024-12-31;2;PETROBRAS S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;2025-05-15;3.01;Receita Líquida;1310500.00;S\n",
    );
    let zip_bytes = build_win1252_zip(&[("dfp_cia_aberta_DRE_con_2024.csv", csv)]);

    // 1. Before initial filing (2025-03-20): zero rows visible.
    let before_v1 = parse_statement_zip(
        CvmDataset::Dfp,
        &zip_bytes,
        &CvmStatementFilter {
            as_of_date: Some(ts("2025-03-20T00:00:00Z")),
            ..CvmStatementFilter::default()
        },
    )
    .unwrap();
    assert!(before_v1.rows.is_empty());
    assert_eq!(before_v1.stats.rows_filtered_pit, 2);

    // 2. After v1 (2025-03-27) but before v2 restatement (2025-05-15): ONLY v1 visible!
    let at_v1 = parse_statement_zip(
        CvmDataset::Dfp,
        &zip_bytes,
        &CvmStatementFilter {
            as_of_date: Some(ts("2025-04-01T00:00:00Z")),
            ..CvmStatementFilter::default()
        },
    )
    .unwrap();
    assert_eq!(at_v1.rows.len(), 1);
    assert_eq!(at_v1.rows[0].version, 1);
    assert_eq!(at_v1.rows[0].vintage_id.as_str(), "2024-12-31.v1");
    assert_eq!(at_v1.rows[0].observation_date, date(2024, 12, 31));
    // Date-only `DT_RECEB = 2025-03-27` -> start of 2025-03-28 in America/Sao_Paulo (03:00Z).
    assert_eq!(at_v1.rows[0].known_at, ts("2025-03-28T03:00:00Z"));
    assert!((at_v1.rows[0].scaled_value - 1_250_000_000.0).abs() < 1e-3);

    // 3. Full unfiltered history preserves BOTH vintages immutably; PIT selector resolves
    //    differently depending on `as_of`.
    let all =
        parse_statement_zip(CvmDataset::Dfp, &zip_bytes, &CvmStatementFilter::default()).unwrap();
    assert_eq!(all.rows.len(), 2);

    let sel_april = select_pit_statements(&all.rows, ts("2025-04-15T00:00:00Z"));
    assert_eq!(sel_april.len(), 1);
    assert_eq!(sel_april[0].version, 1);
    assert!((sel_april[0].scaled_value - 1_250_000_000.0).abs() < 1e-3);

    let sel_june = select_pit_statements(&all.rows, ts("2025-06-01T00:00:00Z"));
    assert_eq!(sel_june.len(), 1);
    assert_eq!(sel_june[0].version, 2);
    assert_eq!(sel_june[0].vintage_id.as_str(), "2024-12-31.v2");
    assert!((sel_june[0].scaled_value - 1_310_500_000.0).abs() < 1e-3);
}

#[tokio::test(start_paused = true)]
async fn full_tet_cycle_over_scripted_transport_for_dfp_and_ipe() {
    // --- DFP TET cycle with bitemporal restatement ---
    let dfp_csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n",
        "33.000.167/0001-01;2024-12-31;1;PETROBRAS S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;2025-03-27;3.01;Receita Líquida;1000.00;S\n",
        "33.000.167/0001-01;2024-12-31;2;PETROBRAS S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;2025-05-15;3.01;Receita Líquida;1100.00;S\n",
    );
    let dfp_zip = build_win1252_zip(&[("dfp_cia_aberta_DRE_con_2024.csv", dfp_csv)]);
    let dfp_sha = sha256_bytes(&dfp_zip);

    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(dfp_zip.clone()));
    t.push(RawResponse::ok(dfp_zip));

    let provider =
        CvmDadosAbertos::with_base_url(gateway(&t), "https://example.invalid/cvm/").unwrap();
    let series = SeriesId::new("cvm.dfp.9512.3.01").unwrap();

    // Query as of 2025-04-01 (before v2 restatement).
    let req_v1 = ProviderRequest {
        topic: DataHubTopic::MacroPit(series.clone()),
        as_of_date: ts("2025-04-01T00:00:00Z"),
        start: Some(date(2024, 1, 1)),
        end: Some(date(2024, 12, 31)),
    };
    let q1 = provider.transform_query(&req_v1).unwrap();
    assert_eq!(q1.dataset, CvmDataset::Dfp);
    assert_eq!(q1.year, 2024);
    let raw1 = provider.extract_raw(&q1).await.unwrap();
    assert_eq!(
        t.requests()[0].url.as_str(),
        "https://example.invalid/cvm/DFP/DADOS/dfp_cia_aberta_2024.zip"
    );
    let ProviderOutput::MacroObservations(obs1) = provider
        .transform_data(raw1, &StubResolver::default())
        .unwrap()
    else {
        panic!("expected MacroObservations for DFP");
    };
    assert_eq!(obs1.len(), 1);
    assert_eq!(obs1[0].vintage_id.as_str(), "2024-12-31.v1");
    assert_eq!(obs1[0].value, 1_000_000.0);
    assert_eq!(obs1[0].snapshot_sha256, Some(dfp_sha));
    assert_eq!(obs1[0].source_provider.as_str(), "cvm_dados_abertos");

    // Query as of 2025-06-01 (both vintages visible; core `select_pit_series` resolves v2).
    let req_v2 = ProviderRequest {
        topic: DataHubTopic::MacroPit(series.clone()),
        as_of_date: ts("2025-06-01T00:00:00Z"),
        start: Some(date(2024, 1, 1)),
        end: Some(date(2024, 12, 31)),
    };
    let q2 = provider.transform_query(&req_v2).unwrap();
    let raw2 = provider.extract_raw(&q2).await.unwrap();
    let ProviderOutput::MacroObservations(obs2) = provider
        .transform_data(raw2, &StubResolver::default())
        .unwrap()
    else {
        panic!("expected MacroObservations for DFP");
    };
    assert_eq!(obs2.len(), 2);
    let emitted_series = obs2[0].series_id.clone();
    assert_eq!(emitted_series.as_str(), "cvm.dfp.9512.con.dre.3.01.12M");
    assert_eq!(obs2[1].series_id, emitted_series);

    let pit_apr = select_pit_series(
        &obs2,
        &PointInTimeQuery {
            series_id: emitted_series.clone(),
            as_of_date: ts("2025-04-01T00:00:00Z"),
            start_observation: None,
            end_observation: None,
            include_preliminary: true,
        },
    );
    assert_eq!(pit_apr.len(), 1);
    assert_eq!(pit_apr[0].value, 1_000_000.0);

    let pit_jun = select_pit_series(
        &obs2,
        &PointInTimeQuery {
            series_id: emitted_series,
            as_of_date: ts("2025-06-01T00:00:00Z"),
            start_observation: None,
            end_observation: None,
            include_preliminary: true,
        },
    );
    assert_eq!(pit_jun.len(), 1);
    assert_eq!(pit_jun[0].value, 1_100_000.0);

    // --- IPE TET cycle returning Arrow AnalyticalBatch ---
    let ipe_csv = concat!(
        "CNPJ_CIA;DENOM_CIA;CD_CVM;DT_REFER;DT_RECEB;VERSAO;CATEGORIA;TIPO;ESPECIE;ASSUNTO;LINK_DOC\n",
        "07.594.978/0001-78;SMARTFIT S.A.;25780;2025-03-31;2025-05-08;1;Dados Econômico-Financeiros;Press-release;Divulgação;Release 1T25;https://rad.cvm.gov.br/ipe/smft3_1t25\n",
    );
    let ipe_zip = build_win1252_zip(&[("ipe_cia_aberta_2025.csv", ipe_csv)]);
    let ipe_sha = sha256_bytes(&ipe_zip);
    t.push(RawResponse::ok(ipe_zip));

    let req_ipe = ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new("cvm.ipe.2025").unwrap()),
        as_of_date: ts("2025-06-01T00:00:00Z"),
        start: None,
        end: None,
    };
    let q_ipe = provider.transform_query(&req_ipe).unwrap();
    let raw_ipe = provider.extract_raw(&q_ipe).await.unwrap();
    assert_eq!(
        t.requests()[2].url.as_str(),
        "https://example.invalid/cvm/IPE/DADOS/ipe_cia_aberta_2025.zip"
    );
    let ProviderOutput::Analytical(batch) = provider
        .transform_data(raw_ipe, &StubResolver::default())
        .unwrap()
    else {
        panic!("expected AnalyticalBatch for IPE");
    };
    assert_eq!(batch.num_rows(), 1);
    let links = batch
        .record_batch()
        .column_by_name("link_doc")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    assert_eq!(links.value(0), "https://rad.cvm.gov.br/ipe/smft3_1t25");
    let shas = batch
        .record_batch()
        .column_by_name("archive_sha256")
        .unwrap()
        .as_any()
        .downcast_ref::<FixedSizeBinaryArray>()
        .unwrap();
    assert_eq!(shas.value(0), ipe_sha.as_slice());
}

#[test]
fn rejects_unsupported_topics_and_multiyear_spans() {
    let t = ScriptedTransport::new();
    let provider = CvmDadosAbertos::new(gateway(&t)).unwrap();

    // Non-MacroPit topic rejected.
    let quote_req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(sentinel_core::Figi::parse(common::FIGI_PETR4).unwrap()),
        as_of_date: ts("2025-12-01T00:00:00Z"),
        start: None,
        end: None,
    };
    assert!(provider.transform_query(&quote_req).is_err());

    // Non-CVM series rejected.
    let fred_req = ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new("fred.CPIAUCSL").unwrap()),
        as_of_date: ts("2025-12-01T00:00:00Z"),
        start: None,
        end: None,
    };
    assert!(provider.transform_query(&fred_req).is_err());

    // Multi-year window rejected instead of silently truncated.
    let multi_year = ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new("cvm.dfp.9512.3.01").unwrap()),
        as_of_date: ts("2025-12-01T00:00:00Z"),
        start: Some(date(2023, 1, 1)),
        end: Some(date(2024, 12, 31)),
    };
    let err = provider.transform_query(&multi_year).unwrap_err();
    assert!(err.to_string().contains("one calendar year"), "{err}");
}

#[test]
fn streaming_100k_latin1_dfp_zip_meets_80ms_median_budget_in_release() {
    const ROW_COUNT: usize = 100_000;
    const RUNS: usize = 5;

    // Build a synthetic 100,000-row Latin-1/Windows-1252 DFP CSV inside a deflated ZIP.
    // Includes authentic Portuguese accented descriptions (`ç`, `ã`, `õ`, `é`, `í`, `ó`, `ú`, `ê`)
    // and cycles through 3 valid Brazilian issuers (realistic ~200 rows per issuer block).
    let issuers = [
        (
            CNPJ_PETROBRAS_MASKED,
            "PETRÓLEO BRASILEIRO S.A.",
            CVM_PETROBRAS,
        ),
        (CNPJ_VALE_MASKED, "VALE S.A. — MINERAÇÃO", CVM_VALE),
        (
            CNPJ_SMARTFIT_MASKED,
            "SMARTFIT GINÁSTICA E DANÇA S.A.",
            CVM_SMARTFIT,
        ),
    ];
    let accounts = [
        ("3.01", "RECEITA LÍQUIDA DE VENDAS E SERVIÇOS"),
        ("3.02", "CUSTO DOS BENS E/OU SERVIÇOS VENDIDOS"),
        ("3.03", "RESULTADO BRUTO DAS OPERAÇÕES"),
        (
            "3.05",
            "RESULTADO ANTES DO RESULTADO FINANCEIRO E DOS TRIBUTOS",
        ),
        ("3.11", "LUCRO/PREJUÍZO CONSOLIDADO DO PERÍODO — AÇÕES"),
    ];

    let mut zipped = Vec::with_capacity(4 * 1024 * 1024);
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut zipped));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("dfp_cia_aberta_DRE_con_2024.csv", opts)
            .unwrap();
        let header = "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n";
        zw.write_all(header.as_bytes()).unwrap();

        // Pre-encode issuer/account template prefixes in Windows-1252 so fixture generation itself is fast.
        let mut line_templates: Vec<Vec<u8>> = Vec::with_capacity(issuers.len() * accounts.len());
        for (cnpj, name, cvm) in issuers {
            for (code, desc) in accounts {
                let prefix = format!(
                    "{cnpj};2024-12-31;1;{name};{cvm};DF Consolidado - DEMONSTRAÇÃO DO RESULTADO;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;2025-03-27;{code};{desc};"
                );
                line_templates.push(encode_win1252(&prefix));
            }
        }

        let mut chunk = Vec::with_capacity(64 * 1024);
        for i in 0..ROW_COUNT {
            // Keep issuer blocks contiguous (~250 rows each) like real sorted CVM DFP dumps.
            let issuer_idx = (i / 250) % issuers.len();
            let acct_idx = i % accounts.len();
            let tpl = &line_templates[issuer_idx * accounts.len() + acct_idx];
            chunk.extend_from_slice(tpl);
            let val = (i as u64 + 1) * 125;
            use std::io::Write as _;
            let _ = writeln!(chunk, "{val}.50;S");
            if chunk.len() >= 60 * 1024 {
                zw.write_all(&chunk).unwrap();
                chunk.clear();
            }
        }
        if !chunk.is_empty() {
            zw.write_all(&chunk).unwrap();
        }
        zw.finish().unwrap();
    }

    let mut timings = Vec::with_capacity(RUNS);
    let mut last_sum = 0.0_f64;
    let mut saw_accented = false;

    for _ in 0..RUNS {
        let t0 = Instant::now();
        let mut count = 0usize;
        let mut sum = 0.0_f64;
        let (_sha, stats) = for_each_statement_row_zip(CvmDataset::Dfp, &zipped, |row| {
            count += 1;
            sum += row.scaled_value;
            if count == 1 {
                assert_eq!(row.cnpj.as_str(), CNPJ_PETROBRAS_RAW);
                assert_eq!(row.account_name, "RECEITA LÍQUIDA DE VENDAS E SERVIÇOS");
                assert_eq!(
                    row.statement_group,
                    "DF Consolidado - DEMONSTRAÇÃO DO RESULTADO"
                );
                saw_accented = true;
            }
            Ok(())
        })
        .unwrap();
        let elapsed = t0.elapsed();
        assert_eq!(count, ROW_COUNT);
        assert_eq!(stats.rows_seen, ROW_COUNT as u64);
        assert_eq!(stats.rows_emitted, ROW_COUNT as u64);
        timings.push(elapsed);
        last_sum = sum;
    }

    assert!(saw_accented);
    assert!(last_sum > 0.0);
    timings.sort();
    let median = timings[RUNS / 2];
    println!(
        "CVM 100k Latin-1 DFP ZIP+CSV streaming parse: median = {:.2} ms (all runs: {:?}, zip_bytes = {})",
        median.as_secs_f64() * 1000.0,
        timings
            .iter()
            .map(|d| format!("{:.2}ms", d.as_secs_f64() * 1000.0))
            .collect::<Vec<_>>(),
        zipped.len()
    );

    #[cfg(not(debug_assertions))]
    assert!(
        median < std::time::Duration::from_millis(80),
        "CVM 100k streaming parse median {median:?} exceeded 80 ms SPEC-0010 §5 budget"
    );
}

#[tokio::test(start_paused = true)]
async fn statement_series_keys_and_pit_selector_disambiguate_con_ind_periods_dfc_and_dmpl() {
    // Reproduces Reviewer B1: same CNPJ, CD_CVM, CD_CONTA, DT_FIM_EXERC, VERSAO across
    // consolidated vs individual, 3M vs 9M YTD, DFC_MD vs DFC_MI, and DMPL columns.
    let csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA;COLUNA_DF\n",
        "33.000.167/0001-01;2024-09-30;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-07-01;2024-09-30;2024-11-07;3.01;Receita;100000;S;\n",
        "33.000.167/0001-01;2024-09-30;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-01-01;2024-09-30;2024-11-07;3.01;Receita;300000;S;\n",
        "33.000.167/0001-01;2024-09-30;1;PETROLEO BRASILEIRO S.A.;9512;DF Individual - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-07-01;2024-09-30;2024-11-07;3.01;Receita;60000;S;\n",
        "33.000.167/0001-01;2024-09-30;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração do Fluxo de Caixa (Método Direto);REAL;MIL;ÚLTIMO;2024-01-01;2024-09-30;2024-11-07;6.01;Caixa Operacional;80000;S;\n",
        "33.000.167/0001-01;2024-09-30;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração do Fluxo de Caixa (Método Indireto);REAL;MIL;ÚLTIMO;2024-01-01;2024-09-30;2024-11-07;6.01;Caixa Operacional;81000;S;\n",
        "33.000.167/0001-01;2024-09-30;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração das Mutações do Patrimônio Líquido;REAL;MIL;ÚLTIMO;2024-01-01;2024-09-30;2024-11-07;5.01;Saldos Iniciais;50000;S;Capital Social Integralizado\n",
        "33.000.167/0001-01;2024-09-30;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração das Mutações do Patrimônio Líquido;REAL;MIL;ÚLTIMO;2024-01-01;2024-09-30;2024-11-07;5.01;Saldos Iniciais;12000;S;Reservas de Lucro\n",
    );
    let zip = build_win1252_zip(&[("itr_cia_aberta_2024.csv", csv)]);

    // 1) Pure PIT selector preserves all 7 distinct rows (3M and YTD do not collapse, DMPL columns stay distinct).
    let parsed =
        parse_statement_zip(CvmDataset::Itr, &zip, &CvmStatementFilter::default()).unwrap();
    let pit = select_pit_statements(&parsed.rows, ts("2024-12-01T00:00:00Z"));
    assert_eq!(
        pit.len(),
        7,
        "all 7 distinct rows must survive PIT selection"
    );

    // 2) Full TET cycle (both unfiltered and filtered by CNPJ + account 3.01) emits strictly unique
    // `(series_id, observation_date, vintage_id)` tuples with zero key collision.
    let transport = ScriptedTransport::new();
    transport.push(RawResponse::ok(zip.clone()));
    transport.push(RawResponse::ok(zip));
    let provider = CvmDadosAbertos::new(gateway(&transport)).unwrap();
    let resolver = StubResolver::default();

    for series in ["cvm.itr.2024", "cvm.itr.33000167000101.3.01"] {
        let req = ProviderRequest {
            topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
            as_of_date: ts("2024-12-01T00:00:00Z"),
            start: Some(date(2024, 1, 1)),
            end: Some(date(2024, 12, 31)),
        };
        let q = provider.transform_query(&req).unwrap();
        let raw = provider.extract_raw(&q).await.unwrap();
        let ProviderOutput::MacroObservations(obs) =
            provider.transform_data(raw, &resolver).unwrap()
        else {
            panic!("expected MacroObservations");
        };
        let expected_len = if series == "cvm.itr.2024" { 7 } else { 3 };
        assert_eq!(obs.len(), expected_len, "series={series}");
        let mut unique = std::collections::BTreeSet::new();
        for o in &obs {
            assert!(
                unique.insert((
                    o.series_id.as_str().to_owned(),
                    o.observation_date,
                    o.vintage_id.as_str().to_owned()
                )),
                "duplicate bitemporal key emitted: {:?}",
                o.series_id
            );
        }
    }
}

#[test]
fn latest_only_cvm_archive_yields_explicit_pit_gap_when_restated_after_as_of() {
    // Official CVM ZIP archives keep only the latest revision (VERSAO = 2).
    // If VERSAO = 2 was filed after `as_of`, the superseded VERSAO = 1 is absent,
    // so a strict PIT query at `as_of` yields an empty gap (never leaking v2 or fabricating v1).
    let csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n",
        "33.000.167/0001-01;2024-12-31;2;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;2025-05-15;3.01;Receita;520000;S\n",
    );
    let zip = build_win1252_zip(&[("dfp_cia_aberta_DRE_con_2024.csv", csv)]);

    let before_restatement = parse_statement_zip(
        CvmDataset::Dfp,
        &zip,
        &CvmStatementFilter {
            as_of_date: Some(ts("2025-04-01T00:00:00Z")),
            ..CvmStatementFilter::default()
        },
    )
    .unwrap();
    assert!(
        before_restatement.rows.is_empty(),
        "restated v2 filed 2025-05-15 must yield an explicit PIT gap at 2025-04-01"
    );

    // Intraday on `DT_RECEB = 2025-05-15` (date-only): still NOT visible (Rule D3).
    let intraday_restatement = parse_statement_zip(
        CvmDataset::Dfp,
        &zip,
        &CvmStatementFilter {
            as_of_date: Some(ts("2025-05-15T23:59:59Z")),
            ..CvmStatementFilter::default()
        },
    )
    .unwrap();
    assert!(intraday_restatement.rows.is_empty());

    // Visible starting at 00:00 America/Sao_Paulo of 2025-05-16 (03:00:00Z).
    let after_restatement = parse_statement_zip(
        CvmDataset::Dfp,
        &zip,
        &CvmStatementFilter {
            as_of_date: Some(ts("2025-05-16T03:00:00Z")),
            ..CvmStatementFilter::default()
        },
    )
    .unwrap();
    assert_eq!(after_restatement.rows.len(), 1);
    assert_eq!(after_restatement.rows[0].version, 2);
    assert_eq!(
        after_restatement.rows[0].vintage_id.as_str(),
        "2024-12-31.v2"
    );
}

#[test]
fn cvm_timestamp_sao_paulo_dst_and_no_intraday_lookahead() {
    // R3-3 required SPEC-0010 A1 vectors:
    // 1. Date-only during BRT (UTC-3): 2024-03-28 -> 2024-03-29T03:00:00Z.
    assert_eq!(
        parse_cvm_timestamp(b"2024-03-28").unwrap(),
        ts("2024-03-29T03:00:00Z")
    );
    // 2. Date-only during historical BRST (UTC-2): 2018-02-10 -> 2018-02-11T02:00:00Z.
    assert_eq!(
        parse_cvm_timestamp(b"2018-02-10").unwrap(),
        ts("2018-02-11T02:00:00Z")
    );
    // 3. Local wall-clock timestamp (no offset): America/Sao_Paulo -> UTC, never raw UTC.
    assert_eq!(
        parse_cvm_timestamp(b"2024-03-28 18:30:15").unwrap(),
        ts("2024-03-28T21:30:15Z")
    );

    // End-to-end DFP PIT visibility check for date-only DT_RECEB = 2024-03-28:
    let csv_date_only = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n",
        "33.000.167/0001-01;2023-12-31;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2023-01-01;2023-12-31;2024-03-28;3.01;Receita;500000;S\n",
    );
    let zip_date_only = build_win1252_zip(&[("dfp_2023.csv", csv_date_only)]);
    for cutoff in [
        "2024-03-28T00:00:00Z",
        "2024-03-28T23:59:59Z",
        "2024-03-29T02:59:59Z",
    ] {
        let res = parse_statement_zip(
            CvmDataset::Dfp,
            &zip_date_only,
            &CvmStatementFilter {
                as_of_date: Some(ts(cutoff)),
                ..CvmStatementFilter::default()
            },
        )
        .unwrap();
        assert!(
            res.rows.is_empty(),
            "date-only DT_RECEB=2024-03-28 must NOT be visible at {cutoff}"
        );
    }
    let visible = parse_statement_zip(
        CvmDataset::Dfp,
        &zip_date_only,
        &CvmStatementFilter {
            as_of_date: Some(ts("2024-03-29T03:00:00Z")),
            ..CvmStatementFilter::default()
        },
    )
    .unwrap();
    assert_eq!(visible.rows.len(), 1);
    assert_eq!(visible.rows[0].known_at, ts("2024-03-29T03:00:00Z"));

    // End-to-end DFP PIT visibility check for wall-clock DT_RECEB = 2024-03-28 18:30:15 (BRT):
    let csv_wall = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n",
        "33.000.167/0001-01;2023-12-31;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Demonstração do Resultado;REAL;MIL;ÚLTIMO;2023-01-01;2023-12-31;2024-03-28 18:30:15;3.01;Receita;500000;S\n",
    );
    let zip_wall = build_win1252_zip(&[("dfp_wall_2023.csv", csv_wall)]);
    for cutoff in ["2024-03-28T18:30:15Z", "2024-03-28T21:30:14Z"] {
        let res = parse_statement_zip(
            CvmDataset::Dfp,
            &zip_wall,
            &CvmStatementFilter {
                as_of_date: Some(ts(cutoff)),
                ..CvmStatementFilter::default()
            },
        )
        .unwrap();
        assert!(
            res.rows.is_empty(),
            "18:30:15 BRT must NOT be visible at {cutoff}"
        );
    }
    let visible_wall = parse_statement_zip(
        CvmDataset::Dfp,
        &zip_wall,
        &CvmStatementFilter {
            as_of_date: Some(ts("2024-03-28T21:30:15Z")),
            ..CvmStatementFilter::default()
        },
    )
    .unwrap();
    assert_eq!(visible_wall.rows.len(), 1);
    assert_eq!(visible_wall.rows[0].known_at, ts("2024-03-28T21:30:15Z"));
}

#[tokio::test(start_paused = true)]
async fn cvm_vintage_id_disambiguates_comparative_filings_and_orders_numerically() {
    // R3-5: Comparative PENÚLTIMO rows for the same `DT_FIM_EXERC = 2023-12-31` reported
    // in Q1 (`DT_REFER = 2024-03-31`) and Q2 (`DT_REFER = 2024-06-30`) ITR filings must
    // carry distinct `vintage_id`s (`2024-03-31.v1` vs `2024-06-30.v1`), never colliding on `v1`.
    let csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n",
        "33.000.167/0001-01;2024-03-31;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Balanço Patrimonial Ativo;REAL;MIL;PENÚLTIMO;;2023-12-31;2024-05-14;1;Ativo Total;1050000;S\n",
        "33.000.167/0001-01;2024-06-30;1;PETROLEO BRASILEIRO S.A.;9512;DF Consolidado - Balanço Patrimonial Ativo;REAL;MIL;PENÚLTIMO;;2023-12-31;2024-08-09;1;Ativo Total;1052000;S\n",
    );
    let zip = build_win1252_zip(&[("itr_cia_aberta_BPA_con_2024.csv", csv)]);

    let parsed =
        parse_statement_zip(CvmDataset::Itr, &zip, &CvmStatementFilter::default()).unwrap();
    assert_eq!(parsed.rows.len(), 2);
    assert_eq!(parsed.rows[0].observation_date, date(2023, 12, 31));
    assert_eq!(parsed.rows[1].observation_date, date(2023, 12, 31));
    assert_eq!(parsed.rows[0].vintage_id.as_str(), "2024-03-31.v1");
    assert_eq!(parsed.rows[1].vintage_id.as_str(), "2024-06-30.v1");
    assert_ne!(parsed.rows[0].vintage_id, parsed.rows[1].vintage_id);

    // Full TET transform also preserves both distinct `vintage_id`s on the same series + obs_date.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(zip));
    let provider = CvmDadosAbertos::new(gateway(&t)).unwrap();
    let req = ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new("cvm.itr.2024").unwrap()),
        as_of_date: ts("2024-12-01T00:00:00Z"),
        start: Some(date(2023, 1, 1)),
        end: Some(date(2024, 12, 31)),
    };
    let q = provider.transform_query(&req).unwrap();
    let raw = provider.extract_raw(&q).await.unwrap();
    let ProviderOutput::MacroObservations(obs) = provider
        .transform_data(raw, &StubResolver::default())
        .unwrap()
    else {
        panic!("expected MacroObservations");
    };
    assert_eq!(obs.len(), 2);
    assert_eq!(obs[0].series_id, obs[1].series_id);
    assert_eq!(obs[0].observation_date, obs[1].observation_date);
    assert_eq!(obs[0].vintage_id.as_str(), "2024-03-31.v1");
    assert_eq!(obs[1].vintage_id.as_str(), "2024-06-30.v1");

    // Numeric ordering: `v10` sorts after `v2`, and later `DT_REFER` sorts after earlier `DT_REFER`.
    let v2 = vintage_id_from_filing(date(2024, 12, 31), 2).unwrap();
    let v10 = vintage_id_from_filing(date(2024, 12, 31), 10).unwrap();
    assert_eq!(
        compare_cvm_vintage_ids(&v10, &v2),
        std::cmp::Ordering::Greater
    );
    assert_eq!(compare_cvm_vintage_ids(&v2, &v10), std::cmp::Ordering::Less);
    let q1_v9 = vintage_id_from_filing(date(2024, 3, 31), 9).unwrap();
    let q2_v1 = vintage_id_from_filing(date(2024, 6, 30), 1).unwrap();
    assert_eq!(
        compare_cvm_vintage_ids(&q2_v1, &q1_v9),
        std::cmp::Ordering::Greater
    );
}

#[test]
fn oversized_csv_line_returns_typed_parse_error() {
    let mut big_line = String::from(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;DT_RECEB;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\n",
    );
    big_line.push_str("33.000.167/0001-01;2024-12-31;1;\"");
    big_line.push_str(&"A".repeat(1024 * 1024 + 64));
    big_line.push_str(
        "\";9512;DRE;REAL;MIL;ÚLTIMO;2024-01-01;2024-12-31;2025-03-01;3.01;Receita;100;S\n",
    );
    let err =
        for_each_statement_row_zip(CvmDataset::Dfp, big_line.as_bytes(), |_| Ok(())).unwrap_err();
    assert!(err.to_string().contains("limit"), "{err}");
}

#[test]
fn cvm_ipe_protocol_and_meta_id_doc_prevent_same_day_vintage_collisions() {
    // F4: Two Fatos Relevantes filed on the same day with `Versao = 1` must produce
    // distinct `vintage_id`s from `Protocolo_Entrega`; missing protocol falls back to
    // `<DT_REFER>.v<VERSAO>`.
    let ipe_csv = concat!(
        "CNPJ_Companhia;Nome_Companhia;Codigo_CVM;Data_Referencia;Categoria;Tipo;Especie;Assunto;Data_Entrega;Tipo_Apresentacao;Protocolo_Entrega;Versao;Link_Download\r\n",
        "07.594.978/0001-78;SMARTFIT S.A.;25780;2025-06-15;Fato Relevante;-;Aquisição;Fato Relevante A;2025-06-15;AP;025780IPE150620250100000111-01;1;https://rad.cvm.gov.br/ipe/111\r\n",
        "07.594.978/0001-78;SMARTFIT S.A.;25780;2025-06-15;Fato Relevante;-;Guidance;Fato Relevante B;2025-06-15;AP;025780IPE150620250100000222-02;1;https://rad.cvm.gov.br/ipe/222\r\n",
        "07.594.978/0001-78;SMARTFIT S.A.;25780;2025-06-15;Fato Relevante;-;Outro;Fato Relevante Sem Protocolo;2025-06-15;AP;;1;https://rad.cvm.gov.br/ipe/333\r\n",
    );
    let ipe_zip = build_win1252_zip(&[("ipe_cia_aberta_2025.csv", ipe_csv)]);
    let ipe = parse_ipe_zip(&ipe_zip, &CvmIpeFilter::default()).unwrap();
    assert_eq!(ipe.documents.len(), 3);
    assert_eq!(
        ipe.documents[0].vintage_id.as_str(),
        "025780IPE150620250100000111-01"
    );
    assert_eq!(
        ipe.documents[1].vintage_id.as_str(),
        "025780IPE150620250100000222-02"
    );
    assert_ne!(ipe.documents[0].vintage_id, ipe.documents[1].vintage_id);
    assert_eq!(ipe.documents[2].vintage_id.as_str(), "2025-06-15.v1");

    // FRE/FCA metadata uses `ID_DOC` when present and falls back to `<DT_REFER>.v<VERSAO>`.
    let fre_csv = concat!(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\n",
        "33.000.167/0001-01;2025-01-01;1;PETROBRAS S.A.;9512;FRE;140111;2025-05-30;https://rad.cvm.gov.br/fre/140111\n",
        "33.000.167/0001-01;2025-01-01;1;PETROBRAS S.A.;9512;FRE;140222;2025-05-30;https://rad.cvm.gov.br/fre/140222\n",
        "33.000.167/0001-01;2025-01-01;1;PETROBRAS S.A.;9512;FRE;;2025-05-30;https://rad.cvm.gov.br/fre/none\n",
    );
    let fre_zip = build_win1252_zip(&[("fre_cia_aberta_2025.csv", fre_csv)]);
    let fre = parse_filing_meta_zip(CvmDataset::Fre, &fre_zip, None, None, None).unwrap();
    assert_eq!(fre.filings.len(), 3);
    assert_eq!(fre.filings[0].vintage_id.as_str(), "140111");
    assert_eq!(fre.filings[1].vintage_id.as_str(), "140222");
    assert_ne!(fre.filings[0].vintage_id, fre.filings[1].vintage_id);
    assert_eq!(fre.filings[2].vintage_id.as_str(), "2025-01-01.v1");
}

// ---------------------------------------------------------------------------------------
// FCA cadastral sections and the B3 ticker -> issuer link (vertical slice 2, PR4a).
//
// SYNTHETIC FIXTURES: every row below is invented. The CSV headers are the verbatim
// literals of the real `fca_cia_aberta_2026.zip` (checked against CVM Dados Abertos and
// `FCA/META/fca_cia_aberta.zip` on 2026-12-09); names, addresses, websites, document ids,
// tickers prefixed `ZZ` and dates are made up. CNPJs and CVM codes are public registry ids
// already used by this file. No real CVM row is committed.
// ---------------------------------------------------------------------------------------

const FCA_INDEX_HEADER: &str =
    "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\r\n";
const FCA_GERAL_HEADER: &str = "CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;Data_Nome_Empresarial;Nome_Empresarial_Anterior;Data_Constituicao;Codigo_CVM;Data_Registro_CVM;Categoria_Registro_CVM;Data_Categoria_Registro_CVM;Situacao_Registro_CVM;Data_Situacao_Registro_CVM;Pais_Origem;Pais_Custodia_Valores_Mobiliarios;Setor_Atividade;Descricao_Atividade;Situacao_Emissor;Data_Situacao_Emissor;Especie_Controle_Acionario;Data_Especie_Controle_Acionario;Dia_Encerramento_Exercicio_Social;Mes_Encerramento_Exercicio_Social;Data_Alteracao_Exercicio_Social;Pagina_Web\r\n";
const FCA_ENDERECO_HEADER: &str = "CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;Tipo_Endereco;Logradouro;Complemento;Bairro;Cidade;Sigla_UF;Pais;CEP;Caixa_Postal;DDI_Telefone;DDD_Telefone;Telefone;DDI_Fax;DDD_Fax;Fax;Email\r\n";
const FCA_VM_HEADER: &str = "CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;Valor_Mobiliario;Sigla_Classe_Acao_Preferencial;Classe_Acao_Preferencial;Codigo_Negociacao;Composicao_BDR_Unit;Mercado;Sigla_Entidade_Administradora;Entidade_Administradora;Data_Inicio_Negociacao;Data_Fim_Negociacao;Segmento;Data_Inicio_Listagem;Data_Fim_Listagem\r\n";
/// Ignored section whose header also has `Tipo_Endereco`/`Logradouro` (must not be read
/// as addresses).
const FCA_DRI_HEADER: &str = "CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;Tipo_Responsavel;Responsavel;CPF_Responsavel;Tipo_Endereco;Logradouro;Complemento;Bairro;Cidade;Sigla_UF;UF;Pais;CEP;DDI_Telefone;DDD_Telefone;Telefone;DDI_Fax;DDD_Fax;Fax;Email;Data_Inicio_Atuacao;Data_Fim_Atuacao\r\n";

const CNPJ_ITAU_MASKED: &str = "60.872.504/0001-23";

/// One synthetic `valor_mobiliario` row (18 columns, `Data_Referencia = 2026-01-01`).
#[allow(clippy::too_many_arguments)]
fn vm_row(
    cnpj: &str,
    version: u32,
    doc: &str,
    kind: &str,
    class_code: &str,
    class_name: &str,
    ticker: &str,
    market: &str,
    operator: &str,
    start: &str,
    end: &str,
    segment: &str,
) -> String {
    let operator_name = if operator == "B3" {
        "B3 S.A. - Brasil, Bolsa, Balcão."
    } else {
        ""
    };
    format!(
        "{cnpj};2026-01-01;{version};{doc};SYNTHETIC ISSUER S.A.;{kind};{class_code};{class_name};{ticker};;{market};{operator};{operator_name};{start};{end};{segment};{start};{end}\r\n"
    )
}

fn equity(
    cnpj: &str,
    version: u32,
    doc: &str,
    kind: &str,
    ticker: &str,
    start: &str,
    end: &str,
) -> String {
    vm_row(
        cnpj, version, doc, kind, "", "", ticker, "Bolsa", "B3", start, end, "Básico",
    )
}

/// The synthetic 2026 FCA archive shared by the link tests.
fn synthetic_fca_zip() -> Vec<u8> {
    const ON: &str = "Ações Ordinárias";
    const PN: &str = "Ações Preferenciais";
    let p = CNPJ_PETROBRAS_MASKED;
    let v = CNPJ_VALE_MASKED;
    let s = CNPJ_SMARTFIT_MASKED;
    let i = CNPJ_ITAU_MASKED;

    let index = [
        FCA_INDEX_HEADER,
        "33.000.167/0001-01;2026-01-01;1;SYNTHETIC PETRO S.A.;009512;FCA;900001;2026-04-17;https://synthetic.example/fca/900001\r\n",
        "33.592.510/0001-54;2026-01-01;1;SYNTHETIC MINERACAO S.A.;004170;FCA;900002;2026-04-20;https://synthetic.example/fca/900002\r\n",
        // VALE v2 is deliberately missing from the index (CVM code falls back to `geral`).
        "07.594.978/0001-78;2026-01-01;1;SYNTHETIC FITNESS S.A.;025780;FCA;900004;2026-05-01;https://synthetic.example/fca/900004\r\n",
        "60.872.504/0001-23;2026-01-01;1;SYNTHETIC BANCO S.A.;019348;FCA;900005;2026-05-02;https://synthetic.example/fca/900005\r\n",
        "60.872.504/0001-23;2026-01-01;2;SYNTHETIC BANCO S.A.;019348;FCA;900006;2026-07-09;https://synthetic.example/fca/900006\r\n",
        // ITAU v3 (newest filing): index and `geral` only, no `valor_mobiliario` rows
        // (delisted), so no code of ITAU v2 may still link.
        "60.872.504/0001-23;2026-01-01;3;SYNTHETIC BANCO S.A.;019348;FCA;900007;2026-11-20;https://synthetic.example/fca/900007\r\n",
    ]
    .concat();

    let geral = [
        FCA_GERAL_HEADER,
        "33.000.167/0001-01;2026-01-01;1;900001;SYNTHETIC PETRÓLEO S.A.;;;1953-10-03;009512;1977-07-20;Categoria A;2010-01-01;Ativo;1977-07-20;Brasil;Brasil;Petróleo e Gás;Pesquisa e lavra, especialmente \"exploração\" sintética, atividade fictícia;Fase Operacional;1977-07-20;Estatal Holding;;31;12;;https://synthetic.example/petro\r\n",
        "33.592.510/0001-54;2026-01-01;1;900002;SYNTHETIC MINERAÇÃO ANTIGA S.A.;;;1942-06-01;004170;1970-01-01;Categoria A;2010-01-01;Ativo;1970-01-01;Brasil;Brasil;Extração Mineral;Mineração fictícia;Fase Operacional;1970-01-01;Privado;;31;12;;\r\n",
        "33.592.510/0001-54;2026-01-01;2;900003;SYNTHETIC MINERAÇÃO NOVA S.A.;;;1942-06-01;004170;1970-01-01;Categoria A;2010-01-01;Ativo;1970-01-01;Brasil;Brasil;Extração Mineral;Mineração fictícia;Fase Operacional;1970-01-01;Privado;;31;12;;https://synthetic.example/vale\r\n",
        "60.872.504/0001-23;2026-01-01;3;900007;SYNTHETIC BANCO S.A.;;;1943-01-01;019348;1970-01-01;Categoria A;2010-01-01;Ativo;1970-01-01;Brasil;Brasil;Bancos;Banco fictício;Fase Operacional;1970-01-01;Privado;;31;12;;\r\n",
    ]
    .concat();

    let endereco = [
        FCA_ENDERECO_HEADER,
        "33.000.167/0001-01;2026-01-01;1;900001;SYNTHETIC PETRÓLEO S.A.;Endereço para Correspondência;Rua Postal Sintética, 28;Torre A;Centro;Rio de Janeiro;RJ;Brasil;20000000;;;21;00000000;;;;contato@synthetic.example\r\n",
        "33.000.167/0001-01;2026-01-01;1;900001;SYNTHETIC PETRÓLEO S.A.;Endereço da Sede;Av. República Sintética, nº 65;sala \"I\", 24º andar;Centro;Rio de Janeiro;RJ;Brasil;20031170;;;21;00000000;;;;contato@synthetic.example\r\n",
    ]
    .concat();

    let dri = [
        FCA_DRI_HEADER,
        "33.000.167/0001-01;2026-01-01;1;900001;SYNTHETIC PETRÓLEO S.A.;Diretor;Pessoa Fictícia;00000000000;Endereço da Sede;Rua Errada, 1;;Centro;Lugar Nenhum;RJ;RJ;Brasil;00000000;;;;;;;dri@synthetic.example;2020-01-01;\r\n",
    ]
    .concat();

    let vm = [
        FCA_VM_HEADER.to_owned(),
        // PETRO v1: ON + PN on B3, a debenture without a ticker.
        vm_row(
            p,
            1,
            "900001",
            ON,
            "",
            "",
            "PETR3",
            "Bolsa",
            "B3",
            "2018-05-14",
            "",
            "Nível 2 de Governança Corporativa",
        ),
        vm_row(
            p,
            1,
            "900001",
            PN,
            "",
            "",
            "PETR4",
            "Bolsa",
            "B3",
            "2018-05-14",
            "",
            "Nível 2 de Governança Corporativa",
        ),
        vm_row(
            p,
            1,
            "900001",
            "Debêntures",
            "",
            "",
            "",
            "Balcão Não-Organizado",
            "B3",
            "2019-02-12",
            "",
            "Básico",
        ),
        // VALE v1 (older version): codes dropped or kept in v2.
        equity(v, 1, "900002", ON, "ZZOLD3", "2000-01-03", ""),
        equity(v, 1, "900002", ON, "ZZSHIFT3", "2000-01-03", ""),
        // VALE v2 (latest).
        equity(v, 2, "900003", ON, "ZZNEW3", "2026-02-02", ""),
        equity(v, 2, "900003", ON, "ZZCLS3", "2010-01-04", "2026-03-02"),
        equity(v, 2, "900003", ON, "ZZDUP3", "2015-01-05", ""),
        equity(v, 2, "900003", ON, "ZZRO3", "2020-12-17", "2026-05-28"),
        vm_row(
            v,
            2,
            "900003",
            ON,
            "",
            "",
            "ZZRO3",
            "Bolsa",
            "B3",
            "2026-05-28",
            "",
            "Novo Mercado",
        ),
        equity(v, 2, "900003", "Units", "ZZUNT11", "2016-01-04", ""),
        // SMART v1.
        equity(s, 1, "900004", ON, "ZZDUP3", "2021-01-04", ""),
        equity(s, 1, "900004", ON, "ZZSHIFT3", "2026-03-02", ""),
        vm_row(
            s,
            1,
            "900004",
            PN,
            "PNA",
            "Preferencial Classe A",
            "ZZPNA5",
            "Bolsa",
            "B3",
            "1994-07-04",
            "",
            "Básico",
        ),
        vm_row(
            s,
            1,
            "900004",
            ON,
            "",
            "",
            "ZZOTC3",
            "Balcão Organizado",
            "B3",
            "1998-06-30",
            "",
            "Básico",
        ),
        equity(s, 1, "900004", ON, "ZZBAD3", "2023-10-11", ""),
        vm_row(
            s,
            1,
            "900004",
            PN,
            "ONA",
            "Ordinária Classe A",
            "ZZBAD3",
            "Bolsa",
            "B3",
            "2023-10-11",
            "",
            "Básico",
        ),
        vm_row(
            s,
            1,
            "900004",
            ON,
            "",
            "",
            "N/A",
            "Balcão Não-Organizado",
            "",
            "",
            "",
            "",
        ),
        // ITAU v1 lists ZZGONE4; v2 (latest) no longer does.
        equity(i, 1, "900005", PN, "ZZGONE4", "2001-01-02", ""),
        equity(i, 2, "900006", ON, "ZZKEEP3", "2001-01-02", ""),
    ]
    .concat();

    build_win1252_zip(&[
        ("fca_cia_aberta_2026.csv", index.as_str()),
        (
            "fca_cia_aberta_auditor_2026.csv",
            "CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;Auditor\r\n",
        ),
        ("fca_cia_aberta_dri_2026.csv", dri.as_str()),
        ("fca_cia_aberta_endereco_2026.csv", endereco.as_str()),
        ("fca_cia_aberta_geral_2026.csv", geral.as_str()),
        ("fca_cia_aberta_valor_mobiliario_2026.csv", vm.as_str()),
    ])
}

/// An archive with no rows (for link inputs refused before any row is read).
fn empty_fca_archive() -> FcaArchive {
    FcaArchive {
        archive_sha256: [0; 32],
        archive_sha256_hex: String::new(),
        filings: Vec::new(),
        general: Vec::new(),
        addresses: Vec::new(),
        securities: Vec::new(),
        stats: Default::default(),
    }
}

fn link_in_archive(ticker: &str, on: Date) -> Result<IssuerLink, LinkError> {
    let filter = FcaFilter {
        ticker: Some(ticker.to_owned()),
        ..FcaFilter::default()
    };
    match parse_fca_zip(&synthetic_fca_zip(), &filter) {
        Ok(archive) => link_ticker_to_issuer(&archive, ticker, on),
        // An invalid ticker is refused by the filter; mirror the link error for the test.
        Err(_) => link_ticker_to_issuer(&empty_fca_archive(), ticker, on),
    }
}

#[test]
fn fca_verified_layout_parses_profile_windows1252_and_source_dates() {
    let zip_bytes = synthetic_fca_zip();
    let petro = Cnpj::parse(CNPJ_PETROBRAS_MASKED).unwrap();
    let archive = parse_fca_zip(
        &zip_bytes,
        &FcaFilter {
            cnpj: Some(petro.clone()),
            ..FcaFilter::default()
        },
    )
    .unwrap();
    assert_eq!(archive.archive_sha256, sha256_bytes(&zip_bytes));
    assert_eq!(archive.archive_sha256_hex, sha256_hex(&zip_bytes));
    // Only PETRO rows, from the four read sections (the `dri` section is ignored even
    // though its header has address columns).
    assert_eq!(archive.filings.len(), 1);
    assert_eq!(archive.general.len(), 1);
    assert_eq!(archive.addresses.len(), 2);
    assert_eq!(archive.securities.len(), 3);
    assert!(archive
        .addresses
        .iter()
        .all(|a| a.street != "Rua Errada, 1"));
    assert_eq!(archive.stats.files_read, 4);
    assert_eq!(archive.stats.rows_kept, 7);

    // D3: the index exposes the published receipt date and the connector instant (start of
    // DT_RECEB + 1 in America/Sao_Paulo, UTC-3), and nothing else.
    let filing = &archive.filings[0];
    assert_eq!(filing.cvm_code.as_str(), "009512");
    assert_eq!(filing.reference_date, date(2026, 1, 1));
    assert_eq!(filing.version, 1);
    assert_eq!(filing.doc_id, "900001");
    assert_eq!(filing.received_date, date(2026, 4, 17));
    assert_eq!(filing.source_known_at, ts("2026-04-18T03:00:00Z"));

    // Profile: geral + head office (not the first address row), Windows-1252 decoded,
    // mid-field quotes kept verbatim.
    let profile = archive.profile(&petro).unwrap();
    assert_eq!(profile.name, "SYNTHETIC PETRÓLEO S.A.");
    assert_eq!(profile.cvm_code.as_ref().unwrap().as_str(), "009512");
    assert_eq!(profile.sector, "Petróleo e Gás");
    assert_eq!(
        profile.activity,
        "Pesquisa e lavra, especialmente \"exploração\" sintética, atividade fictícia"
    );
    assert_eq!(
        profile.website.as_deref(),
        Some("https://synthetic.example/petro")
    );
    assert_eq!(profile.fiscal_year_end_month, Some(12));
    let address = profile.address.as_ref().unwrap();
    assert!(address.is_head_office());
    assert_eq!(address.address_type, "Endereço da Sede");
    assert_eq!(
        address.one_line(),
        "Av. República Sintética, nº 65, sala \"I\", 24º andar, Centro, Rio de Janeiro, RJ, 20031170, Brasil"
    );
    assert_eq!(profile.filing.as_ref(), Some(filing));

    // Security rows: CVM code joined from the index, every listing column kept.
    let pn = archive
        .securities
        .iter()
        .find(|r| r.ticker == "PETR4")
        .unwrap();
    assert_eq!(pn.cvm_code.as_ref().unwrap().as_str(), "009512");
    assert_eq!(pn.security_type, "Ações Preferenciais");
    assert_eq!(pn.share_class().as_deref(), Some("PN"));
    assert_eq!(pn.market, "Bolsa");
    assert_eq!(pn.market_operator, "B3");
    assert_eq!(pn.segment, "Nível 2 de Governança Corporativa");
    assert_eq!(pn.trading_start, Some(date(2018, 5, 14)));
    assert_eq!(pn.trading_end, None);
    assert_eq!(pn.listing_start, Some(date(2018, 5, 14)));
    let debenture = archive
        .securities
        .iter()
        .find(|r| r.security_type == "Debêntures")
        .unwrap();
    assert_eq!(debenture.share_class(), None);
    assert!(!debenture.is_b3_exchange());

    // A version missing from the index: CVM code from `geral`, profile from the latest
    // `geral` version, and no filing (no invented source date).
    let vale = Cnpj::parse(CNPJ_VALE_MASKED).unwrap();
    let all = parse_fca_zip(&zip_bytes, &FcaFilter::default()).unwrap();
    let vale_profile = all.profile(&vale).unwrap();
    assert_eq!(vale_profile.name, "SYNTHETIC MINERAÇÃO NOVA S.A.");
    assert_eq!(vale_profile.version, 2);
    assert_eq!(vale_profile.filing, None);
    assert_eq!(vale_profile.address, None);
    let zznew = all
        .securities
        .iter()
        .find(|r| r.ticker == "ZZNEW3")
        .unwrap();
    assert_eq!(zznew.cvm_code.as_ref().unwrap().as_str(), "004170");
    // A `geral`-only newest filing still yields a profile (no address, index dates kept).
    let itau_profile = all
        .profile(&Cnpj::parse(CNPJ_ITAU_MASKED).unwrap())
        .unwrap();
    assert_eq!(itau_profile.version, 3);
    assert_eq!(itau_profile.address, None);
    assert_eq!(
        itau_profile.filing.as_ref().map(|f| f.received_date),
        Some(date(2026, 11, 20))
    );
}

#[test]
fn fca_ticker_links_exactly_one_issuer_with_share_class() {
    let on = date(2026, 12, 9);
    let petro = Cnpj::parse(CNPJ_PETROBRAS_MASKED).unwrap();

    let pn = link_in_archive("PETR4", on).unwrap();
    assert_eq!(pn.cnpj, petro);
    assert_eq!(pn.cvm_code.as_ref().unwrap().as_str(), "009512");
    assert_eq!(pn.ticker, "PETR4");
    assert_eq!(pn.share_class.as_deref(), Some("PN"));
    assert_eq!((pn.reference_date, pn.version), (date(2026, 1, 1), 1));
    assert_eq!(pn.doc_id, "900001");

    // Case-insensitive input, ON class.
    let on_class = link_in_archive(" petr3 ", on).unwrap();
    assert_eq!(on_class.cnpj, petro);
    assert_eq!(on_class.ticker, "PETR3");
    assert_eq!(on_class.share_class.as_deref(), Some("ON"));

    // A published preferred class code wins over the generic PN; units map to UNT.
    let pna = link_in_archive("ZZPNA5", on).unwrap();
    assert_eq!(pna.cnpj, Cnpj::parse(CNPJ_SMARTFIT_MASKED).unwrap());
    assert_eq!(pna.share_class.as_deref(), Some("PNA"));
    let unit = link_in_archive("ZZUNT11", on).unwrap();
    assert_eq!(unit.share_class.as_deref(), Some("UNT"));

    // Closed and reopened on the same day (segment change): exactly one open row on
    // every date, so the link stays unique and follows the open row.
    let before = link_in_archive("ZZRO3", date(2026, 5, 27)).unwrap();
    assert_eq!(before.segment, "Básico");
    assert_eq!(before.trading_end, Some(date(2026, 5, 28)));
    let after = link_in_archive("ZZRO3", date(2026, 5, 28)).unwrap();
    assert_eq!(after.segment, "Novo Mercado");
    assert_eq!(after.trading_start, Some(date(2026, 5, 28)));
    assert_eq!(after.cnpj, Cnpj::parse(CNPJ_VALE_MASKED).unwrap());
}

#[test]
fn fca_ticker_link_refuses_two_issuers() {
    let err = link_in_archive("ZZDUP3", date(2026, 12, 9)).unwrap_err();
    assert_eq!(
        err,
        LinkError::Ambiguous {
            ticker: "ZZDUP3".to_owned(),
            cnpjs: vec![
                Cnpj::parse(CNPJ_SMARTFIT_MASKED).unwrap(),
                Cnpj::parse(CNPJ_VALE_MASKED).unwrap(),
            ],
        }
    );
    // Before the second issuer opened its window, the link is unique.
    let early = link_in_archive("ZZDUP3", date(2020, 6, 1)).unwrap();
    assert_eq!(early.cnpj, Cnpj::parse(CNPJ_VALE_MASKED).unwrap());
}

#[test]
fn fca_ticker_link_requires_an_open_trading_window() {
    // Window [2010-01-04, 2026-03-02): the end date itself is closed.
    assert!(link_in_archive("ZZCLS3", date(2026, 3, 1)).is_ok());
    for on in [date(2026, 3, 2), date(2026, 12, 9), date(2010, 1, 3)] {
        assert_eq!(
            link_in_archive("ZZCLS3", on).unwrap_err(),
            LinkError::NoOpenTradingWindow {
                ticker: "ZZCLS3".to_owned(),
                as_of_date: on,
            },
            "{on}"
        );
    }
    // Before the first trading day.
    assert!(matches!(
        link_in_archive("PETR4", date(2018, 5, 13)),
        Err(LinkError::NoOpenTradingWindow { .. })
    ));
}

#[test]
fn fca_ticker_link_reads_only_the_latest_fca_version_of_each_issuer() {
    let on = date(2026, 12, 9);
    // Listed only in an issuer's older version: not linked.
    assert_eq!(
        link_in_archive("ZZOLD3", on).unwrap_err(),
        LinkError::NotFound {
            ticker: "ZZOLD3".to_owned(),
            in_older_version: true,
        }
    );
    assert_eq!(
        link_in_archive("ZZGONE4", on).unwrap_err(),
        LinkError::NotFound {
            ticker: "ZZGONE4".to_owned(),
            in_older_version: true,
        }
    );
    // An older version of one issuer and the latest of another: unique, the latter.
    let shifted = link_in_archive("ZZSHIFT3", on).unwrap();
    assert_eq!(shifted.cnpj, Cnpj::parse(CNPJ_SMARTFIT_MASKED).unwrap());

    // The ticker filter keeps every version of a matching issuer, so the newer version
    // that dropped the code is still seen (otherwise v1 would look like the latest).
    let filtered = parse_fca_zip(
        &synthetic_fca_zip(),
        &FcaFilter {
            ticker: Some("ZZGONE4".to_owned()),
            ..FcaFilter::default()
        },
    )
    .unwrap();
    let versions: std::collections::BTreeSet<u32> =
        filtered.securities.iter().map(|r| r.version).collect();
    assert_eq!(versions, [1, 2].into_iter().collect());
    assert_eq!(filtered.filings.len(), 3);
    assert!(filtered
        .securities
        .iter()
        .all(|r| r.cnpj == Cnpj::parse(CNPJ_ITAU_MASKED).unwrap()));

    // Review fix (D1): the latest FCA *filing* counts, not the latest `valor_mobiliario`
    // version. ITAU v3 has index + `geral` rows and no securities, so ZZKEEP3 (open in
    // v2) must not link.
    assert_eq!(
        filtered.latest_versions().get("60872504000123"),
        Some(&(date(2026, 1, 1), 3))
    );
    assert_eq!(
        link_in_archive("ZZKEEP3", on).unwrap_err(),
        LinkError::NotFound {
            ticker: "ZZKEEP3".to_owned(),
            in_older_version: true,
        }
    );
    // Either source alone is enough to mark v3 as the latest filing.
    let keep = parse_fca_zip(
        &synthetic_fca_zip(),
        &FcaFilter {
            ticker: Some("ZZKEEP3".to_owned()),
            ..FcaFilter::default()
        },
    )
    .unwrap();
    let mut index_only = keep.clone();
    index_only.general.clear();
    let mut geral_only = keep.clone();
    geral_only.filings.clear();
    for archive in [&keep, &index_only, &geral_only] {
        assert!(matches!(
            link_ticker_to_issuer(archive, "ZZKEEP3", on),
            Err(LinkError::NotFound {
                in_older_version: true,
                ..
            })
        ));
    }
    // Control: without the newer filing rows, v2 is the latest and the code links.
    let mut securities_only = keep;
    securities_only.filings.clear();
    securities_only.general.clear();
    assert_eq!(
        link_ticker_to_issuer(&securities_only, "ZZKEEP3", on)
            .unwrap()
            .version,
        2
    );
}

#[test]
fn fca_ticker_link_rejects_otc_conflicts_and_bad_input() {
    let on = date(2026, 12, 9);
    // OTC (`Balcão Organizado`) is not the B3 exchange.
    assert_eq!(
        link_in_archive("ZZOTC3", on).unwrap_err(),
        LinkError::NotFound {
            ticker: "ZZOTC3".to_owned(),
            in_older_version: false,
        }
    );
    // One issuer, two open rows that disagree on the class.
    assert_eq!(
        link_in_archive("ZZBAD3", on).unwrap_err(),
        LinkError::ConflictingShareClass {
            ticker: "ZZBAD3".to_owned(),
            cnpj: Cnpj::parse(CNPJ_SMARTFIT_MASKED).unwrap(),
            classes: vec![Some("ON".to_owned()), Some("ONA".to_owned())],
        }
    );
    assert!(matches!(
        link_in_archive("ZZNONE3", on),
        Err(LinkError::NotFound {
            in_older_version: false,
            ..
        })
    ));
    for bad in ["N/A", "", "PETR-4", "ABCDEFGHIJKLM"] {
        assert_eq!(
            link_ticker_to_issuer(&empty_fca_archive(), bad, on).unwrap_err(),
            LinkError::InvalidTicker(bad.to_owned())
        );
    }
    assert!(parse_fca_zip(
        &synthetic_fca_zip(),
        &FcaFilter {
            ticker: Some("N/A".to_owned()),
            ..FcaFilter::default()
        }
    )
    .is_err());
}

#[test]
fn fca_parse_fails_closed_on_layout_drift_and_invalid_ids() {
    let vm_ok = format!(
        "{FCA_VM_HEADER}{}",
        equity(
            CNPJ_PETROBRAS_MASKED,
            1,
            "900001",
            "Ações Preferenciais",
            "PETR4",
            "2018-05-14",
            ""
        )
    );
    let parse = |entries: &[(&str, &str)]| {
        parse_fca_zip(&build_win1252_zip(entries), &FcaFilter::default())
    };
    assert!(parse(&[("fca_cia_aberta_valor_mobiliario_2026.csv", vm_ok.as_str())]).is_ok());

    // A renamed column (layout drift) is a parse error naming the column.
    let drifted = vm_ok.replace("Codigo_Negociacao", "Codigo_Ticker");
    let err = parse(&[("fca_cia_aberta_valor_mobiliario_2026.csv", drifted.as_str())]).unwrap_err();
    assert!(err.to_string().contains("CODIGO_NEGOCIACAO"), "{err}");

    // An invalid CNPJ check digit fails the parse (D1).
    let bad_cnpj = vm_ok.replace("33.000.167/0001-01", "33.000.167/0001-02");
    assert!(parse(&[(
        "fca_cia_aberta_valor_mobiliario_2026.csv",
        bad_cnpj.as_str()
    )])
    .is_err());

    // A malformed trading date fails the parse.
    let bad_date = vm_ok.replace("2018-05-14", "2018-13-14");
    assert!(parse(&[(
        "fca_cia_aberta_valor_mobiliario_2026.csv",
        bad_date.as_str()
    )])
    .is_err());

    // No `valor_mobiliario` entry, or a payload that is not a ZIP.
    assert!(parse(&[("fca_cia_aberta_geral_2026.csv", FCA_GERAL_HEADER)]).is_err());
    assert!(parse_fca_zip(vm_ok.as_bytes(), &FcaFilter::default()).is_err());
}

#[test]
fn fca_streaming_parse_of_200k_rows_keeps_only_the_selected_issuer() {
    const FILLER_ROWS: usize = 200_000;
    let mut zipped = Vec::with_capacity(4 * 1024 * 1024);
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut zipped));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("fca_cia_aberta_valor_mobiliario_2026.csv", opts)
            .unwrap();
        zw.write_all(&encode_win1252(FCA_VM_HEADER)).unwrap();
        let filler = [
            encode_win1252(&equity(
                CNPJ_VALE_MASKED,
                1,
                "900002",
                "Ações Ordinárias",
                "ZZFILL3",
                "2000-01-03",
                "",
            )),
            encode_win1252(&equity(
                CNPJ_SMARTFIT_MASKED,
                1,
                "900004",
                "Ações Preferenciais",
                "ZZFILL4",
                "2000-01-03",
                "",
            )),
        ];
        let mut chunk = Vec::with_capacity(64 * 1024);
        for i in 0..FILLER_ROWS {
            chunk.extend_from_slice(&filler[i % 2]);
            if i == FILLER_ROWS / 2 {
                chunk.extend_from_slice(&encode_win1252(&equity(
                    CNPJ_PETROBRAS_MASKED,
                    1,
                    "900001",
                    "Ações Preferenciais",
                    "PETR4",
                    "2018-05-14",
                    "",
                )));
            }
            if chunk.len() >= 60 * 1024 {
                zw.write_all(&chunk).unwrap();
                chunk.clear();
            }
        }
        zw.write_all(&chunk).unwrap();
        zw.finish().unwrap();
    }

    let t0 = Instant::now();
    let archive = parse_fca_zip(
        &zipped,
        &FcaFilter {
            ticker: Some("PETR4".to_owned()),
            ..FcaFilter::default()
        },
    )
    .unwrap();
    let elapsed = t0.elapsed();
    // Two streamed passes over the entry (issuer selection, then rows), one kept row.
    assert_eq!(archive.stats.files_read, 2);
    assert_eq!(archive.stats.rows_seen, 2 * (FILLER_ROWS as u64 + 1));
    assert_eq!(archive.securities.len(), 1);
    assert_eq!(archive.stats.rows_kept, 1);
    let link = link_ticker_to_issuer(&archive, "PETR4", date(2026, 12, 9)).unwrap();
    assert_eq!(link.cnpj.as_str(), CNPJ_PETROBRAS_RAW);
    println!(
        "FCA 200k-row valor_mobiliario streaming parse (2 passes): {:.2} ms, zip_bytes = {}",
        elapsed.as_secs_f64() * 1000.0,
        zipped.len()
    );

    // The line buffer is bounded: an unbalanced quote cannot grow it past the limit.
    let mut runaway = String::from(FCA_VM_HEADER);
    runaway.push_str("33.000.167/0001-01;2026-01-01;1;900001;\"");
    runaway.push_str(&"A".repeat(1024 * 1024 + 64));
    runaway.push_str("\r\n");
    let err = parse_fca_zip(
        &build_win1252_zip(&[("fca_cia_aberta_valor_mobiliario_2026.csv", runaway.as_str())]),
        &FcaFilter::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("limit"), "{err}");
}

/// The CVM line map of `sentinel-core` (code **and** normalized description) checked
/// against the literals read from the real DFP 2021-2025 and ITR 2025-2026 archives on
/// 2026-12-09 (Petrobras, consolidated and individual; Itaú and Banco do Brasil `3.01`).
#[test]
fn cvm_line_map_matches_real_dfp_literals_and_rejects_bank_plans() {
    use sentinel_core::fundamentals::lines::{layout_supported, match_rank, Market, LINES};
    use sentinel_core::fundamentals::Fact;

    let fact = |code: &str, label: &str, consolidation: &str| Fact {
        issuer_scheme: "cnpj".to_owned(),
        issuer_id: CNPJ_PETROBRAS_RAW.to_owned(),
        source: "cvm_dados_abertos".to_owned(),
        form: "DFP".to_owned(),
        filing_key: "dfp:2025-12-31:v1".to_owned(),
        taxonomy: "cvm".to_owned(),
        concept: code.to_owned(),
        concept_label: Some(label.to_owned()),
        consolidation: Some(consolidation.to_owned()),
        unit: "BRL".to_owned(),
        period_start: Some(date(2025, 1, 1)),
        period_end: date(2025, 12, 31),
        value: 1.0,
        vintage_id: "2025-12-31.v1".to_owned(),
        known_at: ts("2026-03-06T03:00:00Z"),
        known_at_basis: "source_precision_unspecified".to_owned(),
        source_known_at: None,
    };
    // (code, DS_CONTA consolidated, DS_CONTA individual) exactly as published.
    let real: &[(&str, &str, &str)] = &[
        (
            "3.01",
            "Receita de Venda de Bens e/ou Serviços",
            "Receita de Venda de Bens e/ou Serviços",
        ),
        (
            "3.02",
            "Custo dos Bens e/ou Serviços Vendidos",
            "Custo dos Bens e/ou Serviços Vendidos",
        ),
        ("3.03", "Resultado Bruto", "Resultado Bruto"),
        (
            "3.04",
            "Despesas/Receitas Operacionais",
            "Despesas/Receitas Operacionais",
        ),
        (
            "3.05",
            "Resultado Antes do Resultado Financeiro e dos Tributos",
            "Resultado Antes do Resultado Financeiro e dos Tributos",
        ),
        ("3.06", "Resultado Financeiro", "Resultado Financeiro"),
        (
            "3.07",
            "Resultado Antes dos Tributos sobre o Lucro",
            "Resultado Antes dos Tributos sobre o Lucro",
        ),
        (
            "3.08",
            "Imposto de Renda e Contribuição Social sobre o Lucro",
            "Imposto de Renda e Contribuição Social sobre o Lucro",
        ),
        (
            "3.11",
            "Lucro/Prejuízo Consolidado do Período",
            "Lucro/Prejuízo do Período",
        ),
        (
            "3.11.01",
            "Atribuído a Sócios da Empresa Controladora",
            "Atribuído a Sócios da Empresa Controladora",
        ),
        ("1", "Ativo Total", "Ativo Total"),
        ("1.01", "Ativo Circulante", "Ativo Circulante"),
        (
            "1.01.01",
            "Caixa e Equivalentes de Caixa",
            "Caixa e Equivalentes de Caixa",
        ),
        ("2.01", "Passivo Circulante", "Passivo Circulante"),
        (
            "2.01.04",
            "Empréstimos e Financiamentos",
            "Empréstimos e Financiamentos",
        ),
        ("2.02", "Passivo Não Circulante", "Passivo Não Circulante"),
        (
            "2.02.01",
            "Empréstimos e Financiamentos",
            "Empréstimos e Financiamentos",
        ),
        (
            "2.03",
            "Patrimônio Líquido Consolidado",
            "Patrimônio Líquido",
        ),
        (
            "6.01",
            "Caixa Líquido Atividades Operacionais",
            "Caixa Líquido Atividades Operacionais",
        ),
        (
            "6.02",
            "Caixa Líquido Atividades de Investimento",
            "Caixa Líquido Atividades de Investimento",
        ),
        (
            "6.03",
            "Caixa Líquido Atividades de Financiamento",
            "Caixa Líquido Atividades de Financiamento",
        ),
    ];
    for &(code, con, ind) in real {
        for (label, consolidation) in [(con, "con"), (ind, "ind")] {
            let f = fact(code, label, consolidation);
            let matched = LINES
                .iter()
                .filter(|def| match_rank(def, Market::Br, &f, None).is_some())
                .count();
            assert_eq!(
                matched, 1,
                "{code} {consolidation} `{label}` must map to one line"
            );
        }
    }
    // EPS sub-accounts `3.99.0x.0y` are published as the bare class (`ON`, `PN`).
    for (code, class) in [
        ("3.99.01.01", "ON"),
        ("3.99.01.02", "PN"),
        ("3.99.02.01", "ON"),
        ("3.99.02.02", "PN"),
    ] {
        let f = fact(code, class, "con");
        let matched: Vec<&str> = LINES
            .iter()
            .filter(|def| match_rank(def, Market::Br, &f, Some(class)).is_some())
            .map(|def| def.id)
            .collect();
        assert_eq!(matched.len(), 1, "{code} {class}");
        let other = if class == "ON" { "PN" } else { "ON" };
        assert!(LINES
            .iter()
            .all(|def| match_rank(def, Market::Br, &f, Some(other)).is_none()));
    }
    let petrobras = [fact(
        "3.01",
        "Receita de Venda de Bens e/ou Serviços",
        "con",
    )];
    assert!(layout_supported(Market::Br, &petrobras));
    // Bank plans (real `3.01` literals of Itaú Unibanco and Banco do Brasil) fail the guard.
    for bank in [
        "Receitas da Intermediação Financeira",
        "Receitas de Intermediação Financeira",
    ] {
        assert!(
            !layout_supported(Market::Br, &[fact("3.01", bank, "con")]),
            "{bank}"
        );
    }
}
