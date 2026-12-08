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
use sentinel_core::{
    select_pit_series, AssetClass, Cnpj, CvmCode, DataHubTopic, DataProvider, PointInTimeQuery,
    Protocol, ProviderManifest, ProviderOutput, ProviderRequest, RateLimitKind, SeriesId,
};
use sentinel_providers::global::cvm::{
    compare_cvm_vintage_ids, for_each_statement_row_zip, parse_cvm_timestamp,
    parse_filing_meta_zip, parse_ipe_zip, parse_statement_zip, select_pit_ipe_documents,
    select_pit_statements, sha256_bytes, sha256_hex, vintage_id_from_filing, CurrencyScale,
    CvmDadosAbertos, CvmDataset, CvmIpeFilter, CvmStatementFilter, FiscalOrder, CVM_TOML,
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
