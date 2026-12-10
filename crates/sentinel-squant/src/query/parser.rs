//! Recursive-descent SQQ parser producing the canonical AST (SPEC-0015 §4.6.1).
//!
//! Canonicalisation happens here (one pass, after each call is parsed): registry aliases
//! are replaced by their `alias_of` target, `rolling(x, w, R)` becomes `ts.R(x, w)`,
//! `rolling_*(x, n)` becomes `ts.*(x, nB)`, `portfolio("n")` becomes `holdings("PORT:n")`,
//! `NTM` becomes `BF1`, `calendarize = true` becomes `year_end = "12-31"`, magnitudes are
//! folded by the lexer, and negative numeric literals are folded.

use std::collections::BTreeSet;

use jiff::Timestamp;

use super::ast::{
    Adjust, Arg, AsOfStage, BinOp, DBound, DatesStage, Expr, ExprKind, Fill, Freq, Item,
    LetBinding, MetaKind, OrderStage, PValue, Pit, QueryAst, RBound, SetOp, Shape, UExpr, UKind,
    UKwarg, ALL_KWARGS, DEFAULT_PREV_STEPS, OPTION_VALUES,
};
use super::error::{ErrorCode, QResult, QueryError, Span};
use super::lexer::{lex, DUnit, Tok, Token};
use crate::catalog;

/// Reserved words (§4.6.1 keyword list, plus `opt`/`ukwarg` names).
pub const KEYWORDS: &[&str] = &[
    "universe",
    "let",
    "where",
    "select",
    "group",
    "by",
    "dates",
    "freq",
    "fill",
    "as_of",
    "pit",
    "rolling",
    "fixed",
    "adjust",
    "currency",
    "order",
    "asc",
    "desc",
    "limit",
    "shape",
    "long",
    "wide",
    "options",
    "and",
    "or",
    "not",
    "in",
    "between",
    "true",
    "false",
    "null",
    "none",
    "prev",
    "at",
    "scheme",
    "mic",
    "ids",
    "members",
    "watchlist",
    "saved",
    "screen",
    "holdings",
    "portfolio",
    "peers",
    "all",
    "listing",
    "primary",
    "nulls",
    "sort",
    "date_format",
    "scale",
    "addcols",
    "asset_class",
    "country",
    "sector",
];

/// Bare aggregate names whose reduction axis is ambiguous (`E220`).
pub const AMBIGUOUS_AGGREGATES: &[&str] = &["avg", "sum", "median", "count", "min", "max", "wavg"];

/// Maximum positional + named arguments per call.
pub const MAX_CALL_ARGS: usize = 16;
/// Maximum literals per `in` list.
pub const MAX_IN_LIST: usize = 1_000;
/// Maximum nesting depth enforced by the parser itself (§4.6.12): the 65th level fails
/// `E400` before the parser recurses further, so no text can exhaust the stack.
pub const MAX_PARSE_DEPTH: u32 = 64;
/// Bounds of `limit n` and `fill prev(n)` (§4.6.12, `E109`).
pub const MAX_LIMIT: u64 = 20_000;
/// Upper bound of step counts (`prev(n)`, `ts.lag` …), equal to the `7830B` window limit.
pub const MAX_STEPS: u64 = 7_830;

fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}

/// Parses SQQ text into the canonical AST.
pub fn parse(src: &str) -> QResult<QueryAst> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
        pending: None,
    };
    let ast = p.query()?;
    Ok(ast)
}

/// Re-parses the canonical print of an AST that arrived as JSON (no 16 KiB text cap; the
/// JSON reader's byte cap and [`super::validate`] bound it). Used by the canonical
/// fixed-point check of [`super::ast::QueryAst::from_json`].
pub(crate) fn parse_canonical(src: &str) -> QResult<QueryAst> {
    let toks = super::lexer::lex_unbounded(src)?;
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
        pending: None,
    };
    p.query()
}

/// Parses a standalone universe expression (used for `saved(...)` bodies).
pub fn parse_uexpr(src: &str) -> QResult<UExpr> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
        pending: None,
    };
    let u = p.uexpr()?;
    p.expect_eof()?;
    Ok(u)
}

/// Parses a standalone expression (used for catalog derivations and registry examples).
pub fn parse_expr(src: &str) -> QResult<Expr> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
        pending: None,
    };
    let e = p.expr()?;
    p.expect_eof()?;
    Ok(e)
}

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    /// Current nesting depth (parentheses, prefix operators, operator chains, call arguments,
    /// universe terms). Bounded by [`MAX_PARSE_DEPTH`] before any further recursion.
    depth: u32,
    /// A parenthesised expression already parsed by [`Parser::pvalue`] (tuple detection),
    /// consumed by the next [`Parser::primary`] so nothing is parsed twice.
    pending: Option<Expr>,
}

impl Parser {
    fn peek(&self) -> &Tok {
        self.peek_at(0)
    }

    fn peek_at(&self, k: usize) -> &Tok {
        self.toks
            .get(self.pos + k)
            .or_else(|| self.toks.last())
            .map_or(&Tok::Eof, |t| &t.tok)
    }

    fn span(&self) -> Span {
        self.toks
            .get(self.pos)
            .or_else(|| self.toks.last())
            .map_or(Span::default(), |t| t.span)
    }

    fn prev_span(&self) -> Span {
        self.pos
            .checked_sub(1)
            .and_then(|i| self.toks.get(i))
            .map_or(Span::default(), |t| t.span)
    }

