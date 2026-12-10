//! `SHP1` wire DTOs of the company profile and ownership batch (PersonalBB parity batch
//! M): the Desktop-only `company.data` op behind `COMP`, `FDMT`, `SEGM`, `OWNN`, `MGMT`,
//! `INS`, `FHLD`, `RELS`, `IDS`, `CNPJ` and the CVM section of `HDS`.
//!
//! One op, one `kind` per view. The answer is a small set of named tables (typed columns,
//! at most [`MAX_COMPANY_ROWS`] rows each) plus headline facts and notes, all built by the
//! host from its in-memory display references (never persisted). Every answer carries its
//! capture time (`known_at`, Rule D3); an answer captured after the request's `as_of` is
//! withheld. Re-exported by [`crate::shp1`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::shp1::MonitorSourceDto;

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

/// `company.data`: company profile and ownership views (parity batch M).
pub const OP_COMPANY_DATA: &str = "company.data";

/// `FDMT`: fundamentals table of typed B3 tickers (brapi v2).
pub const COMPANY_KIND_FDMT: &str = "fdmt";
/// `COMP`: comparables of one B3 company against its peers (brapi v2).
pub const COMPANY_KIND_COMP: &str = "comp";
/// `SEGM`: revenue by segment and activity (brapi v2 revenue sources).
pub const COMPANY_KIND_SEGM: &str = "segm";
/// `OWNN`: the ownership network (brapi v2, CVM Reference Form).
pub const COMPANY_KIND_OWNN: &str = "ownn";
/// `HDS` (B3): controllers and 5% holders from the CVM Reference Form.
pub const COMPANY_KIND_HOLDERS: &str = "holders";
/// `MGMT`: management, board, committees and pay (CVM Reference Form).
pub const COMPANY_KIND_MGMT: &str = "mgmt";
/// `INS`: insider trades (brapi Pro, CVM monthly reports).
pub const COMPANY_KIND_INS: &str = "ins";
/// `FHLD`: funds holding a B3 security (brapi v2, CVM CDA).
pub const COMPANY_KIND_FHLD: &str = "fhld";
/// `RELS`: related securities of one issuer (CVM FCA + brapi).
pub const COMPANY_KIND_RELS: &str = "rels";
/// `IDS`: identifier crosswalk (CVM FCA, OpenFIGI, GLEIF, SEC).
pub const COMPANY_KIND_IDS: &str = "ids";
/// `CNPJ`: the Receita Federal CNPJ registry (BrasilAPI mirror).
pub const COMPANY_KIND_CNPJ: &str = "cnpj";

/// `WACC`: cost of capital (CAPM, after-tax cost of debt; parity batch O).
pub const COMPANY_KIND_WACC: &str = "wacc";
/// `DCF`: FCFF (or residual income) valuation from the filed statements.
pub const COMPANY_KIND_DCF: &str = "dcf";
/// `DCFMC`: Monte Carlo distribution of the DCF value per share.
pub const COMPANY_KIND_DCFMC: &str = "dcfmc";
/// `FFLD`: valuation football field (value-per-share ranges by method).
pub const COMPANY_KIND_FFLD: &str = "ffld";
/// `SCORE`: Piotroski, Altman and Beneish by fiscal year.
pub const COMPANY_KIND_SCORE: &str = "score";
/// `ERNM`: option-implied earnings move against past earnings-day moves.
pub const COMPANY_KIND_ERNM: &str = "ernm";
/// `EST`: the user's own estimates and their surprise against reported results.
pub const COMPANY_KIND_EST: &str = "est";
/// `MODL`: per-metric, per-period model of the estimates kept by `EST`.
pub const COMPANY_KIND_MODL: &str = "modl";

/// `user.state` namespace of the `EST` estimates (one append-only row per key).
pub const ESTIMATES_NS: &str = "estimates";

/// Kinds `company.data` serves.
pub const COMPANY_KINDS: [&str; 19] = [
    COMPANY_KIND_FDMT,
    COMPANY_KIND_COMP,
    COMPANY_KIND_SEGM,
    COMPANY_KIND_OWNN,
    COMPANY_KIND_HOLDERS,
    COMPANY_KIND_MGMT,
    COMPANY_KIND_INS,
    COMPANY_KIND_FHLD,
    COMPANY_KIND_RELS,
    COMPANY_KIND_IDS,
    COMPANY_KIND_CNPJ,
    COMPANY_KIND_WACC,
    COMPANY_KIND_DCF,
    COMPANY_KIND_DCFMC,
    COMPANY_KIND_FFLD,
    COMPANY_KIND_SCORE,
    COMPANY_KIND_ERNM,
    COMPANY_KIND_EST,
    COMPANY_KIND_MODL,
];

