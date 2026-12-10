//! `SHP1` wire DTOs of the PersonalBB parity batch R (portfolio and research): two
//! Desktop-only ops over the user's own documents, which the host keeps in its SQLite
//! state (Rule S4):
//!
//! * `portfolio.write` records ledger entries (append-only: a correction is a `REVERSAL`
//!   line plus a new entry, nothing is deleted), imports a ledger CSV, and edits the
//!   research documents: custom data fields (`UDF`, with every value's history), journal
//!   notes (`JRNL`) and allocation sleeves (`ALOC`).
//! * `portfolio.board` answers every view of the batch (`PORT`, `LEDGER`, `ALOC`, `VTGT`,
//!   `PLAN`, `LOOK`, `RMSI`, `RMST`, `UDF`, `JRNL`) with the `company.data` answer shape
//!   (facts, notes, typed tables).
//!
//! Point in time (Rule D3): every stored line carries the instant the host recorded it
//! (`recorded_at`); a board asked `as_of` an instant only sees what was recorded by then.
//! Re-exported by [`crate::shp1`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

/// `portfolio.write`: ledger entries and research documents.
pub const OP_PORTFOLIO_WRITE: &str = "portfolio.write";
/// `portfolio.board`: the batch R views.
pub const OP_PORTFOLIO_BOARD: &str = "portfolio.board";

/// Boards of `portfolio.board` (catalog codes, lower case; `ledger` is the PORT ledger tab).
pub const PORTFOLIO_BOARDS: [&str; 10] = [
    "port", "ledger", "aloc", "vtgt", "plan", "look", "rmsi", "rmst", "udf", "jrnl",
];

/// `user_state` namespace of the ledger lines (managed by `portfolio.write` only).
pub const LEDGER_NS: &str = "pf_ledger";
/// Custom field definitions.
pub const UDF_DEFS_NS: &str = "pf_udf_defs";
/// Custom field values (one entry per ticker and field, with its history).
pub const UDF_VALUES_NS: &str = "pf_udf_vals";
/// Journal notes.
pub const JOURNAL_NS: &str = "pf_journal";
/// Allocation sleeves.
pub const SLEEVES_NS: &str = "pf_aloc";
/// Prefix every batch R namespace shares (reserved: `user.state` refuses it).
pub const PORTFOLIO_NS_PREFIX: &str = "pf_";

/// Most ledger lines.
pub const MAX_LEDGER_ENTRIES: usize = 20_000;
/// Most lines one CSV import adds.
pub const MAX_IMPORT_LINES: usize = 5_000;
/// Largest CSV accepted, in bytes.
pub const MAX_IMPORT_BYTES: usize = 1024 * 1024;
/// Most custom field definitions.
pub const MAX_UDF_DEFS: usize = 200;
/// Most stored (ticker, field) values.
pub const MAX_UDF_VALUES: usize = 20_000;
/// Most history points kept per (ticker, field).
pub const MAX_UDF_HISTORY: usize = 500;
/// Most journal notes.
pub const MAX_JOURNAL: usize = 10_000;
/// Most allocation sleeves.
pub const MAX_SLEEVES: usize = 50;
/// Most members of one sleeve.
pub const MAX_SLEEVE_MEMBERS: usize = 60;
/// Longest free text (note body, thesis), in bytes.
pub const MAX_TEXT: usize = 8_000;
/// Longest short text (label, title, account), in bytes.
pub const MAX_SHORT: usize = 120;
/// Most request parameters of a board.
pub const MAX_PF_PARAMS: usize = 24;

/// A ticker: 1–24 of `A-Z 0-9 . - ^ =` (B3, US, an index or an FX pair).
#[must_use]
pub fn is_pf_ticker(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 24
        && s.bytes().all(|b| {
            b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'^' | b'=')
        })
}

/// An account name: 1–32 of `A-Z 0-9 _ -`.
#[must_use]
pub fn is_pf_account(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// A custom field mnemonic: `UD_` then 1–40 of `A-Z 0-9 _`.
#[must_use]
pub fn is_udf_field(s: &str) -> bool {
    s.len() <= 43
        && s.strip_prefix("UD_").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// A document id: 1–40 of `a-z 0-9 -`.
#[must_use]
pub fn is_doc_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_text(s: &str, max: usize) -> bool {
    s.len() <= max && !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
}

fn is_short(s: &str) -> bool {
    is_text(s, MAX_SHORT) && !s.contains('\n')
}

/// A civil date `YYYY-MM-DD`.
fn civil(s: &str) -> Option<jiff::civil::Date> {
    if s.len() != 10 {
        return None;
    }
    s.parse::<jiff::civil::Date>().ok()
}

/// Parses `YYYY-MM-DD` (also `YYYYMMDD` and `DD/MM/YYYY`, the Brazilian form) to ISO.
#[must_use]
pub fn parse_trade_date(s: &str) -> Option<String> {
    let s = s.trim();
    if let Some(d) = civil(s) {
        return Some(d.to_string());
    }
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        return civil(&format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..])).map(|d| d.to_string());
    }
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() == 3 && parts[2].len() == 4 {
        let iso = format!("{}-{:0>2}-{:0>2}", parts[2], parts[1], parts[0]);
        return civil(&iso).map(|d| d.to_string());
    }
    None
}

