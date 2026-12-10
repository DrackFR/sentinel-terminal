//! CVM open data on investment funds (`dados.cvm.gov.br`, ODbL; PersonalBB
//! `sources/cvm_funds.py`, `cvmfunds.py`): the files behind `FIIM` and `FFLOW`.
//!
//! * **FII monthly report** `FII/DOC/INF_MENSAL/DADOS/inf_mensal_fii_YYYY.zip`: `geral`
//!   (ISIN, segment, administrator, delivery date `Data_Entrega`) joined with
//!   `complemento` (net assets, holders, NAV per unit, the month's returns and
//!   distribution yield, as fractions) on `(CNPJ, Data_Referencia, Versao)`. Every version
//!   is kept: the caller picks the latest one public at its cutoff (Rule D3: a row is
//!   known from the start of the day after `Data_Entrega`, São Paulo).
//! * **Daily report** `FI/DOC/INF_DIARIO/DADOS/inf_diario_fi_YYYYMM.zip`: per fund
//!   class and day quota, net assets, subscriptions (`CAPTC_DIA`), redemptions
//!   (`RESG_DIA`) and holders, folded here into one row per class and month. During the
//!   Res. 175 migration a class can be reported under two labels (`FI` and
//!   `CLASSES - FIF`): the label with more days wins (the newer one on a tie).
//!   Subclass rows are summed into their class unless the class also files a
//!   blank-subclass total, which is then taken as is.
//! * **Registry** `FI/CAD/DADOS/registro_fundo_classe.zip`: class (CNPJ, name, CVM
//!   classification, fund-of-funds flag) joined with its fund (manager, administrator).
//!
//! Files are `;`-separated Windows-1252 with `.` decimals and ISO dates, streamed record
//! by record (no whole-file string). Res. 175 renamed columns (`CNPJ_FUNDO` →
//! `CNPJ_FUNDO_CLASSE`, `CNPJ_Fundo` → `CNPJ_Fundo_Classe`): both names are accepted.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use encoding_rs::WINDOWS_1252;
use jiff::civil::Date;

use crate::error::ProviderError;

/// Provider id (the registry's CVM Dados Abertos row).
pub const CVM: &str = "cvm_dados_abertos";
/// Dados Abertos base.
pub const CVM_DADOS: &str = "https://dados.cvm.gov.br/dados";

/// URL of the FII monthly report of `year`.
#[must_use]
pub fn fii_monthly_url(base: &str, year: i16) -> String {
    format!("{base}/FII/DOC/INF_MENSAL/DADOS/inf_mensal_fii_{year}.zip")
}

/// URL of the daily report of `(year, month)`.
#[must_use]
pub fn daily_url(base: &str, year: i16, month: i8) -> String {
    format!("{base}/FI/DOC/INF_DIARIO/DADOS/inf_diario_fi_{year:04}{month:02}.zip")
}

/// URL of the fund registry.
#[must_use]
pub fn registry_url(base: &str) -> String {
    format!("{base}/FI/CAD/DADOS/registro_fundo_classe.zip")
}

fn bad(reason: &str) -> ProviderError {
    ProviderError::parse(CVM, reason.to_owned())
}

/// The 14 digits of a CNPJ field.
#[must_use]
pub fn digits(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

fn dec(b: &[u8]) -> String {
    let (s, _, _) = WINDOWS_1252.decode(b);
    s.trim().to_owned()
}

/// A streaming `;` CSV over one zip member: header index plus records.
struct Sheet {
    cols: HashMap<String, usize>,
    reader: csv::Reader<Box<dyn Read>>,
}

impl Sheet {
    fn idx(&self, names: &[&str]) -> Option<usize> {
        names.iter().find_map(|n| self.cols.get(*n).copied())
    }
}

/// Every member of `bytes` whose name contains `needle`, as a sheet.
fn sheets(bytes: &[u8], needle: &str) -> Result<Vec<Sheet>, ProviderError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| bad("not a zip archive"))?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|_| bad("zip member"))?;
        let wanted = entry
            .name()
            .is_ok_and(|n| n.contains(needle) && n.ends_with(".csv"));
        if !wanted {
            continue;
        }
        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .map_err(|_| bad("zip member read"))?;
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(b';')
            .flexible(true)
            .has_headers(true)
            .from_reader(Box::new(Cursor::new(buf)) as Box<dyn Read>);
        let header = reader
            .byte_headers()
            .map_err(|_| bad("csv header"))?
            .clone();
        let cols = header
            .iter()
            .enumerate()
            .map(|(i, h)| (dec(h), i))
            .collect();
        out.push(Sheet { cols, reader });
    }
    Ok(out)
}

