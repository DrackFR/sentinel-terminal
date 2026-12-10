//! `SHP1` wire DTOs of the PersonalBB parity batch K (B3 derivatives and commodities):
//! one Desktop-only op, `market.board`, that answers every board of the batch (`COMM`,
//! `CT`, `CFVL`, `FUTOPT`, `OPTA`, `VXC`, `DSET`, `DEFI`, `COT`, `FG`) with named,
//! column-oriented tables of numbers and texts. The Desktop shell turns one table into
//! an Arrow batch (`fetch_dataset_arrow`, rule S3) and never sees vendor payloads.
//!
//! Every answer carries its source block (capture time `known_at`, Rule D3); an answer
//! captured after the request's `as_of` is withheld. Re-exported by [`crate::shp1`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::shp1::MonitorSourceDto;

/// `market.board`.
pub const OP_MARKET_BOARD: &str = "market.board";
/// Boards of `market.board`.
pub const BOARDS: [&str; 10] = [
    "comm", "ct", "cfvl", "futopt", "opta", "vxc", "dset", "defi", "cot", "fg",
];
/// Boards of the parity batch N (company events, credit and alternative data).
pub const BOARDS_N: [&str; 11] = [
    "setor", "mna", "ratg", "banks", "govc", "co2", "skpi", "altd", "attn", "regs", "splc",
];
/// Boards of the parity batch Q (published factor files: NEFIN-USP, French library).
pub const BOARDS_Q: [&str; 2] = ["fama", "nefin"];

/// Boards of the parity batch S (Brazil rates and credit).
pub const BOARDS_S: [&str; 9] = [
    "swap", "bond", "td", "deb", "auct", "cred", "crpr", "termp", "trace",
];

/// Boards of the parity batch W (news signals and research tools), answered by the
/// host's research service.
pub const BOARDS_W: [&str; 5] = ["nsig", "alrt", "aiod", "brief", "bi"];

/// Boards of the parity batch T (FX and global flows; `allqfx` = the FX contributors of
/// `ALLQ`).
pub const BOARDS_T: [&str; 10] = [
    "usd", "liq", "flow", "fxfc", "fxfm", "frd", "brmfx", "sdrv", "feds", "allqfx",
];

/// Boards of the parity batch U (macro economy).
pub const BOARDS_U: [&str; 8] = [
    "beco", "cycl", "ecfc", "fedm", "form", "nowc", "weif", "wma",
];
/// The board whose key is a formula ([`is_formula_text`]).
pub const FORMULA_BOARD: &str = "form";

/// Boards of the parity batch V (maps, trade and pricers).
pub const BOARDS_V: [&str; 7] = ["yasq", "cdsw", "swpm", "tran", "geo", "map", "tv"];

/// Boards of the 2026-12-10 finishing pass: `opos` (SPEC-0036 options positioning) and
/// `bas` (SPEC-0021 broker activity summary: B3 investor-type flow).
pub const BOARDS_X: [&str; 2] = ["opos", "bas"];

/// `true` when `board` is served by `market.board`.
#[must_use]
pub fn is_board(board: &str) -> bool {
    BOARDS.contains(&board)
        || BOARDS_N.contains(&board)
        || BOARDS_Q.contains(&board)
        || BOARDS_S.contains(&board)
        || BOARDS_T.contains(&board)
        || BOARDS_U.contains(&board)
        || BOARDS_V.contains(&board)
        || BOARDS_W.contains(&board)
        || BOARDS_X.contains(&board)
}