/// A number typed the Brazilian (`1.234,56`) or the English (`1,234.56`) way.
#[must_use]
pub fn parse_number(raw: &str) -> Option<f64> {
    let mut s: String = raw
        .trim()
        .replace("R$", "")
        .replace("US$", "")
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '%')
        .collect();
    if s.is_empty() {
        return None;
    }
    let comma = s.rfind(',');
    let dot = s.rfind('.');
    s = match (comma, dot) {
        (Some(c), Some(d)) if c > d => s.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => s.replace(',', ""),
        (Some(_), None) if s.matches(',').count() > 1 => s.replace(',', ""),
        (Some(_), None) => s.replace(',', "."),
        (None, Some(_)) if s.matches('.').count() > 1 => s.replace('.', ""),
        _ => s,
    };
    s.parse::<f64>().ok().filter(|x| x.is_finite())
}

// ------------------------------------------------------------------ ledger

/// Kind of a ledger line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum LedgerKind {
    Buy,
    Sell,
    Dividend,
    Jcp,
    Fee,
    Deposit,
    Withdraw,
    Split,
    Reversal,
}

impl LedgerKind {
    /// The upper-case name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Buy => "BUY",
            Self::Sell => "SELL",
            Self::Dividend => "DIVIDEND",
            Self::Jcp => "JCP",
            Self::Fee => "FEE",
            Self::Deposit => "DEPOSIT",
            Self::Withdraw => "WITHDRAW",
            Self::Split => "SPLIT",
            Self::Reversal => "REVERSAL",
        }
    }

    /// The kind named `s` (case-insensitive; Portuguese aliases `COMPRA`, `VENDA`,
    /// `DIVIDENDO`, `TAXA`, `APORTE`, `RETIRADA`, `DESDOBRAMENTO`).
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_uppercase().as_str() {
            "BUY" | "COMPRA" | "C" => Self::Buy,
            "SELL" | "VENDA" | "V" => Self::Sell,
            "DIVIDEND" | "DIVIDENDO" | "DIV" | "RENDIMENTO" => Self::Dividend,
            "JCP" => Self::Jcp,
            "FEE" | "TAXA" => Self::Fee,
            "DEPOSIT" | "APORTE" => Self::Deposit,
            "WITHDRAW" | "RETIRADA" | "SAQUE" => Self::Withdraw,
            "SPLIT" | "DESDOBRAMENTO" => Self::Split,
            _ => return None,
        })
    }
}

/// A ledger line as the user types it (`portfolio.write` / `ledger_add`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerEntryInput {
    /// `BUY`, `SELL`, `DIVIDEND`, `JCP`, `FEE`, `DEPOSIT`, `WITHDRAW` or `SPLIT`.
    pub kind: String,
    /// Trade date (`YYYY-MM-DD`).
    pub trade_date: String,
    /// Account (default `PRINCIPAL`).
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub ticker: Option<String>,
    /// Quantity (`BUY`/`SELL`).
    #[serde(default)]
    pub qty: Option<f64>,
    /// Unit price (`BUY`/`SELL`) or the split ratio (`SPLIT`: 2 = one share becomes two).
    #[serde(default)]
    pub price: Option<f64>,
    /// Cash amount of income, fees, deposits and withdrawals.
    #[serde(default)]
    pub amount: Option<f64>,
    /// ISO currency (default `BRL`).
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// A stored ledger line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub id: u64,
    pub kind: LedgerKind,
    pub trade_date: String,
    pub account: String,
    pub ticker: Option<String>,
    pub qty: f64,
    pub price: f64,
    /// Signed cash effect (a buy is negative).
    pub amount: f64,
    pub currency: String,
    pub note: Option<String>,
    /// The line a `REVERSAL` cancels.
    pub reverses_id: Option<u64>,
    /// When the host recorded the line (RFC 3339, Rule D3).
    pub recorded_at: String,
}