/// Most symbols one request names.
pub const MAX_COMPANY_SYMBOLS: usize = 20;
/// Most rows of one table (the answer travels as JSON, Rule S3: at most 1,000 rows).
pub const MAX_COMPANY_ROWS: usize = 1_000;
/// Most tables of one answer.
pub const MAX_COMPANY_TABLES: usize = 8;
/// Most columns of one table.
pub const MAX_COMPANY_COLUMNS: usize = 40;
/// Most request parameters (the `DCF` drivers and overrides need more than eight).
pub const MAX_COMPANY_PARAMS: usize = 24;
/// Longest text cell, in bytes (longer text is cut by the host).
pub const MAX_COMPANY_TEXT: usize = 4_000;

/// Column formats a table declares (how the desktop renders the number).
pub const COMPANY_FORMATS: [&str; 8] =
    ["text", "num", "int", "money", "pct", "mult", "date", "bool"];

/// A symbol: 1–24 of `A-Z 0-9 . -` (B3 and US tickers, a 14-digit CNPJ, a LEI).
#[must_use]
pub fn is_company_symbol(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 24
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

fn is_param_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 24 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

fn is_param_value(s: &str) -> bool {
    s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:,".contains(&b))
}

/// `company.data` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanyDataReq {
    /// One of [`COMPANY_KINDS`].
    pub kind: String,
    /// The symbols the view is about (upper case); the first is the subject.
    #[serde(default)]
    pub symbols: Vec<String>,
    /// View options (`mode`, `period`, `depth`, `min`, `pf`, `months`, `peers`, ...).
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl CompanyDataReq {
    /// Checks the kind, symbols and parameters and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !COMPANY_KINDS.contains(&self.kind.as_str()) {
            return Err(wire_error("shp1 company: unsupported kind"));
        }
        if self.symbols.len() > MAX_COMPANY_SYMBOLS
            || !self.symbols.iter().all(|s| is_company_symbol(s))
        {
            return Err(wire_error("shp1 company: bad symbols"));
        }
        if self.params.len() > MAX_COMPANY_PARAMS
            || !self
                .params
                .iter()
                .all(|(k, v)| is_param_name(k) && is_param_value(v))
        {
            return Err(wire_error("shp1 company: bad params"));
        }
        if self.as_of.is_empty() || self.as_of.len() > 64 {
            return Err(wire_error("shp1 company: bad as_of"));
        }
        self.as_of
            .parse::<jiff::Timestamp>()
            .map_err(|_| wire_error("shp1 company: bad as_of"))
    }

    /// A parameter, trimmed; `None` when absent or empty.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .get(name)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    }
}

/// One headline fact (`label: value`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyFactDto {
    pub label: String,
    pub value: String,
}

/// One column of a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyColumnDto {
    /// Machine key (`[a-z0-9_]`, unique within the answer for one type).
    pub key: String,
    /// Display label.
    pub label: String,
    /// One of [`COMPANY_FORMATS`]; `text`/`date` cells are strings, `bool` booleans,
    /// every other format numbers (`pct` as a fraction, `mult` as a plain ratio).
    pub format: String,
}

impl CompanyColumnDto {
    /// A column.
    #[must_use]
    pub fn new(key: &str, label: &str, format: &str) -> Self {
        Self {
            key: key.to_owned(),
            label: label.to_owned(),
            format: format.to_owned(),
        }
    }

    /// `true` when the cells are strings.
    #[must_use]
    pub fn is_text(&self) -> bool {
        matches!(self.format.as_str(), "text" | "date")
    }
}

/// One table cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CompanyCell {
    Bool(bool),
    Num(f64),
    Text(String),
}

/// One named table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanyTableDto {
    /// Machine name (`[a-z0-9_]`).
    pub name: String,
    /// Display title.
    pub title: String,
    pub columns: Vec<CompanyColumnDto>,
    /// Rows, one cell per column (`None` = no value, never zero).
    pub rows: Vec<Vec<Option<CompanyCell>>>,
}

