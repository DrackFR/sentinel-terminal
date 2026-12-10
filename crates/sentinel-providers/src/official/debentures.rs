//! Brazilian debentures (`DEB`, `CRED`; PersonalBB `debentures.py`), keyless:
//!
//! * **ANBIMA** secondary-market file `db<YYMMDD>.txt` (only the last five business days
//!   are online): `@`-separated, decimal comma, `--` / `N/D` for none; indicative rate,
//!   bid/ask, PU, % of par, duration in business days and the reference NTN-B.
//! * **SND** (debentures.com.br) characteristics file of the registered issues:
//!   tab-separated, Latin-1, a few banner lines before the header; columns are found by
//!   header name.

use std::sync::Arc;

use jiff::civil::Date;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id (ANBIMA file).
pub const ANBIMA_DEB: &str = "anbima";
/// Provider id (SND file).
pub const SND: &str = "snd";
/// ANBIMA file root (`…/db<YYMMDD>.txt`).
pub const ANBIMA_DEB_BASE: &str = "https://www.anbima.com.br/informacoes/merc-sec-debentures/arqs";
/// SND characteristics file of the registered issues.
pub const SND_URL: &str =
    "https://www.debentures.com.br/exploreosnd/consultaadados/emissoesdedebentures/caracteristicas_e.asp?op_exc=False";

/// One ANBIMA row.
#[derive(Debug, Clone, PartialEq)]
pub struct AnbimaDeb {
    pub code: String,
    pub name: String,
    pub maturity: Option<Date>,
    /// `DI + 1,6%`, `IPCA + 6,5%`, `106% do DI`, `PREFIXADO 13%`.
    pub index_label: String,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    /// Indicative rate (% p.a.; for `DI +` the spread over DI).
    pub rate: Option<f64>,
    pub pu: Option<f64>,
    pub pct_par: Option<f64>,
    /// Duration, business days.
    pub duration: Option<f64>,
    pub ntnb_ref: Option<Date>,
}

/// One SND issue.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SndDeb {
    pub code: String,
    pub issuer: String,
    pub series: String,
    pub isin: Option<String>,
    pub status: String,
    pub issue_date: Option<Date>,
    pub maturity: Option<Date>,
    pub qty_issued: Option<f64>,
    pub qty_outstanding: Option<f64>,
    pub face_issue: Option<f64>,
    pub face_now: Option<f64>,
    /// `DI`, `IPCA`, `PRÉ`, `IGP-M`, …
    pub index: String,
    /// `% do DI` multiplier (100 = plain).
    pub multiplier: Option<f64>,
    /// Spread / coupon, % p.a.
    pub spread: Option<f64>,
    pub cnpj: Option<String>,
    /// Law 12.431 incentivised.
    pub incentivized: bool,
}

/// `1.234,56` / `1234,56` → number; `--`, `N/D`, blanks → `None`.
#[must_use]
pub fn br_num(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || t == "--" || t.eq_ignore_ascii_case("N/D") || t == "-" {
        return None;
    }
    let v: f64 = t.replace('.', "").replace(',', ".").parse().ok()?;
    v.is_finite().then_some(v)
}

/// `DD/MM/YYYY` → date.
#[must_use]
pub fn br_date(s: &str) -> Option<Date> {
    let mut it = s.trim().split('/');
    let d = it.next()?.parse().ok()?;
    let m = it.next()?.parse().ok()?;
    let y = it.next()?.get(..4)?.parse().ok()?;
    Date::new(y, m, d).ok()
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}

/// Parses the ANBIMA daily file (rows with a code and at least 13 fields).
#[must_use]
pub fn parse_anbima(text: &str) -> Vec<AnbimaDeb> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('@').map(str::trim).collect();
            if f.len() < 13 || f[0].is_empty() || f[0].starts_with("C\u{f3}digo") {
                return None;
            }
            let code = f[0];
            if !code.bytes().all(|b| b.is_ascii_alphanumeric()) || code.len() > 12 {
                return None;
            }
            Some(AnbimaDeb {
                code: code.to_owned(),
                name: f[1].to_owned(),
                maturity: br_date(f[2]),
                index_label: f[3].to_owned(),
                bid: br_num(f[4]),
                ask: br_num(f[5]),
                rate: br_num(f[6]),
                pu: br_num(f[10]),
                pct_par: br_num(f[11]),
                duration: br_num(f[12]),
                ntnb_ref: f.get(14).and_then(|s| br_date(s)),
            })
        })
        .collect()
}