impl LedgerEntryInput {
    /// The checked line with its signed cash effect (PersonalBB's rules), before the host
    /// gives it an id and a record time.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] naming what is wrong (never echoing the input).
    pub fn normalize(&self) -> Result<LedgerEntry, CoreError> {
        let kind =
            LedgerKind::parse(&self.kind).ok_or_else(|| wire_error("ledger: unknown kind"))?;
        let trade_date =
            parse_trade_date(&self.trade_date).ok_or_else(|| wire_error("ledger: bad date"))?;
        let account = self
            .account
            .as_deref()
            .map(|a| a.trim().to_ascii_uppercase())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "PRINCIPAL".to_owned());
        if !is_pf_account(&account) {
            return Err(wire_error("ledger: bad account"));
        }
        let ticker = self
            .ticker
            .as_deref()
            .map(|t| t.trim().to_ascii_uppercase())
            .filter(|t| !t.is_empty());
        if ticker.as_deref().is_some_and(|t| !is_pf_ticker(t)) {
            return Err(wire_error("ledger: bad ticker"));
        }
        let currency = self
            .currency
            .as_deref()
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "BRL".to_owned());
        if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(wire_error("ledger: bad currency"));
        }
        let note = self
            .note
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned);
        if note.as_deref().is_some_and(|n| !is_text(n, 500)) {
            return Err(wire_error("ledger: note too long"));
        }
        let finite = |x: Option<f64>| x.filter(|v| v.is_finite()).unwrap_or(0.0);
        let qty = finite(self.qty);
        let price = finite(self.price);
        let raw_amount = finite(self.amount);
        if qty < 0.0 || price < 0.0 {
            return Err(wire_error("ledger: quantity and price are positive"));
        }
        let amount = match kind {
            LedgerKind::Buy | LedgerKind::Sell => {
                if ticker.is_none() || qty <= 0.0 || price <= 0.0 {
                    return Err(wire_error(
                        "ledger: BUY/SELL need a ticker, a positive quantity and a price",
                    ));
                }
                if kind == LedgerKind::Buy {
                    -qty * price
                } else {
                    qty * price
                }
            }
            LedgerKind::Split => {
                if ticker.is_none() || price <= 0.0 {
                    return Err(wire_error("ledger: SPLIT needs a ticker and the ratio"));
                }
                0.0
            }
            LedgerKind::Fee | LedgerKind::Withdraw => -raw_amount.abs(),
            LedgerKind::Dividend | LedgerKind::Jcp | LedgerKind::Deposit => raw_amount.abs(),
            LedgerKind::Reversal => return Err(wire_error("ledger: use ledger_reverse")),
        };
        if matches!(
            kind,
            LedgerKind::Dividend
                | LedgerKind::Jcp
                | LedgerKind::Fee
                | LedgerKind::Deposit
                | LedgerKind::Withdraw
        ) && amount == 0.0
        {
            return Err(wire_error("ledger: the amount is missing"));
        }
        if matches!(kind, LedgerKind::Dividend | LedgerKind::Jcp) && ticker.is_none() {
            return Err(wire_error("ledger: income needs its ticker"));
        }
        let (qty, price) = match kind {
            LedgerKind::Buy | LedgerKind::Sell => (qty, price),
            LedgerKind::Split => (0.0, price),
            _ => (0.0, 0.0),
        };
        Ok(LedgerEntry {
            id: 0,
            kind,
            trade_date,
            account,
            ticker,
            qty,
            price,
            amount,
            currency,
            note,
            reverses_id: None,
            recorded_at: String::new(),
        })
    }
}

/// Parses a ledger CSV (`,` or `;` separated, a header row naming the columns `kind`,
/// `trade_date` / `date`, `account`, `ticker`, `qty`, `price`, `amount`, `currency`,
/// `note`; Portuguese names `tipo`, `data`, `conta`, `ativo`, `quantidade`, `preco`,
/// `valor`, `moeda`, `nota` too). Every line is checked; one bad line refuses the file
/// and says which line.
///
/// # Errors
/// `Err((line number, reason))` (1-based, the header is line 1).
pub fn parse_ledger_csv(text: &str) -> Result<Vec<LedgerEntry>, (usize, &'static str)> {
    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty());
    let Some((_, header)) = lines.next() else {
        return Err((1, "empty file"));
    };
    let sep = if header.matches(';').count() > header.matches(',').count() {
        ';'
    } else {
        ','
    };
    let names: Vec<String> = header
        .split(sep)
        .map(|h| h.trim().trim_matches('"').to_ascii_lowercase())
        .collect();
    let col = |aliases: &[&str]| names.iter().position(|n| aliases.contains(&n.as_str()));
    let ix_kind = col(&["kind", "tipo", "type"]).ok_or((1, "no kind column"))?;
    let ix_date = col(&["trade_date", "date", "data"]).ok_or((1, "no date column"))?;
    let ix_account = col(&["account", "conta"]);
    let ix_ticker = col(&["ticker", "ativo", "symbol", "codigo"]);
    let ix_qty = col(&["qty", "quantity", "quantidade", "qtde"]);
    let ix_price = col(&["price", "preco", "preço"]);
    let ix_amount = col(&["amount", "valor", "value"]);
    let ix_currency = col(&["currency", "moeda"]);
    let ix_note = col(&["note", "nota", "notes"]);
    let mut out = Vec::new();
    for (i, line) in lines {
        let no = i + 1;
        if out.len() >= MAX_IMPORT_LINES {
            return Err((no, "too many lines"));
        }
        let cells: Vec<&str> = line
            .split(sep)
            .map(|c| c.trim().trim_matches('"').trim())
            .collect();
        let cell = |ix: Option<usize>| {
            ix.and_then(|i| cells.get(i))
                .map(|c| (*c).to_owned())
                .filter(|c| !c.is_empty())
        };
        let num = |ix: Option<usize>| -> Result<Option<f64>, (usize, &'static str)> {
            match cell(ix) {
                None => Ok(None),
                Some(c) => parse_number(&c).map(Some).ok_or((no, "bad number")),
            }
        };
        let input = LedgerEntryInput {
            kind: cell(Some(ix_kind)).ok_or((no, "no kind"))?,
            trade_date: cell(Some(ix_date)).ok_or((no, "no date"))?,
            account: cell(ix_account),
            ticker: cell(ix_ticker),
            qty: num(ix_qty)?,
            price: num(ix_price)?,
            amount: num(ix_amount)?,
            currency: cell(ix_currency),
            note: cell(ix_note),
        };
        let entry = input.normalize().map_err(|e| {
            let reason = match e {
                CoreError::InvalidPayload(r) if r.contains("kind") => "unknown kind",
                CoreError::InvalidPayload(r) if r.contains("date") => "bad date",
                CoreError::InvalidPayload(r) if r.contains("ticker") => "bad or missing ticker",
                CoreError::InvalidPayload(r) if r.contains("amount") => "missing amount",
                _ => "invalid line",
            };
            (no, reason)
        })?;
        out.push(entry);
    }
    if out.is_empty() {
        return Err((1, "no lines"));
    }
    Ok(out)
}

