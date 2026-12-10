//! Streaming reader of the CVM FRE archive (`fre_cia_aberta_YYYY.zip`, Formulário de
//! Referência) for one issuer: the sections behind `HDS` (item 15, controllers and 5%
//! holders) and `MGMT` (item 7/8, managers, committees and pay). PersonalBB parity batch M.
//!
//! # Layout (checked against the 2026 archive)
//!
//! Semicolon CSVs in Windows-1252. The index `fre_cia_aberta_YYYY.csv` carries one row per
//! delivered document (`CNPJ_CIA`, `DT_REFER`, `VERSAO`, `ID_DOC`, `DT_RECEB`, `LINK_DOC`);
//! every section CSV carries `CNPJ_Companhia`, `Data_Referencia`, `Versao`, `ID_Documento`.
//! The open data keeps the latest version of each year's form.
//!
//! # Rules
//! - Only rows of the requested CNPJ are kept (compared on its 14 characters).
//! - **Privacy:** a column named `CPF` is never read; a `CPF_CNPJ_*` value is kept only
//!   when it is a 14-character CNPJ (a legal entity), never an individual's 11-digit CPF.
//! - Only the columns of [`FreSection::columns`] are kept.

use std::collections::HashMap;
use std::io::Cursor;

use super::parser::{is_csv_entry_name, is_zip_archive, parse_err, StreamingSemicolonReader};
use crate::error::ProviderError;

/// The FRE CSVs this module reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FreSection {
    /// `fre_cia_aberta_YYYY.csv`: delivered documents.
    Index,
    /// `posicao_acionaria`: controllers and holders of 5%+ of a class (item 15.1/15.2).
    Holders,
    /// `distribuicao_capital`: free float and holder counts (item 15.3).
    Distribution,
    /// `administrador_membro_conselho_fiscal`: board, officers, fiscal council (item 7.3).
    Managers,
    /// `membro_comite`: committee members (item 7.4).
    Committees,
    /// `remuneracao_total_orgao`: pay by body and fiscal year (item 8.2).
    Pay,
}

impl FreSection {
    /// Every section, index first.
    pub const ALL: [Self; 6] = [
        Self::Index,
        Self::Holders,
        Self::Distribution,
        Self::Managers,
        Self::Committees,
        Self::Pay,
    ];