fn field(rec: &csv::ByteRecord, i: Option<usize>) -> Option<String> {
    let s = dec(rec.get(i?)?);
    (!s.is_empty()).then_some(s)
}

fn fnum(rec: &csv::ByteRecord, i: Option<usize>) -> Option<f64> {
    field(rec, i)?
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
}

fn fdate(rec: &csv::ByteRecord, i: Option<usize>) -> Option<Date> {
    field(rec, i)?.get(..10)?.parse().ok()
}

// ------------------------------------------------------------------- FII monthly

/// One version of one FII's monthly report.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FiiMonthly {
    /// 14 digits.
    pub cnpj: String,
    /// First day of the month.
    pub month: Option<Date>,
    pub version: u32,
    /// Delivery date (point in time).
    pub delivered: Option<Date>,
    pub name: Option<String>,
    pub isin: Option<String>,
    pub segment: Option<String>,
    pub mandate: Option<String>,
    pub management: Option<String>,
    pub administrator: Option<String>,
    pub holders: Option<f64>,
    pub equity: Option<f64>,
    pub total_assets: Option<f64>,
    pub units: Option<f64>,
    pub nav_unit: Option<f64>,
    pub admin_fee: Option<f64>,
    pub return_month: Option<f64>,
    pub return_nav: Option<f64>,
    pub dy_month: Option<f64>,
    pub amortization: Option<f64>,
}

impl FiiMonthly {
    /// The B3 ticker derived from the ISIN (`BRHGLGCTF004` → `HGLG11`).
    #[must_use]
    pub fn ticker(&self) -> Option<String> {
        let isin = self.isin.as_deref()?;
        let code = isin.get(2..6)?;
        (isin.starts_with("BR") && code.bytes().all(|b| b.is_ascii_uppercase()))
            .then(|| format!("{code}11"))
    }
}