/// The lines in force: no `REVERSAL` line and no line a reversal cancels, ordered by
/// trade date then id.
#[must_use]
pub fn active_entries(entries: &[LedgerEntry]) -> Vec<&LedgerEntry> {
    let reversed: std::collections::BTreeSet<u64> =
        entries.iter().filter_map(|e| e.reverses_id).collect();
    let mut out: Vec<&LedgerEntry> = entries
        .iter()
        .filter(|e| e.kind != LedgerKind::Reversal && !reversed.contains(&e.id))
        .collect();
    out.sort_by(|a, b| a.trade_date.cmp(&b.trade_date).then(a.id.cmp(&b.id)));
    out
}

// ------------------------------------------------------------------ custom fields

/// Kinds of a custom field's value.
pub const UDF_KINDS: [&str; 8] = [
    "enum", "text", "longtext", "number", "price", "percent", "date", "tickers",
];

/// The idea stage field `RMSI` groups by.
pub const UDF_STAGE: &str = "UD_BUYSIDE_EQ_IDEA_STAGE";
/// Stages of an idea, in pipeline order.
pub const IDEA_STAGES: [&str; 7] = [
    "IDEA", "WIP", "ACTIVE", "APPROVED", "INVESTED", "EXITED", "PASSED",
];
/// Internal recommendation.
pub const UDF_REC: &str = "UD_BUYSIDE_EQ_REC";
/// Base / bull / bear target prices.
pub const UDF_TARGET_BASE: &str = "UD_BUYSIDE_EQ_TARGET_BASE";
pub const UDF_TARGET_BULL: &str = "UD_BUYSIDE_EQ_TARGET_BULL";
pub const UDF_TARGET_BEAR: &str = "UD_BUYSIDE_EQ_TARGET_BEAR";
/// Investment thesis.
pub const UDF_THESIS: &str = "UD_BUYSIDE_EQ_THESIS";
/// Theme, analyst, conviction and peer group.
pub const UDF_THEME: &str = "UD_BUYSIDE_EQ_THEME";
pub const UDF_ANALYST: &str = "UD_BUYSIDE_EQ_ANALYST";
pub const UDF_CONVICTION: &str = "UD_BUYSIDE_EQ_CONVICTION";
pub const UDF_PEERS: &str = "UD_BUYSIDE_EQ_PEER_GROUP";

/// A custom field definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UdfFieldDef {
    /// Mnemonic (`UD_…`).
    pub field: String,
    pub label: String,
    /// One of [`UDF_KINDS`].
    pub kind: String,
    /// Allowed values of an `enum` field.
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Shipped with the app (cannot be deleted).
    #[serde(default)]
    pub builtin: bool,
}

impl UdfFieldDef {
    fn of(field: &str, label: &str, kind: &str, options: &[&str]) -> Self {
        Self {
            field: field.to_owned(),
            label: label.to_owned(),
            kind: kind.to_owned(),
            options: options.iter().map(|o| (*o).to_owned()).collect(),
            description: None,
            builtin: true,
        }
    }

    /// Checks the mnemonic, label, kind and options.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if !is_udf_field(&self.field) {
            return Err(wire_error("udf: the mnemonic is UD_ then A-Z 0-9 _"));
        }
        if self.label.trim().is_empty() || !is_short(&self.label) {
            return Err(wire_error("udf: bad label"));
        }
        if !UDF_KINDS.contains(&self.kind.as_str()) {
            return Err(wire_error("udf: unknown kind"));
        }
        if (self.kind == "enum") == self.options.is_empty()
            || self.options.len() > 30
            || !self.options.iter().all(|o| !o.is_empty() && is_short(o))
        {
            return Err(wire_error(
                "udf: an enum field lists 1-30 options, others none",
            ));
        }
        if self
            .description
            .as_deref()
            .is_some_and(|d| !is_text(d, 1_000))
        {
            return Err(wire_error("udf: description too long"));
        }
        Ok(())
    }

    /// The canonical stored text of `raw` for this field, or why it does not fit.
    ///
    /// # Errors
    /// A short reason.
    pub fn check_value(&self, raw: &str) -> Result<String, &'static str> {
        let v = raw.trim();
        match self.kind.as_str() {
            "enum" => self
                .options
                .iter()
                .find(|o| o.eq_ignore_ascii_case(v))
                .cloned()
                .ok_or("not one of the field's options"),
            "number" | "price" | "percent" => parse_number(v)
                .map(|x| format!("{x}"))
                .ok_or("not a number"),
            "date" => parse_trade_date(v).ok_or("not a date (YYYY-MM-DD)"),
            "tickers" => {
                let list: Vec<String> = v
                    .split([' ', ',', ';'])
                    .map(|t| t.trim().to_ascii_uppercase())
                    .filter(|t| !t.is_empty())
                    .collect();
                if list.is_empty() || list.len() > 40 || !list.iter().all(|t| is_pf_ticker(t)) {
                    return Err("not a ticker list");
                }
                Ok(list.join(" "))
            }
            "text" if is_short(v) => Ok(v.to_owned()),
            "longtext" if is_text(v, MAX_TEXT) => Ok(v.to_owned()),
            _ => Err("text too long"),
        }
    }
}

