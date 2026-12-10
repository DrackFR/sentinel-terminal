//! B3 daily bulletin (BDI) investor participation for `FLOW` (PersonalBB parity batch
//! T): the free, keyless JSON behind `arquivos.b3.com.br/bdi/`:
//!
//! * `POST /bdi/table/SharesInvesVolum/{d}/{d}/1/200` (body `{}`): cash equities,
//!   **month-to-date** purchases and sales (R$ thousand) and shares per investor type,
//!   cut-off date in a footnote ("… até o dia 28/10/2026");
//! * `POST /bdi/table/SharesInvesVolumMonthly/{d}/{d}/1/200`: the previous complete
//!   month (named in a footnote), buys + sells per investor type and market;
//! * `GET /bdi/table/workday`: the last session with published tables.
//!
//! B3 serves some labels with U+FFFD in place of accented letters: investor names are
//! matched on folded ASCII.

use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};

/// Provider id.
pub const B3_BDI: &str = "b3_bdi";
/// API root.
pub const BDI_API: &str = "https://arquivos.b3.com.br/bdi";

/// Investor types: `(key, folded B3 label)`.
pub const INVESTORS: [(&str, &str); 5] = [
    ("foreign", "investidorestrangeiro"),
    ("institutional", "institucionais"),
    ("individual", "investidoresindividuais"),
    ("financial", "instituicoesfinanceiras"),
    ("other", "outros"),
];

/// Markets of the monthly table: `(column prefix, key)`.
pub const MARKETS: [(&str, &str); 6] = [
    ("Vista", "cash"),
    ("Term", "forward"),
    ("Options", "options"),
    ("OptionsExercise", "exercise"),
    ("Block", "block"),
    ("GeneralTotal", "total"),
];

fn fold(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'Á' | 'Ã' | 'Â' => Some('a'),
            'é' | 'ê' | 'É' | 'Ê' => Some('e'),
            'í' | 'Í' => Some('i'),
            'ó' | 'ô' | 'õ' | 'Ó' | 'Õ' => Some('o'),
            'ú' | 'Ú' => Some('u'),
            'ç' | 'Ç' => Some('c'),
            c if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

/// The investor key of a B3 label.
#[must_use]
pub fn investor_key(label: &str) -> Option<&'static str> {
    let f = fold(label);
    INVESTORS
        .iter()
        .find(|(_, l)| *l == f)
        .or_else(|| {
            INVESTORS.iter().find(|(_, l)| {
                f.len() >= 6 && f.starts_with(&l[..6]) && f.ends_with(&l[l.len() - 6..])
            })
        })
        .map(|(k, _)| *k)
}

/// One BDI table: column names, value rows, footnote texts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BdiTable {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub numbers: Vec<Vec<Option<f64>>>,
    pub texts: Vec<String>,
}

/// Parses one table page.
///
/// # Errors
/// [`ProviderError::Parse`] when `table` is missing.
pub fn parse_table(body: &[u8]) -> Result<BdiTable, ProviderError> {
    let d = doc(body, B3_BDI)?;
    let t = d
        .get("table")
        .ok_or_else(|| ProviderError::parse(B3_BDI, "no table"))?;
    let columns = t
        .get("columns")
        .and_then(|c| c.as_array())
        .map(|a| a.iter().filter_map(|c| text(c.get("name"))).collect())
        .unwrap_or_default();
    let mut rows = Vec::new();
    let mut numbers = Vec::new();
    if let Some(values) = t.get("values").and_then(|v| v.as_array()) {
        for r in values.iter().filter_map(|r| r.as_array()) {
            rows.push(r.iter().map(|c| c.as_str().map(str::to_owned)).collect());
            numbers.push(r.iter().map(|c| num(Some(c))).collect());
        }
    }
    let texts = t
        .get("texts")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|x| text(x.get("textPt"))).collect())
        .unwrap_or_default();
    Ok(BdiTable {
        columns,
        rows,
        numbers,
        texts,
    })
}

/// The first `dd/mm/yyyy` date of the footnotes (the month-to-date cut-off).
#[must_use]
pub fn cutoff_of(texts: &[String]) -> Option<Date> {
    for t in texts {
        let b = t.as_bytes();
        for i in 0..b.len().saturating_sub(9) {
            let Some(s) = t.get(i..i + 10) else {
                continue;
            };
            let p: Vec<&str> = s.split('/').collect();
            if p.len() == 3 && p[0].len() == 2 && p[1].len() == 2 && p[2].len() == 4 {
                if let (Ok(d), Ok(m), Ok(y)) = (p[0].parse(), p[1].parse(), p[2].parse()) {
                    if let Ok(date) = Date::new(y, m, d) {
                        return Some(date);
                    }
                }
            }
        }
    }
    None
}

const MONTHS_PT: [&str; 12] = [
    "janeiro",
    "fevereiro",
    "marco",
    "abril",
    "maio",
    "junho",
    "julho",
    "agosto",
    "setembro",
    "outubro",
    "novembro",
    "dezembro",
];