/// Parses a FII monthly zip: every `(CNPJ, month, version)` of `geral` with its
/// `complemento` figures.
///
/// # Errors
/// [`ProviderError::Parse`] for a broken archive or a missing column.
pub fn parse_fii_monthly(bytes: &[u8]) -> Result<Vec<FiiMonthly>, ProviderError> {
    const CNPJ: [&str; 2] = ["CNPJ_Fundo_Classe", "CNPJ_Fundo"];
    let mut rows: HashMap<(String, Date, u32), FiiMonthly> = HashMap::new();
    for mut sh in sheets(bytes, "_geral_")? {
        let (c, r, v) = (
            sh.idx(&CNPJ),
            sh.idx(&["Data_Referencia"]),
            sh.idx(&["Versao"]),
        );
        if c.is_none() || r.is_none() {
            return Err(bad("geral: missing CNPJ / Data_Referencia"));
        }
        let ix = |n: &[&str]| sh.idx(n);
        let (ent, name, isin, seg, man, ges, adm) = (
            ix(&["Data_Entrega"]),
            ix(&["Nome_Fundo_Classe", "Nome_Fundo"]),
            ix(&["Codigo_ISIN"]),
            ix(&["Segmento_Atuacao"]),
            ix(&["Mandato"]),
            ix(&["Tipo_Gestao"]),
            ix(&["Nome_Administrador"]),
        );
        let mut rec = csv::ByteRecord::new();
        while sh.reader.read_byte_record(&mut rec).unwrap_or(false) {
            let Some(month) = fdate(&rec, r) else {
                continue;
            };
            let cnpj = digits(&field(&rec, c).unwrap_or_default());
            if cnpj.len() != 14 {
                continue;
            }
            let version = fnum(&rec, v).map_or(1, |x| x as u32);
            let row = rows.entry((cnpj.clone(), month, version)).or_default();
            row.cnpj = cnpj;
            row.month = Some(month);
            row.version = version;
            row.delivered = fdate(&rec, ent);
            row.name = field(&rec, name);
            row.isin = field(&rec, isin).map(|s| s.to_ascii_uppercase());
            row.segment = field(&rec, seg);
            row.mandate = field(&rec, man);
            row.management = field(&rec, ges);
            row.administrator = field(&rec, adm);
        }
    }
    for mut sh in sheets(bytes, "_complemento_")? {
        let (c, r, v) = (
            sh.idx(&CNPJ),
            sh.idx(&["Data_Referencia"]),
            sh.idx(&["Versao"]),
        );
        let ix = |n: &str| sh.idx(&[n]);
        let cols = [
            ix("Total_Numero_Cotistas"),
            ix("Patrimonio_Liquido"),
            ix("Valor_Ativo"),
            ix("Cotas_Emitidas"),
            ix("Valor_Patrimonial_Cotas"),
            ix("Percentual_Despesas_Taxa_Administracao"),
            ix("Percentual_Rentabilidade_Efetiva_Mes"),
            ix("Percentual_Rentabilidade_Patrimonial_Mes"),
            ix("Percentual_Dividend_Yield_Mes"),
            ix("Percentual_Amortizacao_Cotas_Mes"),
        ];
        let mut rec = csv::ByteRecord::new();
        while sh.reader.read_byte_record(&mut rec).unwrap_or(false) {
            let Some(month) = fdate(&rec, r) else {
                continue;
            };
            let cnpj = digits(&field(&rec, c).unwrap_or_default());
            let version = fnum(&rec, v).map_or(1, |x| x as u32);
            let Some(row) = rows.get_mut(&(cnpj, month, version)) else {
                continue;
            };
            let n = |i: usize| fnum(&rec, cols[i]);
            row.holders = n(0);
            row.equity = n(1);
            row.total_assets = n(2);
            row.units = n(3);
            row.nav_unit = n(4);
            row.admin_fee = n(5);
            row.return_month = n(6);
            row.return_nav = n(7);
            row.dy_month = n(8);
            row.amortization = n(9);
        }
    }
    let mut out: Vec<FiiMonthly> = rows.into_values().collect();
    out.sort_by(|a, b| (&a.cnpj, a.month, a.version).cmp(&(&b.cnpj, b.month, b.version)));
    Ok(out)
}

// ---------------------------------------------------------------- daily report

/// One fund class's month in the daily report.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FundMonthFlow {
    /// 14 digits (the class CNPJ).
    pub cnpj: String,
    /// `CLASSES - FIF`, `FI`, …
    pub label: String,
    pub days: u32,
    pub first_day: Option<Date>,
    pub last_day: Option<Date>,
    pub inflow: f64,
    pub outflow: f64,
    pub equity_first: Option<f64>,
    pub equity_last: Option<f64>,
    pub quota_first: Option<f64>,
    pub quota_last: Option<f64>,
    pub holders_last: Option<f64>,
}

impl FundMonthFlow {
    /// Subscriptions − redemptions.
    #[must_use]
    pub fn net(&self) -> f64 {
        self.inflow - self.outflow
    }
}

#[derive(Default)]
struct Acc {
    days: std::collections::BTreeMap<Date, [f64; 5]>,
}

impl Acc {
    /// `[inflow, outflow, equity, quota, holders]` added per day.
    fn add(&mut self, day: Date, v: [f64; 5], sum: bool) {
        let e = self.days.entry(day).or_insert([0.0; 5]);
        if sum {
            for i in [0, 1, 2, 4] {
                e[i] += v[i];
            }
            // A subclass's quota is not additive: keep the first one seen.
            if e[3] == 0.0 {
                e[3] = v[3];
            }
        } else {
            *e = v;
        }
    }