/// The fields shipped with the app (the research views read them).
#[must_use]
pub fn builtin_udf_fields() -> Vec<UdfFieldDef> {
    vec![
        UdfFieldDef::of(UDF_STAGE, "Idea stage", "enum", &IDEA_STAGES),
        UdfFieldDef::of(UDF_REC, "Recommendation", "enum", &["BUY", "HOLD", "SELL"]),
        UdfFieldDef::of(UDF_TARGET_BASE, "Target (base)", "price", &[]),
        UdfFieldDef::of(UDF_TARGET_BULL, "Target (bull)", "price", &[]),
        UdfFieldDef::of(UDF_TARGET_BEAR, "Target (bear)", "price", &[]),
        UdfFieldDef::of(UDF_THESIS, "Investment thesis", "longtext", &[]),
        UdfFieldDef::of(UDF_THEME, "Theme", "text", &[]),
        UdfFieldDef::of(UDF_ANALYST, "Analyst", "text", &[]),
        UdfFieldDef::of(UDF_CONVICTION, "Conviction (1-5)", "number", &[]),
        UdfFieldDef::of(UDF_PEERS, "Peer group", "tickers", &[]),
    ]
}

/// One point of a custom value's history (`value: None` = cleared).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UdfPoint {
    pub value: Option<String>,
    /// When the host recorded it (RFC 3339).
    pub at: String,
}

/// The stored history of one (ticker, field) value, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UdfHistory {
    pub ticker: String,
    pub field: String,
    pub history: Vec<UdfPoint>,
}

impl UdfHistory {
    /// The value in force at `as_of` (the last point recorded at or before it) and when
    /// it was set.
    #[must_use]
    pub fn at(&self, as_of: &str) -> Option<&UdfPoint> {
        self.history
            .iter()
            .rev()
            .find(|p| p.at.as_str() <= as_of)
            .filter(|p| p.value.is_some())
    }
}

/// The `user_state` key of a (ticker, field) value.
#[must_use]
pub fn udf_key(ticker: &str, field: &str) -> String {
    format!("{ticker}|{field}")
}

// ------------------------------------------------------------------ journal

/// Kinds of a journal note.
pub const JOURNAL_KINDS: [&str; 4] = ["NOTE", "THESIS", "DECISION", "REVIEW"];

/// A journal note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalDoc {
    /// Given by the host on the first save.
    #[serde(default)]
    pub id: Option<String>,
    /// The day the note is about (`YYYY-MM-DD`).
    pub date: String,
    /// One of [`JOURNAL_KINDS`].
    pub kind: String,
    #[serde(default)]
    pub ticker: Option<String>,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// First save (host).
    #[serde(default)]
    pub created_at: Option<String>,
    /// Last save (host).
    #[serde(default)]
    pub updated_at: Option<String>,
}

impl JournalDoc {
    /// Checks and normalizes the note (upper-case kind and ticker, ISO date).
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn normalized(mut self) -> Result<Self, CoreError> {
        if self.id.as_deref().is_some_and(|i| !is_doc_id(i)) {
            return Err(wire_error("journal: bad id"));
        }
        self.date = parse_trade_date(&self.date).ok_or_else(|| wire_error("journal: bad date"))?;
        self.kind = self.kind.trim().to_ascii_uppercase();
        if !JOURNAL_KINDS.contains(&self.kind.as_str()) {
            return Err(wire_error("journal: unknown kind"));
        }
        self.ticker = self
            .ticker
            .map(|t| t.trim().to_ascii_uppercase())
            .filter(|t| !t.is_empty());
        if self.ticker.as_deref().is_some_and(|t| !is_pf_ticker(t)) {
            return Err(wire_error("journal: bad ticker"));
        }
        self.title = self.title.trim().to_owned();
        if self.title.is_empty() || !is_short(&self.title) || !is_text(&self.body, MAX_TEXT) {
            return Err(wire_error(
                "journal: a title is needed; texts have a size limit",
            ));
        }
        if self.tags.len() > 12 || !self.tags.iter().all(|t| !t.is_empty() && is_short(t)) {
            return Err(wire_error("journal: bad tags"));
        }
        Ok(self)
    }
}

// ------------------------------------------------------------------ allocation

/// Ways a sleeve splits its target among its members.
pub const SLEEVE_METHODS: [&str; 4] = ["FIXED", "EW", "IVOL", "RP"];