    /// The file-name stem after `fre_cia_aberta_` (empty for the index).
    #[must_use]
    pub const fn stem(self) -> &'static str {
        match self {
            Self::Index => "",
            Self::Holders => "posicao_acionaria",
            Self::Distribution => "distribuicao_capital",
            Self::Managers => "administrador_membro_conselho_fiscal",
            Self::Committees => "membro_comite",
            Self::Pay => "remuneracao_total_orgao",
        }
    }

    /// The columns kept.
    #[must_use]
    pub const fn columns(self) -> &'static [&'static str] {
        match self {
            Self::Index => &[
                "DT_REFER",
                "VERSAO",
                "DENOM_CIA",
                "CD_CVM",
                "ID_DOC",
                "DT_RECEB",
                "LINK_DOC",
            ],
            Self::Holders => &[
                "Data_Referencia",
                "Versao",
                "ID_Acionista",
                "Acionista",
                "Tipo_Pessoa_Acionista",
                "CPF_CNPJ_Acionista",
                "ID_Acionista_Relacionado",
                "Acionista_Relacionado",
                "Quantidade_Acao_Ordinaria_Circulacao",
                "Percentual_Acao_Ordinaria_Circulacao",
                "Quantidade_Acao_Preferencial_Circulacao",
                "Percentual_Acao_Preferencial_Circulacao",
                "Quantidade_Total_Acoes_Circulacao",
                "Percentual_Total_Acoes_Circulacao",
                "Nacionalidade",
                "Residente_Exterior",
                "Data_Ultima_Alteracao",
                "Acionista_Controlador",
                "Participante_Acordo_Acionistas",
            ],
            Self::Distribution => &[
                "Data_Referencia",
                "Versao",
                "Quantidade_Acionistas_PF",
                "Quantidade_Acionistas_PJ",
                "Quantidade_Acionistas_Investidores_Institucionais",
                "Quantidade_Acoes_Ordinarias_Circulacao",
                "Percentual_Acoes_Ordinarias_Circulacao",
                "Quantidade_Acoes_Preferenciais_Circulacao",
                "Percentual_Acoes_Preferenciais_Circulacao",
                "Quantidade_Total_Acoes_Circulacao",
                "Percentual_Total_Acoes_Circulacao",
                "Data_Ultima_Assembleia",
            ],
            Self::Managers => &[
                "Data_Referencia",
                "Versao",
                "Orgao_Administracao",
                "Nome",
                "Profissao",
                "Cargo_Eletivo_Ocupado",
                "Complemento_Cargo_Eletivo_Ocupado",
                "Data_Eleicao",
                "Data_Posse",
                "Data_Inicio_Primeiro_Mandato",
                "Prazo_Mandato",
                "Eleito_Controlador",
                "Outro_Cargo_Funcao",
                "Experiencia_Profissional",
                "Data_Nascimento",
                "Numero_Mandatos_Consecutivos",
                "Percentual_Participacao_Reunioes",
            ],
            Self::Committees => &[
                "Data_Referencia",
                "Versao",
                "Nome",
                "Tipo_Comite",
                "Descricao_Outros_Comites",
                "Cargo_Ocupado",
                "Descricao_Outros_Cargos_Ocupados",
                "Data_Eleicao",
                "Data_Posse",
                "Prazo_Mandato",
                "Percentual_Participacao_Reunioes",
            ],
            Self::Pay => &[
                "Data_Referencia",
                "Versao",
                "Data_Inicio_Exercicio_Social",
                "Data_Fim_Exercicio_Social",
                "Orgao_Administracao",
                "Numero_Membros",
                "Numero_Membros_Remunerados",
                "Salario",
                "Beneficios_Diretos_Indiretos",
                "Participacoes_Comites",
                "Outros_Valores_Fixos",
                "Bonus",
                "Participacao_Resultados",
                "Participacao_Reunioes",
                "Comissoes",
                "Outros_Valores_Variaveis",
                "Pos_emprego",
                "Cessacao_Cargo",
                "Baseada_Acoes",
                "Total_Remuneracao_Orgao",
            ],
        }
    }

    /// Classifies a ZIP entry name (`[dir/]fre_cia_aberta[_<section>]_YYYY.csv`).
    #[must_use]
    pub fn from_entry_name(name: &str) -> Option<Self> {
        if !is_csv_entry_name(name) {
            return None;
        }
        let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
        let lower = file.to_ascii_lowercase();
        let stem = lower.strip_suffix(".csv")?.strip_prefix("fre_cia_aberta")?;
        let (rest, year) = stem.rsplit_once('_')?;
        if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let section = rest.strip_prefix('_').unwrap_or(rest);
        Self::ALL.into_iter().find(|s| s.stem() == section)
    }
}

/// One kept row: the kept columns by name (absent or blank = not present).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FreRow(pub HashMap<&'static str, String>);

impl FreRow {
    /// A trimmed, non-empty value.
    #[must_use]
    pub fn get(&self, column: &str) -> Option<&str> {
        self.0
            .get(column)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }
}

/// The kept rows of one issuer, by section.
#[derive(Debug, Clone, Default)]
pub struct FreArchive {
    pub sections: HashMap<FreSection, Vec<FreRow>>,
}

impl FreArchive {
    /// The rows of a section (empty when absent).
    #[must_use]
    pub fn rows(&self, section: FreSection) -> &[FreRow] {
        self.sections.get(&section).map_or(&[], Vec::as_slice)
    }
}

/// The 14 characters of a CNPJ without punctuation (numeric or alphanumeric, upper case).
fn compact(s: &str) -> String {
    s.bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| char::from(b.to_ascii_uppercase()))
        .collect()
}