    fn fold(&self, cnpj: &str, label: &str) -> FundMonthFlow {
        let mut f = FundMonthFlow {
            cnpj: cnpj.to_owned(),
            label: label.to_owned(),
            days: u32::try_from(self.days.len()).unwrap_or(u32::MAX),
            ..FundMonthFlow::default()
        };
        for (d, v) in &self.days {
            f.first_day.get_or_insert(*d);
            f.last_day = Some(*d);
            f.inflow += v[0];
            f.outflow += v[1];
            if f.equity_first.is_none() {
                f.equity_first = Some(v[2]);
                f.quota_first = (v[3] > 0.0).then_some(v[3]);
            }
            f.equity_last = Some(v[2]);
            f.quota_last = (v[3] > 0.0).then_some(v[3]).or(f.quota_last);
            f.holders_last = Some(v[4]);
        }
        f
    }
}

/// Parses a daily-report zip into one row per fund class for the month.
///
/// # Errors
/// [`ProviderError::Parse`] for a broken archive or a missing column.
pub fn parse_daily(bytes: &[u8]) -> Result<Vec<FundMonthFlow>, ProviderError> {
    // (cnpj, label) -> (blank-subclass total, subclass sum)
    let mut acc: HashMap<(String, String), (Acc, Acc)> = HashMap::new();
    for mut sh in sheets(bytes, "inf_diario_fi")? {
        let c = sh.idx(&["CNPJ_FUNDO_CLASSE", "CNPJ_FUNDO"]);
        let t = sh.idx(&["TP_FUNDO_CLASSE", "TP_FUNDO"]);
        let sub = sh.idx(&["ID_SUBCLASSE"]);
        let day = sh.idx(&["DT_COMPTC"]);
        let [q, pl, cap, res, hol] = [
            "VL_QUOTA",
            "VL_PATRIM_LIQ",
            "CAPTC_DIA",
            "RESG_DIA",
            "NR_COTST",
        ]
        .map(|n| sh.idx(&[n]));
        if c.is_none() || day.is_none() || cap.is_none() || res.is_none() {
            return Err(bad("informe diario: missing columns"));
        }
        let mut rec = csv::ByteRecord::new();
        while sh.reader.read_byte_record(&mut rec).unwrap_or(false) {
            let Some(d) = fdate(&rec, day) else { continue };
            let cnpj = digits(&field(&rec, c).unwrap_or_default());
            if cnpj.len() != 14 {
                continue;
            }
            let label = field(&rec, t).unwrap_or_else(|| "FI".to_owned());
            let v = [
                fnum(&rec, cap).unwrap_or(0.0),
                fnum(&rec, res).unwrap_or(0.0),
                fnum(&rec, pl).unwrap_or(0.0),
                fnum(&rec, q).unwrap_or(0.0),
                fnum(&rec, hol).unwrap_or(0.0),
            ];
            let e = acc.entry((cnpj, label)).or_default();
            if field(&rec, sub).is_some() {
                e.1.add(d, v, true);
            } else {
                e.0.add(d, v, false);
            }
        }
    }
    // One row per CNPJ: the label with more days (newer label `CLASSES` on a tie).
    let mut best: HashMap<String, FundMonthFlow> = HashMap::new();
    for ((cnpj, label), (total, subs)) in acc {
        let f = if total.days.is_empty() {
            subs.fold(&cnpj, &label)
        } else {
            total.fold(&cnpj, &label)
        };
        let better = match best.get(&cnpj) {
            None => true,
            Some(cur) => {
                f.days > cur.days || (f.days == cur.days && f.label.starts_with("CLASSES"))
            }
        };
        if better {
            best.insert(cnpj, f);
        }
    }
    let mut out: Vec<FundMonthFlow> = best.into_values().collect();
    out.sort_by(|a, b| a.cnpj.cmp(&b.cnpj));
    Ok(out)
}

// --------------------------------------------------------------------- registry

/// One registered fund class.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FundClass {
    /// 14 digits.
    pub cnpj: String,
    pub name: Option<String>,
    /// CVM classification (`Ações`, `Renda Fixa`, `Multimercado`, `Cambial`, …).
    pub classification: Option<String>,
    /// Invests in fund units (`Classe_Cotas = S`).
    pub fund_of_funds: bool,
    pub status: Option<String>,
    pub manager: Option<String>,
    pub administrator: Option<String>,
}