/// One member of a sleeve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SleeveMember {
    pub ticker: String,
    /// Weight inside the sleeve in % (`FIXED` only).
    #[serde(default)]
    pub weight_pct: Option<f64>,
}

/// An allocation sleeve: a slice of the portfolio with its target and band.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SleeveDoc {
    /// Given by the host on the first save.
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub asset_class: Option<String>,
    /// Target share of the portfolio, in %.
    pub target_pct: f64,
    /// Tolerance band around the target, in percentage points (default 5).
    #[serde(default)]
    pub band_pct: Option<f64>,
    /// One of [`SLEEVE_METHODS`].
    pub method: String,
    pub members: Vec<SleeveMember>,
}

impl SleeveDoc {
    /// Checks and normalizes the sleeve.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn normalized(mut self) -> Result<Self, CoreError> {
        if self.id.as_deref().is_some_and(|i| !is_doc_id(i)) {
            return Err(wire_error("aloc: bad id"));
        }
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() || !is_short(&self.name) {
            return Err(wire_error("aloc: a sleeve needs a name"));
        }
        if self.asset_class.as_deref().is_some_and(|c| !is_short(c)) {
            return Err(wire_error("aloc: bad asset class"));
        }
        if !(0.0..=100.0).contains(&self.target_pct) {
            return Err(wire_error("aloc: the target is 0-100%"));
        }
        if self.band_pct.is_some_and(|b| !(0.0..=50.0).contains(&b)) {
            return Err(wire_error("aloc: the band is 0-50 points"));
        }
        self.method = self.method.trim().to_ascii_uppercase();
        if !SLEEVE_METHODS.contains(&self.method.as_str()) {
            return Err(wire_error("aloc: unknown method"));
        }
        if self.members.is_empty() || self.members.len() > MAX_SLEEVE_MEMBERS {
            return Err(wire_error("aloc: a sleeve has 1-60 members"));
        }
        let mut seen = std::collections::BTreeSet::new();
        for m in &mut self.members {
            m.ticker = m.ticker.trim().to_ascii_uppercase();
            if !is_pf_ticker(&m.ticker) || !seen.insert(m.ticker.clone()) {
                return Err(wire_error("aloc: bad or repeated member"));
            }
            if m.weight_pct.is_some_and(|w| !w.is_finite() || w < 0.0) {
                return Err(wire_error("aloc: member weights are positive"));
            }
        }
        if self.method == "FIXED" {
            let sum: f64 = self.members.iter().filter_map(|m| m.weight_pct).sum();
            if self.members.iter().any(|m| m.weight_pct.is_none()) || (sum - 100.0).abs() > 0.01 {
                return Err(wire_error("aloc: FIXED member weights add up to 100%"));
            }
        }
        Ok(self)
    }
}

// ------------------------------------------------------------------ requests

/// `portfolio.write` request (`action` tag).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortfolioWriteReq {
    /// Appends one ledger line.
    LedgerAdd { entry: LedgerEntryInput },
    /// Appends a `REVERSAL` line cancelling line `id`.
    LedgerReverse {
        id: u64,
        #[serde(default)]
        note: Option<String>,
    },
    /// Appends every line of a CSV (all or nothing).
    LedgerImport { csv: String },
    /// Creates or replaces a custom field definition.
    UdfDefine { def: UdfFieldDef },
    /// Deletes a user field (its values stay in the history store until cleared).
    UdfUndefine { field: String },
    /// Sets (or with `value: None` clears) a ticker's field value; the history keeps it.
    UdfSet {
        ticker: String,
        field: String,
        #[serde(default)]
        value: Option<String>,
    },
    /// Creates or replaces a journal note.
    JournalPut { doc: JournalDoc },
    /// Deletes a journal note.
    JournalDelete { id: String },
    /// Creates or replaces an allocation sleeve.
    SleevePut { doc: SleeveDoc },
    /// Deletes an allocation sleeve.
    SleeveDelete { id: String },
}

impl PortfolioWriteReq {
    /// Shape checks that need no stored state.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::LedgerAdd { entry } => entry.normalize().map(|_| ()),
            Self::LedgerReverse { note, .. } => {
                if note.as_deref().is_some_and(|n| !is_text(n, 500)) {
                    return Err(wire_error("ledger: note too long"));
                }
                Ok(())
            }
            Self::LedgerImport { csv } => {
                if csv.len() > MAX_IMPORT_BYTES {
                    return Err(wire_error("ledger: the file is too large"));
                }
                Ok(())
            }
            Self::UdfDefine { def } => def.validate(),
            Self::UdfUndefine { field } => {
                if is_udf_field(field) {
                    Ok(())
                } else {
                    Err(wire_error("udf: bad field"))
                }
            }
            Self::UdfSet {
                ticker,
                field,
                value,
            } => {
                if !is_pf_ticker(ticker) || !is_udf_field(field) {
                    return Err(wire_error("udf: bad ticker or field"));
                }
                if value.as_deref().is_some_and(|v| v.len() > MAX_TEXT) {
                    return Err(wire_error("udf: value too long"));
                }
                Ok(())
            }
            Self::JournalPut { doc } => doc.clone().normalized().map(|_| ()),
            Self::SleevePut { doc } => doc.clone().normalized().map(|_| ()),
            Self::JournalDelete { id } | Self::SleeveDelete { id } => {
                if is_doc_id(id) {
                    Ok(())
                } else {
                    Err(wire_error("portfolio: bad id"))
                }
            }
        }
    }
}