/// Parses the SND characteristics file.
///
/// # Errors
/// [`ProviderError::Parse`] when the header is missing.
pub fn parse_snd(text: &str) -> Result<Vec<SndDeb>, ProviderError> {
    let mut lines = text.lines();
    let header: Vec<String> = lines
        .by_ref()
        .find(|l| l.starts_with("Codigo do Ativo"))
        .ok_or_else(|| ProviderError::parse(SND, "no header line"))?
        .split('\t')
        .map(|h| h.trim().to_owned())
        .collect();
    let col = |name: &str| header.iter().position(|h| h.eq_ignore_ascii_case(name));
    let need = |name: &str| {
        col(name).ok_or_else(|| ProviderError::parse(SND, format!("no column {name}")))
    };
    let c_code = need("Codigo do Ativo")?;
    let c_issuer = need("Empresa")?;
    let c_series = col("Serie");
    let c_status = col("Situacao");
    let c_isin = col("ISIN");
    let c_issue = col("Data de Emissao");
    let c_mat = need("Data de Vencimento")?;
    let c_qty = col("Quantidade Emitida");
    let c_out = col("Quantidade em Mercado");
    // "Valor Nominal na Emissao" / "Valor Nominal Atual" each follow a "Unidade Monetaria".
    let c_face_issue = col("Valor Nominal na Emissao");
    let c_face_now = col("Valor Nominal Atual");
    let c_index = col("indice");
    let c_mult = col("Percentual Multiplicador/Rentabilidade");
    let c_spread = col("Juros Criterio Novo - Taxa");
    let c_cnpj = col("CNPJ");
    let c_inc = col("Deb. Incent. (Lei 12.431)");
    let mut out = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split('\t').collect();
        let get = |c: Option<usize>| c.and_then(|i| f.get(i)).map(|s| s.trim()).unwrap_or("");
        let code = get(Some(c_code));
        if code.is_empty() || !code.bytes().all(|b| b.is_ascii_alphanumeric()) {
            continue;
        }
        let qty = |c| {
            let s = get(c);
            (!s.is_empty()).then(|| s.parse::<f64>().ok()).flatten()
        };
        out.push(SndDeb {
            code: code.to_owned(),
            issuer: get(Some(c_issuer)).to_owned(),
            series: get(c_series).to_owned(),
            isin: Some(get(c_isin).to_owned()).filter(|s| !s.is_empty()),
            status: get(c_status).to_owned(),
            issue_date: br_date(get(c_issue)),
            maturity: br_date(get(Some(c_mat))),
            qty_issued: qty(c_qty),
            qty_outstanding: qty(c_out),
            face_issue: br_num(get(c_face_issue)),
            face_now: br_num(get(c_face_now)),
            index: get(c_index).to_owned(),
            multiplier: br_num(get(c_mult)),
            spread: br_num(get(c_spread)),
            cnpj: Some(get(c_cnpj).to_owned()).filter(|s| s.len() >= 8),
            incentivized: get(c_inc).eq_ignore_ascii_case("S"),
        });
    }
    Ok(out)
}

/// The keyless debentures client (ANBIMA and SND files).
#[derive(Debug, Clone)]
pub struct Debentures {
    gateway: Arc<HttpGateway>,
    anbima_base: String,
    snd_url: String,
}

impl Debentures {
    /// Client over `gateway`; production roots are [`ANBIMA_DEB_BASE`] and [`SND_URL`].
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, anbima_base: &str, snd_url: &str) -> Self {
        Self {
            gateway,
            anbima_base: anbima_base.trim_end_matches('/').to_owned(),
            snd_url: snd_url.to_owned(),
        }
    }

    /// ANBIMA's file of session `d`, or `None` when it is not online (404).
    ///
    /// # Errors
    /// Other gateway errors.
    pub async fn anbima(&self, d: Date) -> Result<Option<Vec<AnbimaDeb>>, ProviderError> {
        let url = format!(
            "{}/db{:02}{:02}{:02}.txt",
            self.anbima_base,
            d.year() % 100,
            d.month(),
            d.day()
        );
        let req = GatewayRequest::new(ANBIMA_DEB, &url)?.with_idempotent(true);
        match self.gateway.get(&req).await {
            Ok(resp) => {
                let rows = parse_anbima(&latin1(&resp.body));
                Ok((!rows.is_empty()).then_some(rows))
            }
            Err(ProviderError::Status { status: 404, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The registered issues of the SND file.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn snd(&self) -> Result<Vec<SndDeb>, ProviderError> {
        let req = GatewayRequest::new(SND, &self.snd_url)?.with_idempotent(true);
        parse_snd(&latin1(&self.gateway.get(&req).await?.body))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn anbima_rows_parse_brazilian_numbers() {
        let text = "ANBIMA\r\n\r\nC\u{f3}digo@Nome@Venc.@\u{cd}ndice@Compra@Venda@Indicativa@DP@Min@Max@PU@%Par@Duration@Reune@NTNB\r\n\
            ZZZZ11@ALFA SINTETICA S.A. (*)@02/10/2030@DI + 1,6%@1,0554@0,7605@0,895@0,0629@0,8321@0,9579@1039,881101@101,3514@486,71@45@\r\n\
            ZZZZ21@BETA SINTETICA@15/07/2044@IPCA + 7,4%@--@9,5@9,5691@0,1@9,4@9,6@1090,9@87,8@1591,88@@15/05/2035\r\n";
        let rows = parse_anbima(text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].rate, Some(0.895));
        assert_eq!(rows[0].pu, Some(1_039.881_101));
        assert_eq!(rows[1].bid, None);
        assert_eq!(rows[1].ntnb_ref, Some("2035-05-15".parse().unwrap()));
        assert_eq!(br_num("1.234,5"), Some(1234.5));
    }

    #[test]
    fn snd_columns_are_found_by_name() {
        let text = "BANNER\r\n\r\nCodigo do Ativo\tEmpresa        \tSerie\tSituacao\t Data de Vencimento\tQuantidade em Mercado\tUnidade Monetaria\tValor Nominal Atual\tindice\tJuros Criterio Novo - Taxa\tCNPJ\tDeb. Incent. (Lei 12.431)\r\n\
            ZZZZ11    \tALFA SINTETICA S.A.\t UNI\tRegistrado\t02/10/2030\t000001000000\tR$\t1000\tDI\t1,6\t00000000000191\tS\r\n";
        let rows = parse_snd(text).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].code, "ZZZZ11");
        assert_eq!(rows[0].qty_outstanding, Some(1_000_000.0));
        assert_eq!(rows[0].spread, Some(1.6));
        assert!(rows[0].incentivized);
        assert!(parse_snd("nothing").is_err());
    }
}
