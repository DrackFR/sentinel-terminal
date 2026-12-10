//! FINRA TRACE public monthly volume reports (`TRACE`; PersonalBB `sources/finra_trace.py`),
//! keyless: `https://cdn.finra.org/trace/volume/monthly/TRACE_Public_Monthly_Report_<YYYY-MM>.xlsx`.
//!
//! One worksheet: row 1 names four groups of columns (`Trades`, `Par Value (in millions)`,
//! `Average Daily Trades`, `Average Daily Par Value (in millions)`), row 2 their parts
//! (`ATS`, `Interdealer`, `Customer`, `Total`), then one row per category (`CORP`,
//! `AGCY`, `CMO`, `TBA`, …). The groups are found by their titles, never by position.
//! The workbook is read in memory with a minimal cell reader (inline and shared strings,
//! numbers); FINRA's daily breadth and Treasury aggregates need API credentials and are
//! not read here. FINRA data: personal, non-commercial use, no redistribution.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};
use std::sync::Arc;

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};

/// Provider id.
pub const FINRA_TRACE: &str = "finra_trace";
/// Monthly report root (`…<YYYY-MM>.xlsx`).
pub const TRACE_MONTHLY: &str =
    "https://cdn.finra.org/trace/volume/monthly/TRACE_Public_Monthly_Report_";
/// The column groups: `(title, field)`.
pub const GROUPS: [(&str, &str); 4] = [
    ("Trades", "trades"),
    ("Par Value (in millions)", "par_mn"),
    ("Average Daily Trades", "avg_trades"),
    ("Average Daily Par Value (in millions)", "avg_par_mn"),
];
/// The parts of a group, in order.
pub const PARTS: [&str; 4] = ["ATS", "Interdealer", "Customer", "Total"];

/// A cell value.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Num(f64),
    Text(String),
}

/// `(row, column)` (0-based) → value of the first worksheet.
pub type Cells = BTreeMap<(u32, u32), Cell>;

/// One category of one month: `values[group][part]`.
#[derive(Debug, Clone, PartialEq)]
pub struct TraceRow {
    pub category: String,
    pub values: [[Option<f64>; 4]; 4],
}

fn bad(reason: &str) -> ProviderError {
    ProviderError::parse(FINRA_TRACE, reason.to_owned())
}

/// `B12` → `(11, 1)`.
fn cell_ref(r: &str) -> Option<(u32, u32)> {
    let split = r.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = r.split_at(split);
    let mut col = 0u32;
    for c in letters.bytes() {
        if !c.is_ascii_uppercase() {
            return None;
        }
        col = col * 26 + u32::from(c - b'A' + 1);
    }
    let row: u32 = digits.parse().ok()?;
    Some((row.checked_sub(1)?, col.checked_sub(1)?))
}

fn member(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    let mut entry = zip.by_name(name).ok()?;
    let mut buf = String::new();
    entry.read_to_string(&mut buf).ok()?;
    Some(buf)
}

/// Texts of `<si>` items of `sharedStrings.xml`.
fn shared_strings(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut in_t = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "si" => cur = Some(String::new()),
                "t" => in_t = true,
                _ => {}
            },
            Ok(Event::Text(t)) if in_t => {
                if let Some(c) = cur.as_mut() {
                    let s: &str = &t;
                    c.push_str(s);
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "si" => out.extend(cur.take()),
                "t" => in_t = false,
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// The cells of the first worksheet of an xlsx workbook.
///
/// # Errors
/// [`ProviderError::Parse`] for a non-workbook.
pub fn xlsx_cells(bytes: &[u8]) -> Result<Cells, ProviderError> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| bad("not an xlsx workbook"))?;
    let shared = member(&mut zip, "xl/sharedStrings.xml")
        .map(|x| shared_strings(&x))
        .unwrap_or_default();
    let sheet = member(&mut zip, "xl/worksheets/sheet1.xml").ok_or_else(|| bad("no sheet1"))?;
    let mut reader = Reader::from_str(&sheet);
    let mut cells = Cells::new();
    let mut at: Option<(u32, u32)> = None;
    let mut kind = String::new();
    let mut in_value = false;
    let mut buf = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "c" => {
                    at = None;
                    kind.clear();
                    buf.clear();
                    for a in e.attributes().flatten() {
                        let v = a.value.to_string();
                        match a.key.local_name().as_ref() {
                            "r" => at = cell_ref(&v),
                            "t" => kind = v,
                            _ => {}
                        }
                    }
                }
                "v" | "t" => in_value = true,
                _ => {}
            },
            Ok(Event::Text(t)) if in_value => {
                let s: &str = &t;
                buf.push_str(s);
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "v" | "t" => in_value = false,
                "c" => {
                    if let Some(pos) = at.take() {
                        let v = buf.trim();
                        let cell = match kind.as_str() {
                            "s" => v
                                .parse::<usize>()
                                .ok()
                                .and_then(|i| shared.get(i))
                                .map(|s| Cell::Text(s.clone())),
                            "inlineStr" | "str" => {
                                (!v.is_empty()).then(|| Cell::Text(v.to_owned()))
                            }
                            _ => v
                                .parse::<f64>()
                                .ok()
                                .filter(|x| x.is_finite())
                                .map(Cell::Num),
                        };
                        if let Some(c) = cell {
                            cells.insert(pos, c);
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad("malformed worksheet")),
            _ => {}
        }
    }
    Ok(cells)
}

