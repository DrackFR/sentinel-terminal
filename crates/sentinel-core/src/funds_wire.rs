//! `SHP1` wire DTOs of the PersonalBB parity batch L (funds and FIIs): one Desktop-only op,
//! `market.funds`, that answers every board of the batch (`FII`, `FIIS`, `FIIM`, `FUND`,
//! `FUNDS`, `FFLOW`, `FSCR`, `FCOMP`, `ICOMP`, `MEMB`, `CROWD`) with named,
//! column-oriented tables of numbers and texts plus a few scalar notes. The Desktop shell
//! turns one table into an Arrow batch (`fetch_dataset_arrow`, rule S3) and never sees
//! vendor payloads.
//!
//! Every answer carries its source block (capture time `known_at`, Rule D3); an answer
//! captured after the request's `as_of` is withheld. Re-exported by [`crate::shp1`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::shp1::MonitorSourceDto;

/// `market.funds`.
pub const OP_MARKET_FUNDS: &str = "market.funds";
/// Boards of `market.funds` (the catalog codes, lower case).
pub const FUNDS_BOARDS: [&str; 11] = [
    "fii", "fiis", "fiim", "fund", "funds", "fflow", "fscr", "fcomp", "icomp", "memb", "crowd",
];
/// Most rows of one table.
pub const MAX_FUNDS_ROWS: usize = 30_000;
/// Most tables of one answer.
pub const MAX_FUNDS_TABLES: usize = 8;
/// Most columns of one table.
pub const MAX_FUNDS_COLUMNS: usize = 64;
/// Most request parameters.
pub const MAX_FUNDS_PARAMS: usize = 16;

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