/// A `FORM` key: 1–200 of the board-text characters plus `( ) + , ^`.
#[must_use]
pub fn is_formula_text(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= crate::macro_lab::form::MAX_FORMULA_LEN
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:/*=^ ()+,".contains(&b))
}
/// Most rows of one table.
pub const MAX_BOARD_ROWS: usize = 20_000;
/// Most tables of one answer.
pub const MAX_BOARD_TABLES: usize = 8;
/// Most columns of one table.
pub const MAX_BOARD_COLUMNS: usize = 64;
/// Most request parameters.
pub const MAX_BOARD_PARAMS: usize = 12;

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

/// A board key or parameter value: 1–64 of `A-Z a-z 0-9 . _ - : / * = ^ space`.
#[must_use]
pub fn is_board_text(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:/*=^ ".contains(&b))
}

/// A table, column or parameter name: 1–32 of `a-z 0-9 _`.
#[must_use]
pub fn is_board_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `market.board` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardReq {
    /// One of [`BOARDS`], [`BOARDS_N`], [`BOARDS_Q`], [`BOARDS_S`], [`BOARDS_T`], [`BOARDS_U`],
    /// [`BOARDS_V`] or [`BOARDS_W`].
    pub board: String,
    /// The board's subject (a root, an underlying, a dataset id, a view; `*` = default).
    pub key: String,
    /// Board options ([`is_board_name`] → [`is_board_text`]).
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl BoardReq {
    /// Checks the board, key and parameters and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !is_board(&self.board) {
            return Err(wire_error("shp1 board: unsupported board"));
        }
        let key_ok = if self.board == FORMULA_BOARD {
            is_formula_text(&self.key)
        } else {
            is_board_text(&self.key)
        };
        if !key_ok {
            return Err(wire_error("shp1 board: bad key"));
        }
        if self.params.len() > MAX_BOARD_PARAMS
            || !self
                .params
                .iter()
                .all(|(k, v)| is_board_name(k) && (v.is_empty() || is_board_text(v)))
        {
            return Err(wire_error("shp1 board: bad params"));
        }
        if self.as_of.is_empty() || self.as_of.len() > 64 {
            return Err(wire_error("shp1 board: as_of must be RFC 3339"));
        }
        self.as_of
            .parse::<jiff::Timestamp>()
            .map_err(|_| wire_error("shp1 board: as_of must be RFC 3339"))
    }
}

/// One column: numbers (`num`) or texts (`text`), exactly one of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardColumnDto {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub num: Option<Vec<Option<f64>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Vec<Option<String>>>,
}

impl BoardColumnDto {
    /// A number column.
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
}

/// One named table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardTableDto {
    pub name: String,
    pub columns: Vec<BoardColumnDto>,
}

impl BoardTableDto {
    /// Row count (of the first column).
    #[must_use]
    pub fn rows(&self) -> usize {
        self.columns.first().map_or(0, BoardColumnDto::len)
    }
}

/// `market.board` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardResp {
    pub board: String,
    pub key: String,
    pub source: MonitorSourceDto,
    pub refreshing: bool,
    /// Scalar facts of the answer (front contract, max pain, …), shown as text.
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    pub tables: Vec<BoardTableDto>,
}

impl BoardResp {
    /// An answer with no table yet.
    #[must_use]
    pub fn empty(req: &BoardReq, source: MonitorSourceDto) -> Self {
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
        if self.tables.len() > MAX_BOARD_TABLES || self.notes.len() > 64 {
            return Err(wire_error("shp1 board: too many tables"));
        }
        if !self
            .notes
            .iter()
            .all(|(k, v)| is_board_name(k) && v.len() <= 512)
        {
            return Err(wire_error("shp1 board: bad note"));
        }
        for t in &self.tables {
            if !is_board_name(&t.name) || t.columns.len() > MAX_BOARD_COLUMNS {
                return Err(wire_error("shp1 board: bad table"));
            }
            let rows = t.rows();
            if rows > MAX_BOARD_ROWS {
                return Err(wire_error("shp1 board: too many rows"));
            }
            for c in &t.columns {
                if !is_board_name(&c.name) || c.num.is_some() == c.text.is_some() || c.len() != rows
                {
                    return Err(wire_error("shp1 board: bad column"));
                }
                if c.num
                    .as_ref()
                    .is_some_and(|v| v.iter().flatten().any(|x| !x.is_finite()))
                {
                    return Err(wire_error("shp1 board: non-finite number"));
                }
                if c.text
                    .as_ref()
                    .is_some_and(|v| v.iter().flatten().any(|s| s.len() > 1_024))
                {
                    return Err(wire_error("shp1 board: text too long"));
                }
            }
        }
        Ok(())
    }

    /// The table named `name`.
    #[must_use]
    pub fn table(&self, name: &str) -> Option<&BoardTableDto> {
        self.tables.iter().find(|t| t.name == name)
    }
}

/// Column-oriented table builder used by the host.
#[derive(Debug, Default)]
pub struct TableBuilder {
    name: String,
    columns: Vec<BoardColumnDto>,
}

impl TableBuilder {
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
        self.columns.push(BoardColumnDto::num(name, values));
        self
    }

    /// Adds a text column.
    #[must_use]
    pub fn text(mut self, name: &str, values: Vec<Option<String>>) -> Self {
        self.columns.push(BoardColumnDto::text(name, values));
        self
    }

    /// The table.
    #[must_use]
    pub fn build(self) -> BoardTableDto {
        BoardTableDto {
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
            source: Some("cftc".into()),
            personal_use: false,
            known_at: Some("2026-12-09T18:00:00Z".into()),
            delay_minutes: None,
        }
    }

    #[test]
    fn requests_check_board_key_and_params() {
        let mut req = BoardReq {
            board: "cot".into(),
            key: "*".into(),
            params: BTreeMap::from([("window".into(), "3Y".into())]),
            as_of: "2026-12-09T18:00:00Z".into(),
        };
        assert!(req.validate().is_ok());
        req.board = "nope".into();
        assert!(req.validate().is_err());
        req.board = "ct".into();
        req.key = "WTI;DROP".into();
        assert!(req.validate().is_err());
        req.key = "WTI".into();
        req.params.insert("Bad".into(), "x".into());
        assert!(req.validate().is_err());
    }

    #[test]
    fn responses_refuse_ragged_or_non_finite_tables() {
        let req = BoardReq {
            board: "fg".into(),
            key: "*".into(),
            params: BTreeMap::new(),
            as_of: "2026-12-09T18:00:00Z".into(),
        };
        let mut resp = BoardResp::empty(&req, source());
        resp.tables.push(
            TableBuilder::new("history")
                .num("value", vec![Some(1.0), Some(f64::NAN)])
                .text("label", vec![Some("Fear".into()), None])
                .build(),
        );
        // NaN is mapped to a gap by the builder.
        assert!(resp.validate().is_ok());
        assert_eq!(resp.tables[0].columns[0].num.as_ref().unwrap()[1], None);
        resp.tables[0]
            .columns
            .push(BoardColumnDto::num("short", vec![Some(1.0)]));
        assert!(resp.validate().is_err());
        resp.tables[0].columns.pop();
        resp.tables[0].columns[0].num.as_mut().unwrap()[0] = Some(f64::INFINITY);
        assert!(resp.validate().is_err());
    }
}