impl CompanyTableDto {
    /// An empty table.
    #[must_use]
    pub fn new(name: &str, title: &str, columns: Vec<CompanyColumnDto>) -> Self {
        Self {
            name: name.to_owned(),
            title: title.to_owned(),
            columns,
            rows: Vec::new(),
        }
    }
}

/// `company.data` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanyDataResp {
    pub kind: String,
    /// A background refresh is running.
    pub refreshing: bool,
    /// Source, state, reason and capture time of the answer.
    pub source: MonitorSourceDto,
    /// The subject (company name, ticker).
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub facts: Vec<CompanyFactDto>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub tables: Vec<CompanyTableDto>,
}

impl CompanyDataResp {
    /// Checks the table bounds, cell types and finiteness.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.tables.len() > MAX_COMPANY_TABLES {
            return Err(wire_error("shp1 company: too many tables"));
        }
        for t in &self.tables {
            if t.rows.len() > MAX_COMPANY_ROWS || t.columns.len() > MAX_COMPANY_COLUMNS {
                return Err(wire_error("shp1 company: table too large"));
            }
            if !t
                .columns
                .iter()
                .all(|c| COMPANY_FORMATS.contains(&c.format.as_str()))
            {
                return Err(wire_error("shp1 company: bad column format"));
            }
            for row in &t.rows {
                if row.len() != t.columns.len() {
                    return Err(wire_error("shp1 company: ragged row"));
                }
                for (cell, col) in row.iter().zip(&t.columns) {
                    let ok = match cell {
                        None => true,
                        Some(CompanyCell::Text(s)) => col.is_text() && s.len() <= MAX_COMPANY_TEXT,
                        Some(CompanyCell::Num(x)) => {
                            !col.is_text() && col.format != "bool" && x.is_finite()
                        }
                        Some(CompanyCell::Bool(_)) => col.format == "bool",
                    };
                    if !ok {
                        return Err(wire_error("shp1 company: bad cell"));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(kind: &str, symbols: &[&str]) -> CompanyDataReq {
        CompanyDataReq {
            kind: kind.to_owned(),
            symbols: symbols.iter().map(|s| (*s).to_owned()).collect(),
            params: BTreeMap::new(),
            as_of: "2026-12-10T12:00:00Z".to_owned(),
        }
    }

    #[test]
    fn requests_are_checked() {
        assert!(req("fdmt", &["PETR4", "VALE3"]).validate().is_ok());
        assert!(req("nope", &["PETR4"]).validate().is_err());
        assert!(req("fdmt", &["petr4"]).validate().is_err());
        let mut r = req("ownn", &["PETR4"]);
        r.params.insert("depth".into(), "2".into());
        assert!(r.validate().is_ok());
        r.params.insert("Bad".into(), "x".into());
        assert!(r.validate().is_err());
        let mut r = req("segm", &[]);
        r.params
            .insert("activity".into(), "energy.electricity".into());
        assert_eq!(r.param("activity"), Some("energy.electricity"));
        r.as_of = "yesterday".into();
        assert!(r.validate().is_err());
    }

    #[test]
    fn answers_are_checked() {
        let mut t = CompanyTableDto::new(
            "t",
            "T",
            vec![
                CompanyColumnDto::new("name", "Name", "text"),
                CompanyColumnDto::new("pe", "P/E", "mult"),
            ],
        );
        t.rows.push(vec![
            Some(CompanyCell::Text("A".into())),
            Some(CompanyCell::Num(3.5)),
        ]);
        t.rows.push(vec![None, None]);
        let mut resp = CompanyDataResp {
            kind: "fdmt".into(),
            refreshing: false,
            source: MonitorSourceDto {
                state: crate::shp1::IndexRowState::Live,
                reason: None,
                source: Some("brapi".into()),
                personal_use: false,
                known_at: None,
                delay_minutes: None,
            },
            title: None,
            facts: vec![],
            notes: vec![],
            tables: vec![t],
        };
        assert!(resp.validate().is_ok());
        resp.tables[0].rows[0][1] = Some(CompanyCell::Num(f64::NAN));
        assert!(resp.validate().is_err());
        resp.tables[0].rows[0] = vec![Some(CompanyCell::Num(1.0)), None];
        assert!(resp.validate().is_err());
    }
}