/// A board key or parameter value: 1–64 of `A-Z a-z 0-9 . _ - : / * space`.
#[must_use]
pub fn is_funds_text(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:/* ".contains(&b))
}

/// A table, column, note or parameter name: 1–32 of `a-z 0-9 _`.
#[must_use]
pub fn is_funds_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `market.funds` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FundsReq {
    /// One of [`FUNDS_BOARDS`].
    pub board: String,
    /// The board's subject (a ticker, a CNPJ, an index, a type; `*` = default).
    pub key: String,
    /// Board options ([`is_funds_name`] → [`is_funds_text`] or empty).
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl FundsReq {
    /// Checks the board, key and parameters and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !FUNDS_BOARDS.contains(&self.board.as_str()) {
            return Err(wire_error("shp1 funds: unsupported board"));
        }
        if !is_funds_text(&self.key) {
            return Err(wire_error("shp1 funds: bad key"));
        }
        if self.params.len() > MAX_FUNDS_PARAMS
            || !self
                .params
                .iter()
                .all(|(k, v)| is_funds_name(k) && (v.is_empty() || is_funds_text(v)))
        {
            return Err(wire_error("shp1 funds: bad params"));
        }
        if self.as_of.is_empty() || self.as_of.len() > 64 {
            return Err(wire_error("shp1 funds: as_of must be RFC 3339"));
        }
        self.as_of
            .parse::<jiff::Timestamp>()
            .map_err(|_| wire_error("shp1 funds: as_of must be RFC 3339"))
    }
}

/// One column: numbers (`num`) or texts (`text`), exactly one of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FundsColumnDto {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub num: Option<Vec<Option<f64>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Vec<Option<String>>>,
}

impl FundsColumnDto {
    /// A number column (non-finite values become gaps).
    #[must_use]
    pub fn num(name: &str, values: Vec<Option<f64>>) -> Self {
        Self {
            name: name.to_owned(),
            num: Some(
                values
                    .into_iter()
                    .map(|v| v.filter(|x| x.is_finite()))
                    .collect(),
            ),
            text: None,
        }
    }

    /// A text column.
    #[must_use]
    pub fn text(name: &str, values: Vec<Option<String>>) -> Self {
        Self {
            name: name.to_owned(),
            num: None,
            text: Some(values),
        }
    }

    /// Row count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.num
            .as_ref()
            .map(Vec::len)
            .or_else(|| self.text.as_ref().map(Vec::len))
            .unwrap_or(0)
    }

    /// No rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The number at `row`.
    #[must_use]
    pub fn num_at(&self, row: usize) -> Option<f64> {
        self.num
            .as_ref()
            .and_then(|v| v.get(row).copied().flatten())
    }

    /// The text at `row`.
    #[must_use]
    pub fn text_at(&self, row: usize) -> Option<&str> {
        self.text
            .as_ref()
            .and_then(|v| v.get(row))
            .and_then(Option::as_deref)
    }
}

/// One named table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FundsTableDto {
    pub name: String,
    pub columns: Vec<FundsColumnDto>,
}

impl FundsTableDto {
    /// Row count (of the first column).
    #[must_use]
    pub fn rows(&self) -> usize {
        self.columns.first().map_or(0, FundsColumnDto::len)
    }

    /// The column named `name`.
    #[must_use]
    pub fn column(&self, name: &str) -> Option<&FundsColumnDto> {
        self.columns.iter().find(|c| c.name == name)
    }
}

/// `market.funds` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FundsResp {
    pub board: String,
    pub key: String,
    pub source: MonitorSourceDto,
    pub refreshing: bool,
    /// Scalar facts of the answer (reference date, tracking fund, totals…), as text.
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    pub tables: Vec<FundsTableDto>,
}

impl FundsResp {
    /// An answer with no table yet.
    #[must_use]
    pub fn empty(req: &FundsReq, source: MonitorSourceDto) -> Self {
        Self {
            board: req.board.clone(),
            key: req.key.clone(),
            source,
            refreshing: false,
            notes: BTreeMap::new(),
            tables: Vec::new(),
        }
    }

    /// Bounds, shape and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.tables.len() > MAX_FUNDS_TABLES || self.notes.len() > 64 {
            return Err(wire_error("shp1 funds: too many tables"));
        }
        if !self
            .notes
            .iter()
            .all(|(k, v)| is_funds_name(k) && v.len() <= 2_048)
        {
            return Err(wire_error("shp1 funds: bad note"));
        }
        for t in &self.tables {
            if !is_funds_name(&t.name) || t.columns.len() > MAX_FUNDS_COLUMNS {
                return Err(wire_error("shp1 funds: bad table"));
            }
            let rows = t.rows();
            if rows > MAX_FUNDS_ROWS {
                return Err(wire_error("shp1 funds: too many rows"));
            }
            for c in &t.columns {
                if !is_funds_name(&c.name) || c.num.is_some() == c.text.is_some() || c.len() != rows
                {
                    return Err(wire_error("shp1 funds: bad column"));
                }
                if c.num
                    .as_ref()
                    .is_some_and(|v| v.iter().flatten().any(|x| !x.is_finite()))
                {
                    return Err(wire_error("shp1 funds: non-finite number"));
                }
                if c.text
                    .as_ref()
                    .is_some_and(|v| v.iter().flatten().any(|s| s.len() > 1_024))
                {
                    return Err(wire_error("shp1 funds: text too long"));
                }
            }
        }
        Ok(())
    }

    /// The table named `name`.
    #[must_use]
    pub fn table(&self, name: &str) -> Option<&FundsTableDto> {
        self.tables.iter().find(|t| t.name == name)
    }
}

/// Column-oriented table builder.
#[derive(Debug, Default)]
pub struct FundsTableBuilder {
    name: String,
    columns: Vec<FundsColumnDto>,
}

impl FundsTableBuilder {
    /// A table named `name`.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            columns: Vec::new(),
        }
    }

    /// Adds a number column.
    #[must_use]
    pub fn num(mut self, name: &str, values: Vec<Option<f64>>) -> Self {
        self.columns.push(FundsColumnDto::num(name, values));
        self
    }

    /// Adds a text column.
    #[must_use]
    pub fn text(mut self, name: &str, values: Vec<Option<String>>) -> Self {
        self.columns.push(FundsColumnDto::text(name, values));
        self
    }

    /// Adds a prebuilt column.
    #[must_use]
    pub fn column(mut self, column: FundsColumnDto) -> Self {
        self.columns.push(column);
        self
    }

    /// The table.
    #[must_use]
    pub fn build(self) -> FundsTableDto {
        FundsTableDto {
            name: self.name,
            columns: self.columns,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::shp1::IndexRowState;

    fn source() -> MonitorSourceDto {
        MonitorSourceDto {
            state: IndexRowState::Live,
            reason: None,
            source: Some("brapi".into()),
            personal_use: false,
            known_at: Some("2026-12-10T12:00:00Z".into()),
            delay_minutes: None,
        }
    }

    #[test]
    fn requests_check_board_key_and_params() {
        let mut req = FundsReq {
            board: "fii".into(),
            key: "HGLG11".into(),
            params: BTreeMap::from([("months".into(), "24".into())]),
            as_of: "2026-12-10T12:00:00Z".into(),
        };
        assert!(req.validate().is_ok());
        req.board = "nope".into();
        assert!(req.validate().is_err());
        req.board = "fcomp".into();
        req.key = "BOVA11;DROP".into();
        assert!(req.validate().is_err());
        req.key = "10.406.511/0001-61".into();
        assert!(req.validate().is_ok());
        req.params.insert("Bad".into(), "x".into());
        assert!(req.validate().is_err());
        req.params.clear();
        req.as_of = "yesterday".into();
        assert!(req.validate().is_err());
    }

    #[test]
    fn responses_refuse_ragged_or_non_finite_tables() {
        let req = FundsReq {
            board: "memb".into(),
            key: "IBOV".into(),
            params: BTreeMap::new(),
            as_of: "2026-12-10T12:00:00Z".into(),
        };
        let mut resp = FundsResp::empty(&req, source());
        resp.tables.push(
            FundsTableBuilder::new("members")
                .num("weight", vec![Some(0.03), Some(f64::NAN)])
                .text("ticker", vec![Some("WEGE3".into()), None])
                .build(),
        );
        assert!(resp.validate().is_ok());
        let t = resp.table("members").unwrap();
        assert_eq!(t.column("weight").unwrap().num_at(1), None);
        assert_eq!(t.column("ticker").unwrap().text_at(0), Some("WEGE3"));
        resp.tables[0]
            .columns
            .push(FundsColumnDto::num("short", vec![Some(1.0)]));
        assert!(resp.validate().is_err());
        resp.tables[0].columns.pop();
        resp.tables[0].columns[0].num.as_mut().unwrap()[0] = Some(f64::INFINITY);
        assert!(resp.validate().is_err());
    }
}