/// Reads the rows of the CNPJ `cnpj14` (14 characters, punctuation ignored) from an FRE ZIP.
///
/// # Errors
/// [`ProviderError::Parse`] for a body that is not a ZIP, a bad entry or a CSV without a
/// CNPJ column.
pub fn parse_fre_zip(bytes: &[u8], cnpj14: &str) -> Result<FreArchive, ProviderError> {
    let want = compact(cnpj14);
    if want.len() != 14 {
        return Err(parse_err("fre: the CNPJ filter must have 14 characters"));
    }
    if !is_zip_archive(bytes) {
        return Err(parse_err("fre: not a zip archive"));
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| parse_err(format!("invalid FRE zip archive: {e}")))?;
    let mut out = FreArchive::default();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| parse_err(format!("bad FRE zip entry {i}: {e}")))?;
        let section = {
            let name = entry
                .name()
                .map_err(|e| parse_err(format!("bad FRE zip entry name {i}: {e}")))?;
            FreSection::from_entry_name(name.as_ref())
        };
        let Some(section) = section else {
            continue;
        };
        let mut csv = StreamingSemicolonReader::new(entry, 64 * 1024);
        if !csv.next_row()? {
            continue;
        }
        let headers = csv.header_names_upper();
        let find = |name: &str| headers.iter().position(|h| h == &name.to_ascii_uppercase());
        let cnpj_col = find("CNPJ_Companhia")
            .or_else(|| find("CNPJ_CIA"))
            .ok_or_else(|| parse_err("fre: a CSV has no CNPJ column"))?;
        let cols: Vec<(&'static str, usize)> = section
            .columns()
            .iter()
            .filter(|c| !c.eq_ignore_ascii_case("CPF"))
            .filter_map(|c| find(c).map(|i| (*c, i)))
            .collect();
        let rows = out.sections.entry(section).or_default();
        while csv.next_row()? {
            if compact(csv.field(cnpj_col)) != want {
                continue;
            }
            let mut row = HashMap::with_capacity(cols.len());
            for (name, idx) in &cols {
                let mut value = csv.field(*idx).to_owned();
                if name.starts_with("CPF_CNPJ") && compact(&value).len() != 14 {
                    value.clear(); // an individual's CPF is never kept
                }
                row.insert(*name, value);
            }
            rows.push(FreRow(row));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            for (name, body) in files {
                z.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap_or_default();
                let _ = z.write_all(body.as_bytes());
            }
            let _ = z.finish();
        }
        buf.into_inner()
    }

    #[test]
    fn keeps_one_issuer_and_never_a_cpf() {
        let bytes = zip_of(&[
            (
                "fre_cia_aberta_2026.csv",
                "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\r\n\
                 11.222.333/0001-81;2026-12-31;3;ACME SA;001234;FRE;99;2026-05-20;http://x\r\n\
                 99.888.777/0001-01;2026-12-31;1;OTHER SA;004321;FRE;98;2026-05-21;http://y\r\n",
            ),
            (
                "fre_cia_aberta_posicao_acionaria_2026.csv",
                "CNPJ_Companhia;Data_Referencia;Versao;ID_Acionista;Acionista;Tipo_Pessoa_Acionista;CPF_CNPJ_Acionista;Percentual_Total_Acoes_Circulacao;Acionista_Controlador\r\n\
                 11.222.333/0001-81;2026-12-31;3;1;Holding SA;PJ;44.555.666/0001-02;51.0;S\r\n\
                 11.222.333/0001-81;2026-12-31;3;2;Jane Doe;PF;123.456.789-09;6.5;N\r\n",
            ),
            (
                "fre_cia_aberta_administrador_membro_conselho_fiscal_2026.csv",
                "CNPJ_Companhia;Data_Referencia;Versao;Nome;CPF;Cargo_Eletivo_Ocupado;Experiencia_Profissional\r\n\
                 11.222.333/0001-81;2026-12-31;3;John Roe;123.456.789-09;CEO;\"Long; text\r\nwith a line\"\r\n",
            ),
        ]);
        let a = parse_fre_zip(&bytes, "11222333000181").unwrap_or_default();
        assert_eq!(a.rows(FreSection::Index).len(), 1);
        assert_eq!(a.rows(FreSection::Index)[0].get("VERSAO"), Some("3"));
        let holders = a.rows(FreSection::Holders);
        assert_eq!(holders.len(), 2);
        assert_eq!(
            holders[0].get("CPF_CNPJ_Acionista"),
            Some("44.555.666/0001-02")
        );
        assert_eq!(holders[1].get("CPF_CNPJ_Acionista"), None);
        let m = &a.rows(FreSection::Managers)[0];
        assert_eq!(m.get("Nome"), Some("John Roe"));
        assert!(!m.0.contains_key("CPF"));
        assert!(m
            .get("Experiencia_Profissional")
            .is_some_and(|t| t.contains("with a line")));
        assert!(parse_fre_zip(b"not a zip", "11222333000181").is_err());
    }

    #[test]
    fn entry_names_classify() {
        assert_eq!(
            FreSection::from_entry_name("fre_cia_aberta_2026.csv"),
            Some(FreSection::Index)
        );
        assert_eq!(
            FreSection::from_entry_name("fre_cia_aberta_posicao_acionaria_2025.csv"),
            Some(FreSection::Holders)
        );
        assert_eq!(
            FreSection::from_entry_name("fre_cia_aberta_auditor_2025.csv"),
            None
        );
        assert_eq!(FreSection::from_entry_name("other.csv"), None);
    }
}