/// `portfolio.write` answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioWriteResp {
    /// The id of the line or document written.
    #[serde(default)]
    pub id: Option<String>,
    /// Lines written (an import: every line).
    pub count: u32,
}

/// `portfolio.board` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortfolioBoardReq {
    /// One of [`PORTFOLIO_BOARDS`].
    pub board: String,
    /// The subject: a ticker (`RMST`, `UDF`), a typed list (`VTGT`, `LOOK`:
    /// `PETR4:40 VALE3`), or empty (the ledger).
    #[serde(default)]
    pub key: String,
    /// Board options (`[a-z_]` names; short values).
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl PortfolioBoardReq {
    /// Checks the board, key and parameters and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !PORTFOLIO_BOARDS.contains(&self.board.as_str()) {
            return Err(wire_error("shp1 portfolio: unsupported board"));
        }
        if self.key.len() > 600
            || !self
                .key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" .-^=:,;%@_".contains(&b))
        {
            return Err(wire_error("shp1 portfolio: bad key"));
        }
        if self.params.len() > MAX_PF_PARAMS
            || !self.params.iter().all(|(k, v)| {
                !k.is_empty()
                    && k.len() <= 24
                    && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                    && v.len() <= 64
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b" .-_:,%".contains(&b))
            })
        {
            return Err(wire_error("shp1 portfolio: bad params"));
        }
        if self.as_of.is_empty() || self.as_of.len() > 64 {
            return Err(wire_error("shp1 portfolio: bad as_of"));
        }
        self.as_of
            .parse::<jiff::Timestamp>()
            .map_err(|_| wire_error("shp1 portfolio: bad as_of"))
    }

    /// A parameter, trimmed; `None` when absent or empty.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .get(name)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    }

    /// A numeric parameter (Brazilian or English notation).
    #[must_use]
    pub fn num(&self, name: &str) -> Option<f64> {
        self.param(name).and_then(parse_number)
    }
}

/// `portfolio.board` answer: the `company.data` answer shape (facts, notes, typed tables),
/// with `kind` = the board.
pub type PortfolioBoardResp = crate::company_wire::CompanyDataResp;