/// The `(year, month)` named in parentheses at the end of a footnote ("(Setembro)"),
/// dated against the bulletin (a December name in January is last year).
#[must_use]
pub fn month_of(texts: &[String], bulletin: Date) -> Option<(i16, i8)> {
    for t in texts {
        let t = t.trim().trim_end_matches('.').trim();
        let (Some(open), true) = (t.rfind('('), t.ends_with(')')) else {
            continue;
        };
        let name = fold(&t[open + 1..t.len() - 1]);
        let m = MONTHS_PT.iter().position(|k| *k == name).or_else(|| {
            MONTHS_PT.iter().position(|k| {
                name.len() >= 3
                    && k.as_bytes()[..2] == name.as_bytes()[..2]
                    && k.ends_with(&name[name.len() - 1..])
                    && k.len().abs_diff(name.len()) <= 1
            })
        })?;
        let month = i8::try_from(m + 1).ok()?;
        let year = if month <= bulletin.month() {
            bulletin.year()
        } else {
            bulletin.year() - 1
        };
        return Some((year, month));
    }
    None
}

/// Month-to-date flows of a `SharesInvesVolum` page: `(investor, buy R$, sell R$)`.
#[must_use]
pub fn parse_daily(t: &BdiTable) -> Vec<(&'static str, f64, f64)> {
    t.rows
        .iter()
        .zip(&t.numbers)
        .filter_map(|(r, n)| {
            let key = investor_key(r.first()?.as_deref()?)?;
            Some((key, (*n.get(1)?)? * 1_000.0, (*n.get(3)?)? * 1_000.0))
        })
        .collect()
}

/// The monthly table: `(investor, market, value R$, share %)`.
#[must_use]
pub fn parse_monthly(t: &BdiTable) -> Vec<(&'static str, &'static str, f64, Option<f64>)> {
    let idx = |name: &str| t.columns.iter().position(|c| c == name);
    let mut out = Vec::new();
    for (r, n) in t.rows.iter().zip(&t.numbers) {
        let Some(key) = r.first().and_then(|c| c.as_deref()).and_then(investor_key) else {
            continue;
        };
        for (col, market) in MARKETS {
            let Some(v) = idx(&format!("{col}RS")).and_then(|i| *n.get(i)?) else {
                continue;
            };
            let share = idx(&format!("{col}Part")).and_then(|i| *n.get(i)?);
            out.push((key, market, v, share));
        }
    }
    out
}

/// The client.
#[derive(Debug, Clone)]
pub struct B3Bdi {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl B3Bdi {
    /// Client over `gateway`; `base` is [`BDI_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// The last session with published tables.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn workday(&self) -> Result<Date, ProviderError> {
        let req = GatewayRequest::new(B3_BDI, &format!("{}/table/workday", self.base))?
            .with_idempotent(true);
        let body = self.gateway.get(&req).await?.body;
        let s = String::from_utf8_lossy(&body);
        s.trim()
            .trim_matches('"')
            .get(..10)
            .and_then(|d| d.parse().ok())
            .ok_or_else(|| ProviderError::parse(B3_BDI, "workday"))
    }

    /// One table for one bulletin date (first page of 200 rows).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn table(&self, name: &str, day: Date) -> Result<BdiTable, ProviderError> {
        let url = format!("{}/table/{name}/{day}/{day}/1/200", self.base);
        let req = GatewayRequest::new(B3_BDI, &url)?
            .with_json_body(b"{}".to_vec())
            .with_idempotent(true);
        parse_table(&self.gateway.post(&req).await?.body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn participation_tables_parse() {
        let body = r#"{"table":{"columns":[{"name":"Investor"},{"name":"Buy"},{"name":"BuyPart"},{"name":"Sell"},{"name":"SellPart"}],
          "values":[["Investidor Estrangeiro",1000.5,55.0,900.0,50.0],["Institui��es Financeiras",10,1,20,2],["Total",1,1,1,1]],
          "texts":[{"textPt":"Dados acumulados do início do mês até o dia 28/10/2026."}]}}"#;
        let t = parse_table(body.as_bytes()).unwrap();
        let d = parse_daily(&t);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0], ("foreign", 1_000_500.0, 900_000.0));
        assert_eq!(d[1].0, "financial");
        assert_eq!(cutoff_of(&t.texts), Some(Date::constant(2026, 10, 28)));
        let texts = vec!["Volume do mês anterior (Setembro).".to_owned()];
        assert_eq!(
            month_of(&texts, Date::constant(2026, 10, 5)),
            Some((2026, 9))
        );
        let dec = vec!["x (Dezembro)".to_owned()];
        assert_eq!(month_of(&dec, Date::constant(2027, 1, 5)), Some((2026, 12)));
        let m = BdiTable {
            columns: vec!["Investor".into(), "VistaRS".into(), "VistaPart".into()],
            rows: vec![vec![Some("Outros".into()), None, None]],
            numbers: vec![vec![None, Some(5.0), Some(1.0)]],
            texts: vec![],
        };
        assert_eq!(parse_monthly(&m), vec![("other", "cash", 5.0, Some(1.0))]);
    }
}