/// The category rows of a monthly report.
///
/// # Errors
/// [`ProviderError::Parse`] when the group titles or the rows are missing.
pub fn parse_monthly(cells: &Cells) -> Result<Vec<TraceRow>, ProviderError> {
    let text = |r: u32, c: u32| match cells.get(&(r, c)) {
        Some(Cell::Text(s)) => Some(s.trim()),
        _ => None,
    };
    let mut starts: HashMap<usize, u32> = HashMap::new();
    for (&(r, c), v) in cells.range((0, 0)..(1, 0)) {
        if let (0, Cell::Text(s)) = (r, v) {
            if let Some(g) = GROUPS.iter().position(|(t, _)| t == &s.trim()) {
                starts.insert(g, c);
            }
        }
    }
    if starts.len() != GROUPS.len() {
        return Err(bad("unexpected monthly report format"));
    }
    for (g, start) in &starts {
        let _ = g;
        if (0..4).any(|k| text(1, start + k) != Some(PARTS[k as usize])) {
            return Err(bad("unexpected monthly report columns"));
        }
    }
    let last_row = cells.keys().map(|(r, _)| *r).max().unwrap_or(0);
    let mut out = Vec::new();
    for r in 2..=last_row {
        let Some(cat) = text(r, 0).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut values = [[None; 4]; 4];
        for (g, row) in values.iter_mut().enumerate() {
            let start = starts.get(&g).copied().unwrap_or(0);
            for (k, slot) in row.iter_mut().enumerate() {
                #[allow(clippy::cast_possible_truncation)]
                if let Some(Cell::Num(x)) = cells.get(&(r, start + k as u32)) {
                    *slot = Some(*x);
                }
            }
        }
        out.push(TraceRow {
            category: cat.to_owned(),
            values,
        });
    }
    if out.is_empty() {
        return Err(bad("missing volume rows"));
    }
    Ok(out)
}

/// The keyless FINRA monthly-report client.
#[derive(Debug, Clone)]
pub struct FinraTrace {
    gateway: Arc<HttpGateway>,
    base: String,
}

impl FinraTrace {
    /// Client over `gateway`; `base` is [`TRACE_MONTHLY`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, base: &str) -> Self {
        Self {
            gateway,
            base: base.to_owned(),
        }
    }

    /// The report of `month` (`YYYY-MM`), or `None` when it is not published (403/404).
    ///
    /// # Errors
    /// Other gateway errors, parse errors.
    pub async fn monthly(&self, month: &str) -> Result<Option<Vec<TraceRow>>, ProviderError> {
        let url = format!("{}{month}.xlsx", self.base);
        let req = GatewayRequest::new(FINRA_TRACE, &url)?.with_idempotent(true);
        match self.gateway.get(&req).await {
            Ok(resp) => Ok(Some(parse_monthly(&xlsx_cells(&resp.body)?)?)),
            Err(ProviderError::Status {
                status: 403 | 404, ..
            }) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// A synthetic one-sheet workbook of `cells` (inline strings and numbers), for tests.
#[doc(hidden)]
#[must_use]
pub fn test_workbook(rows: &[Vec<Option<Cell>>]) -> Vec<u8> {
    use std::io::Write;
    let mut xml = String::from(
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    for (r, row) in rows.iter().enumerate() {
        xml.push_str(&format!("<row r=\"{}\">", r + 1));
        for (c, cell) in row.iter().enumerate() {
            #[allow(clippy::cast_possible_truncation)]
            let col = char::from(b'A' + c as u8);
            match cell {
                Some(Cell::Text(s)) => xml.push_str(&format!(
                    "<c r=\"{col}{}\" t=\"inlineStr\"><is><t>{s}</t></is></c>",
                    r + 1
                )),
                Some(Cell::Num(x)) => {
                    xml.push_str(&format!("<c r=\"{col}{}\" t=\"n\"><v>{x}</v></c>", r + 1));
                }
                None => {}
            }
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    let mut out = Vec::new();
    {
        let mut w = zip::ZipWriter::new(Cursor::new(&mut out));
        let opts = zip::write::SimpleFileOptions::default();
        if w.start_file("xl/worksheets/sheet1.xml", opts).is_ok() {
            let _ = w.write_all(xml.as_bytes());
        }
        let _ = w.finish();
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn groups_are_found_by_title() {
        let t = |s: &str| Some(Cell::Text(s.to_owned()));
        let n = |x: f64| Some(Cell::Num(x));
        let mut head = vec![t("TRACE Report")];
        let mut parts = vec![None];
        let mut corp = vec![t("CORP")];
        for (g, (title, _)) in GROUPS.iter().enumerate() {
            for (k, p) in PARTS.iter().enumerate() {
                head.push(if k == 0 { t(title) } else { None });
                parts.push(t(p));
                #[allow(clippy::cast_precision_loss)]
                corp.push(n((g * 10 + k) as f64));
            }
        }
        let wb = test_workbook(&[head, parts, corp]);
        let rows = parse_monthly(&xlsx_cells(&wb).unwrap()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].category, "CORP");
        assert_eq!(rows[0].values[1][3], Some(13.0));
        assert!(xlsx_cells(b"nope").is_err());
        assert_eq!(cell_ref("AB3"), Some((2, 27)));
    }
}