/// A typed position list `PETR4:40 VALE3 IVVB11:20%` (weights optional, in %, or values):
/// `(ticker, number)`.
///
/// # Errors
/// [`CoreError::InvalidPayload`] for a part that is not `TICKER[:number]`.
pub fn parse_position_list(text: &str) -> Result<Vec<(String, Option<f64>)>, CoreError> {
    let mut out: Vec<(String, Option<f64>)> = Vec::new();
    for part in text.split([' ', ',', ';']).filter(|p| !p.trim().is_empty()) {
        let (t, w) = match part.split_once(':') {
            Some((t, w)) => (
                t,
                Some(parse_number(w).ok_or_else(|| wire_error("list: bad weight"))?),
            ),
            None => (part, None),
        };
        let t = t.trim().to_ascii_uppercase();
        if !is_pf_ticker(&t) {
            return Err(wire_error("list: bad ticker"));
        }
        if w.is_some_and(|x| x < 0.0) {
            return Err(wire_error("list: weights are positive"));
        }
        if !out.iter().any(|(x, _)| *x == t) {
            out.push((t, w));
        }
    }
    if out.len() > 60 {
        return Err(wire_error("list: at most 60 tickers"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn input(
        kind: &str,
        ticker: Option<&str>,
        qty: f64,
        price: f64,
        amount: f64,
    ) -> LedgerEntryInput {
        LedgerEntryInput {
            kind: kind.into(),
            trade_date: "2026-01-05".into(),
            ticker: ticker.map(Into::into),
            qty: Some(qty),
            price: Some(price),
            amount: Some(amount),
            ..LedgerEntryInput::default()
        }
    }

    #[test]
    fn ledger_lines_get_their_signed_cash() {
        let buy = input("buy", Some("petr4"), 100.0, 30.0, 0.0)
            .normalize()
            .unwrap();
        assert_eq!(buy.kind, LedgerKind::Buy);
        assert_eq!(buy.ticker.as_deref(), Some("PETR4"));
        assert!((buy.amount + 3000.0).abs() < 1e-9);
        assert_eq!(buy.account, "PRINCIPAL");
        let fee = input("TAXA", None, 0.0, 0.0, 12.0).normalize().unwrap();
        assert!((fee.amount + 12.0).abs() < 1e-9);
        let div = input("DIVIDEND", Some("PETR4"), 0.0, 0.0, -50.0)
            .normalize()
            .unwrap();
        assert!((div.amount - 50.0).abs() < 1e-9);
        assert!(input("BUY", None, 1.0, 1.0, 0.0).normalize().is_err());
        assert!(input("SPLIT", Some("PETR4"), 0.0, 0.0, 0.0)
            .normalize()
            .is_err());
        assert!(input("NOPE", Some("PETR4"), 1.0, 1.0, 0.0)
            .normalize()
            .is_err());
        assert!(input("DEPOSIT", None, 0.0, 0.0, 0.0).normalize().is_err());
    }

    #[test]
    fn dates_and_numbers_parse_both_ways() {
        assert_eq!(parse_trade_date("20260105").as_deref(), Some("2026-01-05"));
        assert_eq!(parse_trade_date("5/1/2026").as_deref(), Some("2026-01-05"));
        assert_eq!(parse_trade_date("2026-13-01"), None);
        assert_eq!(parse_number("1.234,56"), Some(1234.56));
        assert_eq!(parse_number("1,234.56"), Some(1234.56));
        assert_eq!(parse_number("12,5%"), Some(12.5));
        assert_eq!(parse_number("R$ 10.000.000"), Some(10_000_000.0));
        assert_eq!(parse_number("abc"), None);
    }

    #[test]
    fn csv_import_is_all_or_nothing() {
        let ok = "tipo;data;ativo;quantidade;preco;valor\nCOMPRA;05/01/2026;PETR4;100;30,50;\nDIVIDENDO;2026-02-01;PETR4;;;12,30\n";
        let lines = parse_ledger_csv(ok).unwrap();
        assert_eq!(lines.len(), 2);
        assert!((lines[0].amount + 3050.0).abs() < 1e-9);
        let bad = "kind,date,ticker,qty,price\nBUY,2026-01-05,PETR4,100,30\nBUY,2026-01-06,,1,1\n";
        assert_eq!(parse_ledger_csv(bad).unwrap_err().0, 3);
        assert!(parse_ledger_csv("ticker,qty\nPETR4,1\n").is_err());
    }

    #[test]
    fn reversed_lines_leave_the_active_set() {
        let mut a = input("BUY", Some("PETR4"), 1.0, 1.0, 0.0)
            .normalize()
            .unwrap();
        a.id = 1;
        let mut b = a.clone();
        b.id = 2;
        let mut r = a.clone();
        r.id = 3;
        r.kind = LedgerKind::Reversal;
        r.reverses_id = Some(1);
        let all = [a, b, r];
        let act = active_entries(&all);
        assert_eq!(act.len(), 1);
        assert_eq!(act[0].id, 2);
    }

    #[test]
    fn custom_fields_check_their_values() {
        let defs = builtin_udf_fields();
        let stage = defs.iter().find(|d| d.field == UDF_STAGE).unwrap();
        assert_eq!(stage.check_value("wip").unwrap(), "WIP");
        assert!(stage.check_value("maybe").is_err());
        let target = defs.iter().find(|d| d.field == UDF_TARGET_BASE).unwrap();
        assert_eq!(target.check_value("42,5").unwrap(), "42.5");
        let peers = defs.iter().find(|d| d.field == UDF_PEERS).unwrap();
        assert_eq!(peers.check_value("prio3, recv3").unwrap(), "PRIO3 RECV3");
        for d in &defs {
            assert!(d.validate().is_ok(), "{}", d.field);
        }
        let h = UdfHistory {
            ticker: "PETR4".into(),
            field: UDF_STAGE.into(),
            history: vec![
                UdfPoint {
                    value: Some("IDEA".into()),
                    at: "2026-01-01T00:00:00Z".into(),
                },
                UdfPoint {
                    value: Some("WIP".into()),
                    at: "2026-02-01T00:00:00Z".into(),
                },
            ],
        };
        assert_eq!(
            h.at("2026-01-15T00:00:00Z").unwrap().value.as_deref(),
            Some("IDEA")
        );
        assert!(h.at("2025-12-31T00:00:00Z").is_none());
    }

    #[test]
    fn sleeves_and_requests_are_checked() {
        let s = SleeveDoc {
            id: None,
            name: "Ações BR".into(),
            asset_class: Some("equity".into()),
            target_pct: 60.0,
            band_pct: None,
            method: "fixed".into(),
            members: vec![
                SleeveMember {
                    ticker: "petr4".into(),
                    weight_pct: Some(50.0),
                },
                SleeveMember {
                    ticker: "VALE3".into(),
                    weight_pct: Some(50.0),
                },
            ],
        };
        let n = s.clone().normalized().unwrap();
        assert_eq!(n.method, "FIXED");
        assert_eq!(n.members[0].ticker, "PETR4");
        let mut bad = s;
        bad.members[1].weight_pct = Some(40.0);
        assert!(bad.normalized().is_err());
        let req = PortfolioBoardReq {
            board: "vtgt".into(),
            key: "PETR4:40 VALE3".into(),
            params: BTreeMap::from([("target".into(), "15".into())]),
            as_of: "2026-12-10T12:00:00Z".into(),
        };
        assert!(req.validate().is_ok());
        assert_eq!(req.num("target"), Some(15.0));
        assert_eq!(
            parse_position_list(&req.key).unwrap(),
            vec![("PETR4".into(), Some(40.0)), ("VALE3".into(), None)]
        );
        let w = PortfolioWriteReq::LedgerReverse { id: 3, note: None };
        assert!(w.validate().is_ok());
        let w = PortfolioWriteReq::JournalDelete {
            id: "Bad Id".into(),
        };
        assert!(w.validate().is_err());
    }
}