/// Parses the registry zip into one row per class CNPJ (an active row wins).
///
/// # Errors
/// [`ProviderError::Parse`] for a broken archive or a missing column.
pub fn parse_registry(bytes: &[u8]) -> Result<Vec<FundClass>, ProviderError> {
    // fund id -> (manager, administrator)
    let mut funds: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    for mut sh in sheets(bytes, "registro_fundo")? {
        let id = sh.idx(&["ID_Registro_Fundo"]);
        let (g, a) = (sh.idx(&["Gestor"]), sh.idx(&["Administrador"]));
        if sh.idx(&["CNPJ_Classe"]).is_some() {
            continue;
        }
        let mut rec = csv::ByteRecord::new();
        while sh.reader.read_byte_record(&mut rec).unwrap_or(false) {
            if let Some(k) = field(&rec, id) {
                let e = funds.entry(k).or_default();
                if e.0.is_none() {
                    e.0 = field(&rec, g);
                }
                if e.1.is_none() {
                    e.1 = field(&rec, a);
                }
            }
        }
    }
    let mut out: HashMap<String, FundClass> = HashMap::new();
    for mut sh in sheets(bytes, "registro_classe")? {
        let c = sh.idx(&["CNPJ_Classe"]);
        if c.is_none() {
            return Err(bad("registro_classe: missing CNPJ_Classe"));
        }
        let ix = |n: &str| sh.idx(&[n]);
        let (id, name, cls, cotas, sit) = (
            ix("ID_Registro_Fundo"),
            ix("Denominacao_Social"),
            ix("Classificacao"),
            ix("Classe_Cotas"),
            ix("Situacao"),
        );
        let mut rec = csv::ByteRecord::new();
        while sh.reader.read_byte_record(&mut rec).unwrap_or(false) {
            let cnpj = digits(&field(&rec, c).unwrap_or_default());
            if cnpj.len() != 14 {
                continue;
            }
            let status = field(&rec, sit);
            let active = status
                .as_deref()
                .is_some_and(|s| s.contains("Funcionamento"));
            if out.get(&cnpj).is_some_and(|cur| {
                cur.status
                    .as_deref()
                    .is_some_and(|s| s.contains("Funcionamento"))
                    && !active
            }) {
                continue;
            }
            let (manager, administrator) = field(&rec, id)
                .and_then(|k| funds.get(&k).cloned())
                .unwrap_or_default();
            out.insert(
                cnpj.clone(),
                FundClass {
                    cnpj,
                    name: field(&rec, name),
                    classification: field(&rec, cls),
                    fund_of_funds: field(&rec, cotas).is_some_and(|s| s.eq_ignore_ascii_case("S")),
                    status,
                    manager,
                    administrator,
                },
            );
        }
    }
    let mut v: Vec<FundClass> = out.into_values().collect();
    v.sort_by(|a, b| a.cnpj.cmp(&b.cnpj));
    Ok(v)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::io::Write;

    use super::*;

    pub(crate) fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            for (name, body) in files {
                z.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                let (bytes, _, _) = WINDOWS_1252.encode(body);
                z.write_all(&bytes).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn fii_monthly_joins_geral_and_complemento_per_version() {
        let z = zip_of(&[
            (
                "inf_mensal_fii_geral_2026.csv",
                "Tipo_Fundo_Classe;CNPJ_Fundo_Classe;Data_Referencia;Versao;Data_Entrega;Nome_Fundo_Classe;Codigo_ISIN;Segmento_Atuacao;Nome_Administrador\n\
                 Classe;11.111.111/0001-11;2026-01-01;1;2026-02-10;FII ALFA LOGÍSTICA;BRAAAACTF001;Logística;ADM\n\
                 Classe;11.111.111/0001-11;2026-01-01;2;2026-03-05;FII ALFA LOGÍSTICA;BRAAAACTF001;Logística;ADM\n",
            ),
            (
                "inf_mensal_fii_complemento_2026.csv",
                "CNPJ_Fundo_Classe;Data_Referencia;Versao;Total_Numero_Cotistas;Valor_Ativo;Patrimonio_Liquido;Cotas_Emitidas;Valor_Patrimonial_Cotas;Percentual_Despesas_Taxa_Administracao;Percentual_Rentabilidade_Efetiva_Mes;Percentual_Rentabilidade_Patrimonial_Mes;Percentual_Dividend_Yield_Mes\n\
                 11.111.111/0001-11;2026-01-01;1;100;1100;1000;10;100;0.001;0.01;0.002;0.008\n\
                 11.111.111/0001-11;2026-01-01;2;100;1100;1000;10;100;0.001;0.01;0.002;0.009\n",
            ),
        ]);
        let rows = parse_fii_monthly(&z).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].version, 2);
        assert_eq!(rows[1].dy_month, Some(0.009));
        assert_eq!(rows[0].name.as_deref(), Some("FII ALFA LOGÍSTICA"));
        assert_eq!(rows[0].ticker().as_deref(), Some("AAAA11"));
        assert_eq!(rows[0].delivered, Some(Date::new(2026, 2, 10).unwrap()));
    }

    #[test]
    fn daily_folds_days_labels_and_subclasses() {
        let z = zip_of(&[(
            "inf_diario_fi_202611.csv",
            "TP_FUNDO_CLASSE;CNPJ_FUNDO_CLASSE;ID_SUBCLASSE;DT_COMPTC;VL_TOTAL;VL_QUOTA;VL_PATRIM_LIQ;CAPTC_DIA;RESG_DIA;NR_COTST\n\
             CLASSES - FIF;22.222.222/0001-22;;2026-11-03;0;1.00;1000;100;0;10\n\
             CLASSES - FIF;22.222.222/0001-22;;2026-11-04;0;1.02;1120;20;5;11\n\
             FI;22.222.222/0001-22;;2026-11-03;0;1.00;1000;100;0;10\n\
             CLASSES - FIF;33.333.333/0001-33;S1;2026-11-03;0;2.00;500;10;0;3\n\
             CLASSES - FIF;33.333.333/0001-33;S2;2026-11-03;0;2.10;300;5;1;2\n",
        )]);
        let rows = parse_daily(&z).unwrap();
        assert_eq!(rows.len(), 2);
        let a = &rows[0];
        assert_eq!((a.label.as_str(), a.days), ("CLASSES - FIF", 2));
        assert_eq!((a.inflow, a.outflow, a.net()), (120.0, 5.0, 115.0));
        assert_eq!(
            (a.equity_first, a.equity_last),
            (Some(1000.0), Some(1120.0))
        );
        assert_eq!((a.quota_first, a.quota_last), (Some(1.0), Some(1.02)));
        let b = &rows[1];
        assert_eq!(
            (b.inflow, b.outflow, b.equity_last),
            (15.0, 1.0, Some(800.0))
        );
        assert_eq!(b.holders_last, Some(5.0));
        assert_eq!(b.quota_last, Some(2.0), "a subclass quota is not summed");
    }

    #[test]
    fn registry_joins_class_and_fund() {
        let z = zip_of(&[
            (
                "registro_fundo.csv",
                "ID_Registro_Fundo;CNPJ_Fundo;Tipo_Fundo;Administrador;Gestor\n7;99999999000199;FI;ADM SA;GESTORA X\n",
            ),
            (
                "registro_classe.csv",
                "ID_Registro_Fundo;ID_Registro_Classe;CNPJ_Classe;Denominacao_Social;Situacao;Classificacao;Classe_Cotas\n\
                 7;1;22222222000122;ALFA FIF AÇÕES;Em Funcionamento Normal;Ações;N\n\
                 7;2;33333333000133;BETA FIC;Em Funcionamento Normal;Renda Fixa;S\n",
            ),
        ]);
        let reg = parse_registry(&z).unwrap();
        assert_eq!(reg.len(), 2);
        assert_eq!(reg[0].manager.as_deref(), Some("GESTORA X"));
        assert_eq!(reg[0].classification.as_deref(), Some("Ações"));
        assert!(reg[1].fund_of_funds && !reg[0].fund_of_funds);
    }
}