    fn bump(&mut self) -> Token {
        let t = self.toks.get(self.pos).cloned().unwrap_or(Token {
            tok: Tok::Eof,
            span: self.span(),
        });
        if self.pos < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    fn unexpected(&self, wanted: &str) -> QueryError {
        let tok = self.peek();
        let code = if *tok == Tok::Eof {
            ErrorCode::UnexpectedEnd
        } else {
            ErrorCode::UnexpectedToken
        };
        QueryError::new(
            code,
            self.span(),
            format!("expected {wanted}, found {}", tok.describe()),
        )
    }

    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if s == w)
    }

    fn is_word_at(&self, k: usize, w: &str) -> bool {
        matches!(self.peek_at(k), Tok::Ident(s) if s == w)
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if self.is_word(w) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_word(&mut self, w: &'static str) -> QResult<Span> {
        if self.is_word(w) {
            Ok(self.bump().span)
        } else {
            Err(self.unexpected(&format!("`{w}`")))
        }
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == t {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, t: &Tok) -> QResult<Span> {
        if self.peek() == t {
            Ok(self.bump().span)
        } else {
            Err(self.unexpected(t.describe()))
        }
    }

    fn expect_eof(&mut self) -> QResult<()> {
        if *self.peek() == Tok::Eof {
            Ok(())
        } else {
            Err(self.unexpected("end of query"))
        }
    }

    /// Enters `n` nesting levels, failing `E400` beyond [`MAX_PARSE_DEPTH`].
    fn enter(&mut self, n: u32) -> QResult<()> {
        self.depth += n;
        if self.depth > MAX_PARSE_DEPTH {
            return Err(QueryError::too_large("expression or universe nested deeper than 64 levels", self.span())
                .with_hint("split the expression with `let` bindings or remove redundant parentheses and operators"));
        }
        Ok(())
    }

    fn leave(&mut self, n: u32) {
        self.depth = self.depth.max(n) - n;
    }

    fn string(&mut self) -> QResult<(String, Span)> {
        match self.peek().clone() {
            Tok::Str(s) => {
                let sp = self.bump().span;
                Ok((s, sp))
            }
            _ => Err(self.unexpected("a string literal")),
        }
    }

    fn plain_ident(&mut self) -> QResult<(String, Span)> {
        match self.peek().clone() {
            Tok::Ident(s) if !is_keyword(&s) => {
                let sp = self.bump().span;
                Ok((s, sp))
            }
            _ => Err(self.unexpected("a name")),
        }
    }

    fn uint(&mut self) -> QResult<(u64, Span)> {
        match self.peek().clone() {
            Tok::Int(v) if v >= 0 => {
                let sp = self.bump().span;
                Ok((v.unsigned_abs(), sp))
            }
            Tok::Int(_) | Tok::Num(_) => Err(QueryError::new(
                ErrorCode::InvalidInteger,
                self.span(),
                "expected a non-negative integer",
            )),
            _ => Err(self.unexpected("an integer")),
        }
    }

    // -----------------------------------------------------------------------------------
    // Stages
    // -----------------------------------------------------------------------------------

    fn query(&mut self) -> QResult<QueryAst> {
        let mut q = QueryAst::default();
        let mut seen: BTreeSet<&'static str> = BTreeSet::new();
        let mut let_names: BTreeSet<String> = BTreeSet::new();
        loop {
            self.stage(&mut q, &mut seen, &mut let_names)?;
            if self.eat(&Tok::Pipe) {
                continue;
            }
            self.expect_eof()?;
            break;
        }
        Ok(q)
    }

    fn once(seen: &mut BTreeSet<&'static str>, name: &'static str, span: Span) -> QResult<()> {
        if seen.insert(name) {
            Ok(())
        } else {
            Err(QueryError::new(
                ErrorCode::DuplicateStage,
                span,
                format!("stage `{name}` may appear only once"),
            ))
        }
    }

    fn stage(
        &mut self,
        q: &mut QueryAst,
        seen: &mut BTreeSet<&'static str>,
        let_names: &mut BTreeSet<String>,
    ) -> QResult<()> {
        let Tok::Ident(word) = self.peek().clone() else {
            return Err(self.unexpected("a stage keyword"));
        };
        let kw_span = self.span();
        match word.as_str() {
            "universe" => {
                Self::once(seen, "universe", kw_span)?;
                self.pos += 1;
                q.universe = Some(self.uexpr()?);
            }
            "let" => {
                self.pos += 1;
                let (name, span) = self.plain_ident()?;
                self.expect(&Tok::Assign)?;
                let expr = self.expr()?;
                if !let_names.insert(name.clone()) {
                    return Err(QueryError::new(ErrorCode::DuplicateParameter, span, "`let` name bound twice"));
                }
                q.lets.push(LetBinding { name, expr, span });
            }
            "where" => {
                self.pos += 1;
                q.wheres.push(self.expr()?);
            }
            "select" => {
                self.pos += 1;
                loop {
                    q.select.push(self.item()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
            }
            "group" => {
                Self::once(seen, "group by", kw_span)?;
                self.pos += 1;
                self.expect_word("by")?;
                let mut keys = Vec::new();
                loop {
                    keys.push(self.item()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                q.group_by = Some(keys);
            }
            "dates" => {
                Self::once(seen, "dates", kw_span)?;
                self.pos += 1;
                q.dates = Some(self.dates_stage()?);
            }
            "as_of" => {
                Self::once(seen, "as_of", kw_span)?;
                self.pos += 1;
                q.as_of = Some(self.as_of_stage(kw_span)?);
            }
            "order" => {
                Self::once(seen, "order", kw_span)?;
                self.pos += 1;
                let expr = self.expr()?;
                let desc = if self.eat_word("desc") {
                    true
                } else {
                    self.eat_word("asc");
                    false
                };
                q.order = Some(OrderStage { expr, desc });
            }
            "limit" => {
                Self::once(seen, "limit", kw_span)?;
                self.pos += 1;
                let (n, nsp) = self.uint()?;
                if !(1..=MAX_LIMIT).contains(&n) {
                    return Err(QueryError::new(
                        ErrorCode::InvalidInteger,
                        nsp,
                        "`limit n` needs 1 <= n <= 20000",
                    ));
                }
                q.limit = Some(n);
            }
            "shape" => {
                Self::once(seen, "shape", kw_span)?;
                self.pos += 1;
                q.shape = if self.eat_word("long") {
                    Shape::Long
                } else if self.eat_word("wide") {
                    Shape::Wide
                } else {
                    return Err(self.unexpected("`long` or `wide`"));
                };
            }
            "options" => {
                Self::once(seen, "options", kw_span)?;
                self.pos += 1;
                loop {
                    self.option(q)?;
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
            }
            _ => {
                return Err(QueryError::new(ErrorCode::UnexpectedToken, kw_span, "expected a stage keyword")
                    .with_hint("stages: universe, let, where, select, group by, dates, as_of, order, limit, shape, options"))
            }
        }
        Ok(())
    }

    fn option(&mut self, q: &mut QueryAst) -> QResult<()> {
        let key_span = self.span();
        let Tok::Ident(key) = self.peek().clone() else {
            return Err(self.unexpected("an option name"));
        };
        let Some((_, legal)) = OPTION_VALUES.iter().find(|(k, _)| *k == key) else {
            return Err(QueryError::new(
                ErrorCode::InvalidOption,
                key_span,
                "unknown `options` key",
            )
            .with_hint("keys: nulls, sort, date_format, scale, addcols"));
        };
        self.pos += 1;
        self.expect(&Tok::Assign)?;
        let val_span = self.span();
        let value = match self.peek().clone() {
            Tok::Ident(v) => v,
            _ => {
                return Err(QueryError::new(
                    ErrorCode::InvalidOption,
                    val_span,
                    "option values are lower-case words",
                ))
            }
        };
        if !legal.contains(&value.as_str()) {
            return Err(QueryError::new(
                ErrorCode::InvalidOption,
                val_span,
                format!("invalid value for option `{key}`"),
            )
            .with_hint(format!("legal values: {}", legal.join(", "))));
        }
        self.pos += 1;
        if q.options.get(&key).is_some() {
            return Err(QueryError::new(
                ErrorCode::DuplicateParameter,
                key_span,
                format!("option `{key}` given twice"),
            ));
        }
        q.options.set(&key, value);
        Ok(())
    }

    fn dates_stage(&mut self) -> QResult<DatesStage> {
        let start = self.span();
        let lo = self.rbound()?;
        self.expect(&Tok::DotDot)?;
        let hi = self.rbound()?;
        let span = start.join(self.prev_span());
        let (RBound::Date(lo), RBound::Date(hi)) = (lo, hi) else {
            return Err(QueryError::new(
                ErrorCode::InvalidRange,
                span,
                "the `dates` stage accepts only date, timestamp or relative bounds",
            ));
        };
        let mut freq = Freq::D;
        let mut fill = Fill::None;
        if self.eat_word("freq") {
            let sp = self.span();
            freq = match self.peek().clone() {
                Tok::Enum(e) => Freq::parse(&e),
                Tok::Dur(..) => None,
                _ => None,
            }
            .ok_or_else(|| {
                QueryError::new(
                    ErrorCode::UnexpectedToken,
                    sp,
                    "expected a frequency `D W M Q Y`",
                )
            })?;
            self.pos += 1;
        }
        if self.eat_word("fill") {
            fill = self.fill()?.0;
        }
        Ok(DatesStage {
            lo,
            hi,
            freq,
            fill,
            span,
        })
    }

    fn fill(&mut self) -> QResult<(Fill, Span)> {
        let sp = self.span();
        if self.eat_word("none") {
            return Ok((Fill::None, sp));
        }
        if self.eat_word("prev") {
            if self.eat(&Tok::LParen) {
                let (n, nsp) = self.uint()?;
                self.expect(&Tok::RParen)?;
                let n = u32::try_from(n)
                    .ok()
                    .filter(|n| (1..=MAX_STEPS).contains(&u64::from(*n)))
                    .ok_or_else(|| {
                        QueryError::new(
                            ErrorCode::InvalidInteger,
                            nsp,
                            "`prev(n)` needs 1 <= n <= 7830",
                        )
                    })?;
                return Ok((Fill::Prev(n), sp.join(self.prev_span())));
            }
            return Ok((Fill::Prev(DEFAULT_PREV_STEPS), sp));
        }
        Err(self.unexpected("`none` or `prev`"))
    }

    fn as_of_stage(&mut self, kw_span: Span) -> QResult<AsOfStage> {
        let sp = self.span();
        let ts = match self.peek().clone() {
            Tok::Ts(ts) => {
                self.pos += 1;
                ts
            }
            Tok::Date(_) => return Err(QueryError::new(
                ErrorCode::InvalidTimestamp,
                sp,
                "`as_of` needs a full UTC instant",
            )
            .with_hint(
                "write e.g. `as_of 2024-12-31T21:00:00Z`; a date alone would hide the time of day",
            )),
            _ => return Err(self.unexpected("a timestamp")),
        };
        let mut st = AsOfStage {
            ts: ts_to_string(ts),
            pit: Pit::Rolling,
            adjust: None,
            currency: None,
            span: kw_span,
        };
        let mut seen: BTreeSet<&'static str> = BTreeSet::new();
        loop {
            let wsp = self.span();
            if self.eat_word("pit") {
                if !seen.insert("pit") {
                    return Err(QueryError::new(
                        ErrorCode::DuplicateParameter,
                        wsp,
                        "`pit` given twice",
                    ));
                }
                st.pit = if self.eat_word("rolling") {
                    Pit::Rolling
                } else if self.eat_word("fixed") {
                    Pit::Fixed
                } else {
                    return Err(self.unexpected("`rolling` or `fixed`"));
                };
            } else if self.eat_word("adjust") {
                if !seen.insert("adjust") {
                    return Err(QueryError::new(
                        ErrorCode::DuplicateParameter,
                        wsp,
                        "`adjust` given twice",
                    ));
                }
                st.adjust = Some(if self.eat_word("raw") {
                    Adjust::Raw
                } else if self.eat_word("split_adjusted") {
                    Adjust::SplitAdjusted
                } else if self.eat_word("total_return") {
                    Adjust::TotalReturn
                } else {
                    return Err(self.unexpected("`raw`, `split_adjusted` or `total_return`"));
                });
            } else if self.eat_word("currency") {
                if !seen.insert("currency") {
                    return Err(QueryError::new(
                        ErrorCode::DuplicateParameter,
                        wsp,
                        "`currency` given twice",
                    ));
                }
                st.currency = Some(self.string()?.0);
            } else {
                break;
            }
        }
        st.span = kw_span.join(self.prev_span());
        Ok(st)
    }

    fn item(&mut self) -> QResult<Item> {
        if let Tok::Ident(name) = self.peek().clone() {
            if !is_keyword(&name) && *self.peek_at(1) == Tok::Assign {
                self.pos += 2;
                let expr = self.expr()?;
                return Ok(Item {
                    alias: Some(name),
                    expr,
                });
            }
        }
        Ok(Item {
            alias: None,
            expr: self.expr()?,
        })
    }

    // -----------------------------------------------------------------------------------
    // Universe expressions
    // -----------------------------------------------------------------------------------

    fn uexpr(&mut self) -> QResult<UExpr> {
        let mut l = self.uterm()?;
        let mut chain = 0u32;
        loop {
            let op = match self.peek() {
                Tok::Plus => SetOp::Union,
                Tok::Amp => SetOp::Intersect,
                Tok::Minus => SetOp::Difference,
                _ => break,
            };
            self.pos += 1;
            // Each set operation deepens the (left-deep) universe tree.
            self.enter(1)?;
            chain += 1;
            let r = self.uterm()?;
            let span = l.span.join(r.span);
            l = UExpr {
                kind: UKind::Set {
                    op,
                    l: Box::new(l),
                    r: Box::new(r),
                },
                span,
            };
        }
        self.leave(chain);
        Ok(l)
    }

    fn uterm(&mut self) -> QResult<UExpr> {
        let start = self.span();
        if self.eat(&Tok::LParen) {
            self.enter(1)?;
            let u = self.uexpr()?;
            self.expect(&Tok::RParen)?;
            self.leave(1);
            return Ok(u);
        }
        // Constructor arguments are one level deeper (`screen(screen(...))`).
        self.enter(1)?;
        let r = self.uterm_call(start);
        self.leave(1);
        r
    }

    fn uterm_call(&mut self, start: Span) -> QResult<UExpr> {
        let Tok::Ident(word) = self.peek().clone() else {
            return Err(self.unexpected("a universe constructor"));
        };
        self.pos += 1;
        self.expect(&Tok::LParen)?;
        let kind = match word.as_str() {
            "ids" => {
                let mut ids = vec![self.string()?.0];
                while self.eat(&Tok::Comma) {
                    ids.push(self.string()?.0);
                }
                UKind::Ids { ids }
            }
            "members" => UKind::Members { index: self.string()?.0 },
            "watchlist" => UKind::Watchlist { name: self.string()?.0 },
            "saved" => UKind::Saved { name: self.string()?.0 },
            "screen" => {
                let base = self.uexpr()?;
                self.expect(&Tok::Comma)?;
                let pred = self.expr()?;
                UKind::Screen {
                    base: Box::new(base),
                    pred,
                }
            }
            "holdings" => {
                let holder = self.string()?.0;
                let mut at = None;
                if self.eat(&Tok::Comma) {
                    self.expect_word("at")?;
                    self.expect(&Tok::Assign)?;
                    let bsp = self.span();
                    at = Some(match self.rbound()? {
                        RBound::Date(b) => b,
                        _ => {
                            return Err(QueryError::new(
                                ErrorCode::InvalidRange,
                                bsp.join(self.prev_span()),
                                "`at` takes a date, timestamp or relative bound",
                            ))
                        }
                    });
                }
                UKind::Holdings { holder, at }
            }
            "portfolio" => {
                let name = self.string()?.0;
                UKind::Holdings {
                    holder: format!("PORT:{name}"),
                    at: None,
                }
            }
            "peers" => {
                let anchor = self.string()?.0;
                let mut scheme = "sector".to_owned();
                if self.eat(&Tok::Comma) {
                    self.expect_word("scheme")?;
                    self.expect(&Tok::Assign)?;
                    scheme = self.string()?.0;
                }
                UKind::Peers { anchor, scheme }
            }
            "all" => {
                let mut kwargs: Vec<UKwarg> = Vec::new();
                loop {
                    let ksp = self.span();
                    let key = match self.peek().clone() {
                        Tok::Ident(k) if ALL_KWARGS.contains(&k.as_str()) => k,
                        _ => {
                            return Err(QueryError::new(ErrorCode::UnknownParameter, ksp, "unknown `all(...)` argument")
                                .with_hint("arguments: asset_class, country, mic, currency, sector"))
                        }
                    };
                    self.pos += 1;
                    self.expect(&Tok::Assign)?;
                    let values = if self.eat(&Tok::LParen) {
                        let mut v = vec![self.string()?.0];
                        while self.eat(&Tok::Comma) {
                            v.push(self.string()?.0);
                        }
                        self.expect(&Tok::RParen)?;
                        v
                    } else {
                        vec![self.string()?.0]
                    };
                    if kwargs.iter().any(|k| k.key == key) {
                        return Err(QueryError::new(ErrorCode::DuplicateParameter, ksp, "`all(...)` argument given twice"));
                    }
                    kwargs.push(UKwarg { key, values });
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                kwargs.sort_by_key(|k| ALL_KWARGS.iter().position(|x| *x == k.key));
                UKind::All { kwargs }
            }
            "listing" => {
                let base = self.uexpr()?;
                self.expect(&Tok::Comma)?;
                self.expect_word("mic")?;
                self.expect(&Tok::Assign)?;
                let mic = self.string()?.0;
                UKind::Listing {
                    base: Box::new(base),
                    mic,
                }
            }
            "primary" => UKind::Primary {
                base: Box::new(self.uexpr()?),
            },
            _ => {
                return Err(QueryError::new(ErrorCode::UnknownFunction, start, "unknown universe constructor").with_hint(
                    "constructors: ids, members, watchlist, saved, screen, holdings, portfolio, peers, all, listing, primary",
                ))
            }
        };
        self.expect(&Tok::RParen)?;
        Ok(UExpr {
            kind,
            span: start.join(self.prev_span()),
        })
    }

    // -----------------------------------------------------------------------------------
    // Expressions
    // -----------------------------------------------------------------------------------

    /// `expr := orexpr`. Operator chains are parsed with loops, and every nesting level
    /// (parenthesis, prefix operator, chain link, call argument, universe term) is counted by
    /// [`Parser::enter`] before the parser descends further.
    fn expr(&mut self) -> QResult<Expr> {
        self.or_expr()
    }

    fn or_expr(&mut self) -> QResult<Expr> {
        let mut l = self.and_expr()?;
        let mut chain = 0u32;
        while self.eat_word("or") {
            self.enter(1)?;
            chain += 1;
            let r = self.and_expr()?;
            l = bin(BinOp::Or, l, r);
        }
        self.leave(chain);
        Ok(l)
    }

    fn and_expr(&mut self) -> QResult<Expr> {
        let mut l = self.not_expr()?;
        let mut chain = 0u32;
        while self.eat_word("and") {
            self.enter(1)?;
            chain += 1;
            let r = self.not_expr()?;
            l = bin(BinOp::And, l, r);
        }
        self.leave(chain);
        Ok(l)
    }

    /// `notexpr := "not" notexpr | cmpexpr`, parsed iteratively.
    fn not_expr(&mut self) -> QResult<Expr> {
        let mut spans: Vec<Span> = Vec::new();
        while self.pending.is_none()
            && self.is_word("not")
            && !(self.is_word_at(1, "in") || self.is_word_at(1, "between"))
        {
            spans.push(self.span());
            self.pos += 1;
            self.enter(1)?;
        }
        let mut e = self.cmp_expr()?;
        let n = u32::try_from(spans.len()).unwrap_or(MAX_PARSE_DEPTH);
        while let Some(sp) = spans.pop() {
            let span = sp.join(e.span);
            e = Expr::new(ExprKind::Not { e: Box::new(e) }, span);
        }
        self.leave(n);
        Ok(e)
    }

    fn cmp_expr(&mut self) -> QResult<Expr> {
        let l = self.add_expr()?;
        let op = match self.peek() {
            Tok::EqEq => Some(BinOp::Eq),
            Tok::NotEq => Some(BinOp::Ne),
            Tok::Lt => Some(BinOp::Lt),
            Tok::Le => Some(BinOp::Le),
            Tok::Gt => Some(BinOp::Gt),
            Tok::Ge => Some(BinOp::Ge),
            _ => None,
        };
        if let Some(op) = op {
            self.pos += 1;
            self.enter(1)?;
            let r = self.add_expr()?;
            self.leave(1);
            return Ok(bin(op, l, r));
        }
        let neg =
            if self.is_word("not") && (self.is_word_at(1, "in") || self.is_word_at(1, "between")) {
                self.pos += 1;
                true
            } else {
                false
            };
        if self.eat_word("in") {
            self.expect(&Tok::LParen)?;
            let mut list = vec![self.literal()?];
            while self.eat(&Tok::Comma) {
                list.push(self.literal()?);
                if list.len() > MAX_IN_LIST {
                    return Err(QueryError::too_large(
                        "more than 1,000 literals in an `in` list",
                        self.prev_span(),
                    ));
                }
            }
            self.expect(&Tok::RParen)?;
            let span = l.span.join(self.prev_span());
            return Ok(Expr::new(
                ExprKind::In {
                    e: Box::new(l),
                    list,
                    neg,
                },
                span,
            ));
        }
        if self.eat_word("between") {
            self.enter(1)?;
            let lo = self.add_expr()?;
            self.expect_word("and")?;
            let hi = self.add_expr()?;
            self.leave(1);
            let span = l.span.join(hi.span);
            return Ok(Expr::new(
                ExprKind::Between {
                    e: Box::new(l),
                    lo: Box::new(lo),
                    hi: Box::new(hi),
                    neg,
                },
                span,
            ));
        }
        if neg {
            return Err(self.unexpected("`in` or `between`"));
        }
        Ok(l)
    }

    fn add_expr(&mut self) -> QResult<Expr> {
        let mut l = self.mul_expr()?;
        let mut chain = 0u32;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => break,
            };
            self.pos += 1;
            self.enter(1)?;
            chain += 1;
            let r = self.mul_expr()?;
            l = bin(op, l, r);
        }
        self.leave(chain);
        Ok(l)
    }

    fn mul_expr(&mut self) -> QResult<Expr> {
        let mut l = self.pow_expr()?;
        let mut chain = 0u32;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                _ => break,
            };
            self.pos += 1;
            self.enter(1)?;
            chain += 1;
            let r = self.pow_expr()?;
            l = bin(op, l, r);
        }
        self.leave(chain);
        Ok(l)
    }

    /// `powexpr := unary ["^" powexpr]` (right-associative), parsed as a loop and folded
    /// from the right.
    fn pow_expr(&mut self) -> QResult<Expr> {
        let mut operands = vec![self.unary()?];
        let mut chain = 0u32;
        while self.eat(&Tok::Caret) {
            self.enter(1)?;
            chain += 1;
            operands.push(self.unary()?);
        }
        let mut acc = match operands.pop() {
            Some(e) => e,
            None => return Err(self.unexpected("an expression")),
        };
        while let Some(l) = operands.pop() {
            acc = bin(BinOp::Pow, l, acc);
        }
        self.leave(chain);
        Ok(acc)
    }

    /// `unary := "-" unary | postfix`, parsed iteratively; negative numeric literals fold.
    fn unary(&mut self) -> QResult<Expr> {
        let mut spans: Vec<Span> = Vec::new();
        while self.pending.is_none() && *self.peek() == Tok::Minus {
            spans.push(self.span());
            self.pos += 1;
            self.enter(1)?;
        }
        let mut e = self.postfix()?;
        let n = u32::try_from(spans.len()).unwrap_or(MAX_PARSE_DEPTH);
        while let Some(sp) = spans.pop() {
            let span = sp.join(e.span);
            e = match e.kind {
                ExprKind::Int { v } if v > i64::MIN => Expr::new(ExprKind::Int { v: -v }, span),
                ExprKind::Num { v } => Expr::new(ExprKind::Num { v: -v }, span),
                kind => Expr::new(
                    ExprKind::Neg {
                        e: Box::new(Expr { kind, span: e.span }),
                    },
                    span,
                ),
            };
        }
        self.leave(n);
        Ok(e)
    }

    fn postfix(&mut self) -> QResult<Expr> {
        let e = self.primary()?;
        if *self.peek() == Tok::Dot {
            if let Tok::Ident(w) = self.peek_at(1).clone() {
                if let Some(meta) = MetaKind::parse(&w) {
                    self.pos += 2;
                    let span = e.span.join(self.prev_span());
                    return Ok(Expr::new(
                        ExprKind::Meta {
                            base: Box::new(e),
                            meta,
                        },
                        span,
                    ));
                }
            }
            return Err(QueryError::new(
                ErrorCode::UnexpectedToken,
                self.span(),
                "only a metadata accessor (`date`, `known_at`, `period_end`, `vintage_id`, `currency`) may follow `.` here",
            ));
        }
        Ok(e)
    }

    fn literal(&mut self) -> QResult<Expr> {
        let sp = self.span();
        let neg = self.eat(&Tok::Minus);
        let t = self.bump();
        let span = sp.join(t.span);
        let kind = match (t.tok, neg) {
            (Tok::Int(v), false) => ExprKind::Int { v },
            (Tok::Int(v), true) => ExprKind::Int { v: -v },
            (Tok::Num(v), false) => ExprKind::Num { v },
            (Tok::Num(v), true) => ExprKind::Num { v: -v },
            (Tok::Str(v), false) => ExprKind::Str { v },
            (Tok::Date(d), false) => ExprKind::Date { v: d.to_string() },
            (Tok::Ts(ts), false) => ExprKind::Ts {
                v: ts_to_string(ts),
            },
            (Tok::Fiscal(year, quarter), false) => ExprKind::Fiscal { year, quarter },
            (Tok::Dur(n, unit), false) => ExprKind::Dur { n, unit },
            (Tok::Ident(w), false) if w == "true" => ExprKind::Bool { v: true },
            (Tok::Ident(w), false) if w == "false" => ExprKind::Bool { v: false },
            (Tok::Ident(w), false) if w == "null" => ExprKind::Null,
            _ => {
                return Err(
                    QueryError::new(ErrorCode::UnexpectedToken, span, "expected a literal")
                        .with_hint("`in (...)` lists take literals only"),
                )
            }
        };
        Ok(Expr::new(kind, span))
    }

    fn primary(&mut self) -> QResult<Expr> {
        if let Some(e) = self.pending.take() {
            return Ok(e);
        }
        let sp = self.span();
        match self.peek().clone() {
            Tok::Int(_)
            | Tok::Num(_)
            | Tok::Str(_)
            | Tok::Date(_)
            | Tok::Ts(_)
            | Tok::Fiscal(..)
            | Tok::Dur(..) => self.literal(),
            Tok::Enum(v) => {
                self.pos += 1;
                Ok(Expr::new(ExprKind::Enum { v }, sp))
            }
            Tok::LParen => {
                self.pos += 1;
                self.enter(1)?;
                let e = self.expr()?;
                self.expect(&Tok::RParen)?;
                self.leave(1);
                Ok(Expr::new(e.kind, sp.join(self.prev_span())))
            }
            Tok::Ident(w) => {
                let next = self.peek_at(1).clone();
                match w.as_str() {
                    "true" | "false" | "null" => return self.literal(),
                    "all" if next != Tok::Dot && next != Tok::LParen => {
                        self.pos += 1;
                        return Ok(Expr::new(ExprKind::AllWindow, sp));
                    }
                    _ => {}
                }
                if is_keyword(&w) && next != Tok::Dot && next != Tok::LParen {
                    return Err(QueryError::new(
                        ErrorCode::UnexpectedToken,
                        sp,
                        format!("keyword `{w}` cannot be used as a value here"),
                    ));
                }
                self.qualname_or_call()
            }
            _ => Err(self.unexpected("an expression")),
        }
    }

    fn qualname_or_call(&mut self) -> QResult<Expr> {
        let start = self.span();
        let mut segs: Vec<String> = Vec::new();
        loop {
            match self.peek().clone() {
                Tok::Ident(s) => {
                    self.pos += 1;
                    segs.push(s);
                }
                _ => return Err(self.unexpected("a name segment")),
            }
            // Continue only if `.IDENT` follows and the next segment is not a trailing META
            // accessor of a complete field/function name.
            if *self.peek() == Tok::Dot {
                if let Tok::Ident(next) = self.peek_at(1).clone() {
                    let joined = segs.join(".");
                    let candidate = format!("{joined}.{next}");
                    let is_meta = MetaKind::parse(&next).is_some();
                    let prefix_known = catalog::field(&joined).is_some();
                    let candidate_known = catalog::field(&candidate).is_some()
                        || catalog::function(&candidate).is_some()
                        || catalog::field_prefix_exists(&candidate);
                    if is_meta && prefix_known && !candidate_known {
                        break;
                    }
                    self.pos += 1;
                    continue;
                }
            }
            break;
        }
        let name = segs.join(".");
        let name_span = start.join(self.prev_span());
        if *self.peek() == Tok::LParen {
            self.pos += 1;
            self.enter(1)?;
            let mut args = Vec::new();
            if *self.peek() != Tok::RParen {
                loop {
                    args.push(self.arg()?);
                    if args.len() > MAX_CALL_ARGS {
                        return Err(QueryError::too_large(
                            "more than 16 arguments in one call",
                            self.prev_span(),
                        ));
                    }
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
            }
            self.expect(&Tok::RParen)?;
            self.leave(1);
            let span = start.join(self.prev_span());
            return canonical_call(name, args, name_span, span);
        }
        // A bare name ending in META after a field id is an accessor (`px.close.known_at`).
        if let Some((prefix, last)) = name.rsplit_once('.') {
            if let Some(meta) = MetaKind::parse(last) {
                if catalog::field(&name).is_none() && catalog::function(&name).is_none() {
                    let base = Expr::new(
                        ExprKind::Name {
                            v: prefix.to_owned(),
                        },
                        name_span,
                    );
                    return Ok(Expr::new(
                        ExprKind::Meta {
                            base: Box::new(base),
                            meta,
                        },
                        name_span,
                    ));
                }
            }
        }
        Ok(Expr::new(ExprKind::Name { v: name }, name_span))
    }

    fn arg(&mut self) -> QResult<Arg> {
        if let Tok::Ident(name) = self.peek().clone() {
            if *self.peek_at(1) == Tok::Assign {
                let span = self.span();
                self.pos += 2;
                let v = self.pvalue()?;
                return Ok(Arg::Named { name, v, span });
            }
        }
        Ok(Arg::Pos { e: self.expr()? })
    }

    fn pvalue(&mut self) -> QResult<PValue> {
        let save = self.pos;
        let sp = self.span();
        // 1. ranges and single date bounds.
        if let Ok(lo) = self.rbound() {
            if self.eat(&Tok::DotDot) {
                let hi = self.rbound()?;
                return Ok(PValue::Range {
                    lo,
                    hi,
                    span: sp.join(self.prev_span()),
                });
            }
            if let RBound::Date(b) = lo {
                let is_dur = matches!(b, DBound::Rel { .. });
                let ends = matches!(self.peek(), Tok::Comma | Tok::RParen);
                // `w = 20B` stays an expression (a window); signed / date bounds are bounds.
                if ends
                    && (!is_dur
                        || matches!(
                            self.toks.get(save).map(|t| &t.tok),
                            Some(Tok::Plus | Tok::Minus)
                        ))
                {
                    return Ok(PValue::Bound {
                        b,
                        span: sp.join(self.prev_span()),
                    });
                }
            }
        }
        self.pos = save;
        // 2. fill values.
        if self.is_word("none") || self.is_word("prev") {
            let (f, span) = self.fill()?;
            return Ok(PValue::Fill { f, span });
        }
        // 3. tuples (only meaningful for `by =`). The parenthesised prefix is parsed exactly
        //    once: a comma makes it a tuple; otherwise it becomes the first primary of the
        //    expression that follows (`(a + b) * c`). No backtracking, so nested parentheses
        //    stay linear.
        if *self.peek() == Tok::LParen {
            self.pos += 1;
            self.enter(1)?;
            let first = self.expr()?;
            if self.eat(&Tok::Comma) {
                let mut items = vec![first];
                loop {
                    items.push(self.expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RParen)?;
                self.leave(1);
                return Ok(PValue::Expr {
                    e: Expr::new(ExprKind::Tuple { items }, sp.join(self.prev_span())),
                });
            }
            self.expect(&Tok::RParen)?;
            self.leave(1);
            self.pending = Some(Expr::new(first.kind, sp.join(self.prev_span())));
        }
        Ok(PValue::Expr { e: self.expr()? })
    }

    /// `DATE | TIMESTAMP | [+-] DURATION | FISCAL | SINT`.
    fn rbound(&mut self) -> QResult<RBound> {
        let sign: i64 = if self.eat(&Tok::Minus) {
            -1
        } else if self.eat(&Tok::Plus) {
            1
        } else {
            0
        };
        let sp = self.span();
        let b = match (self.peek().clone(), sign) {
            (Tok::Date(d), 0) => RBound::Date(DBound::Date(d.to_string())),
            (Tok::Ts(ts), 0) => RBound::Date(DBound::Ts(ts_to_string(ts))),
            (Tok::Fiscal(year, quarter), 0) => RBound::Fiscal { year, quarter },
            (Tok::Dur(n, unit), s) => RBound::Date(DBound::Rel {
                n: if s < 0 { -i64::from(n) } else { i64::from(n) },
                unit,
            }),
            (Tok::Int(v), s) => RBound::Int(if s < 0 { -v } else { v }),
            _ => {
                return Err(QueryError::new(
                    ErrorCode::InvalidRange,
                    sp,
                    "expected a range bound",
                ))
            }
        };
        self.pos += 1;
        Ok(b)
    }
}

fn bin(op: BinOp, l: Expr, r: Expr) -> Expr {
    let span = l.span.join(r.span);
    Expr::new(
        ExprKind::Bin {
            op,
            l: Box::new(l),
            r: Box::new(r),
        },
        span,
    )
}

/// Normalised UTC RFC 3339 text (`...Z`, fractional seconds only when non-zero).
#[must_use]
pub fn ts_to_string(ts: Timestamp) -> String {
    ts.to_string()
}

fn ambiguous(name: &str, span: Span) -> QueryError {
    let hint = if name == "wavg" {
        "write `xs.wavg(x, w)` for a cross-sectional weighted mean, or `ts.sum(x * w, <window>) / ts.sum(w, <window>)` along time".to_owned()
    } else {
        format!("write `ts.{name}(x, <window>)` to reduce along time or `xs.{name}(x)` to reduce across the universe")
    };
    QueryError::new(
        ErrorCode::AmbiguousReductionAxis,
        span,
        format!("`{name}` does not say which axis it reduces"),
    )
    .with_hint(hint)
}

/// Applies call-level canonicalisation (aliases, `rolling`, `NTM`, `calendarize`).
fn canonical_call(name: String, mut args: Vec<Arg>, name_span: Span, span: Span) -> QResult<Expr> {
    if AMBIGUOUS_AGGREGATES.contains(&name.as_str()) {
        return Err(ambiguous(&name, name_span));
    }
    // `rolling(x, w, R [, min_obs])` -> `ts.R(x, w [, min_obs])`.
    if name == "rolling" {
        let pos_count = args.iter().filter(|a| matches!(a, Arg::Pos { .. })).count();
        if pos_count < 3 {
            return Err(QueryError::new(
                ErrorCode::ArityMismatch,
                span,
                "`rolling(x, w, R [, min_obs])` needs x, w and R",
            ));
        }
        let mut reducer: Option<(String, Span)> = None;
        let mut rest = Vec::new();
        let mut idx = 0;
        for a in args {
            match a {
                Arg::Pos { e } if idx == 2 => {
                    idx += 1;
                    let ExprKind::Name { v } = &e.kind else {
                        return Err(QueryError::new(
                            ErrorCode::ParameterTypeMismatch,
                            e.span,
                            "`R` must be a reducer name",
                        ));
                    };
                    reducer = Some((v.clone(), e.span));
                }
                Arg::Pos { e } => {
                    idx += 1;
                    rest.push(Arg::Pos { e });
                }
                named => rest.push(named),
            }
        }
        let Some((r, rsp)) = reducer else {
            return Err(QueryError::new(
                ErrorCode::ArityMismatch,
                span,
                "missing reducer",
            ));
        };
        if !catalog::ROLLING_REDUCERS.contains(&r.as_str()) {
            return Err(QueryError::new(
                ErrorCode::ParameterTypeMismatch,
                rsp,
                "unknown `rolling` reducer",
            )
            .with_hint(format!(
                "reducers: {}",
                catalog::ROLLING_REDUCERS.join(", ")
            )));
        }
        return Ok(Expr::new(
            ExprKind::Call {
                name: format!("ts.{r}"),
                args: rest,
            },
            span,
        ));
    }
    // `rolling_mean(x, n)` etc. -> `ts.avg(x, nB)`.
    if let Some(target) = catalog::rolling_alias(&name) {
        if let Some(Arg::Pos { e }) = args.get_mut(1) {
            if let ExprKind::Int { v } = e.kind {
                let n = u32::try_from(v).ok().filter(|n| *n > 0).ok_or_else(|| {
                    QueryError::new(
                        ErrorCode::InvalidDuration,
                        e.span,
                        "window length must be a positive integer",
                    )
                })?;
                e.kind = ExprKind::Dur { n, unit: DUnit::B };
            } else if !matches!(e.kind, ExprKind::Dur { .. }) {
                return Err(QueryError::new(
                    ErrorCode::ParameterTypeMismatch,
                    e.span,
                    "window length must be an integer",
                ));
            }
        }
        return Ok(Expr::new(
            ExprKind::Call {
                name: target.to_owned(),
                args,
            },
            span,
        ));
    }
    let name = match catalog::function(&name).and_then(|f| f.alias_of) {
        Some(target) => target.to_owned(),
        None => name,
    };
    // Field-call canonicalisation.
    if catalog::field(&name).is_some() {
        let mut out = Vec::with_capacity(args.len());
        for a in args {
            match a {
                Arg::Named {
                    name: pn,
                    v: PValue::Expr { e },
                    span: psp,
                } if pn == "period" => {
                    let e = match e.kind {
                        ExprKind::Enum { v } if v == "NTM" => Expr::new(
                            ExprKind::Enum {
                                v: "BF1".to_owned(),
                            },
                            e.span,
                        ),
                        kind => Expr { kind, span: e.span },
                    };
                    out.push(Arg::Named {
                        name: pn,
                        v: PValue::Expr { e },
                        span: psp,
                    });
                }
                Arg::Named {
                    name: pn,
                    v: PValue::Expr { e },
                    span: psp,
                } if pn == "calendarize" => match e.kind {
                    ExprKind::Bool { v: true } => out.push(Arg::Named {
                        name: "year_end".to_owned(),
                        v: PValue::Expr {
                            e: Expr::new(
                                ExprKind::Str {
                                    v: "12-31".to_owned(),
                                },
                                e.span,
                            ),
                        },
                        span: psp,
                    }),
                    ExprKind::Bool { v: false } => {}
                    _ => {
                        return Err(QueryError::new(
                            ErrorCode::ParameterTypeMismatch,
                            e.span,
                            "`calendarize` takes true or false",
                        ))
                    }
                },
                other => out.push(other),
            }
        }
        args = out;
    }
    Ok(Expr::new(ExprKind::Call { name, args }, span))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn parses_basic_query() {
        let q = parse("universe ids(\"FIGI:BBG000B9XRY4\") | select c = px.close | as_of 2024-12-31T21:00:00Z adjust raw").unwrap();
        assert_eq!(q.select.len(), 1);
        assert_eq!(q.as_of.unwrap().adjust, Some(Adjust::Raw));
    }

    #[test]
    fn meta_accessor_split() {
        let e = parse_expr("px.close.known_at").unwrap();
        assert!(matches!(
            e.kind,
            ExprKind::Meta {
                meta: MetaKind::KnownAt,
                ..
            }
        ));
        let e = parse_expr("ref.currency").unwrap();
        assert!(matches!(e.kind, ExprKind::Name { .. }));
        let e = parse_expr("ref.currency.known_at").unwrap();
        assert!(matches!(e.kind, ExprKind::Meta { .. }));
    }

    #[test]
    fn ambiguous_bare_aggregate() {
        assert!(
            parse_expr("median").is_ok(),
            "bare words are resolved by the type checker"
        );
        let err = parse_expr("avg(px.close)").unwrap_err();
        assert_eq!(err.code, ErrorCode::AmbiguousReductionAxis);
        assert!(err.hint.unwrap().contains("ts.avg"));
    }
}
