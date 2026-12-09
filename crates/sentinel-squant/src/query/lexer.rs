//! Hand-written SQQ lexer (SPEC-0015 §4.6.1 lexing rules).
//!
//! Longest match; durations are upper-case (`5M` = five months) and magnitudes lower-case
//! (`5m` = 5,000,000); `today`/`now` fail `E321` and `nan` fails `E122`.

use jiff::civil::Date;
use jiff::Timestamp;

use super::error::{ErrorCode, QResult, QueryError, Span};

/// Maximum SQQ text size (§4.6.1).
pub const MAX_QUERY_BYTES: usize = 16 * 1024;
/// Maximum string literal size in bytes (§4.6.12).
pub const MAX_STRING_BYTES: usize = 256;

/// Duration unit (`B` weekdays, `D` days, `W` weeks, `M` months, `Q` quarters, `Y` years).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum DUnit {
    /// Weekdays.
    B,
    /// Calendar days.
    D,
    /// Weeks.
    W,
    /// Months.
    M,
    /// Quarters.
    Q,
    /// Years.
    Y,
}

impl DUnit {
    fn from_byte(b: u8) -> Option<Self> {
        Some(match b {
            b'B' => Self::B,
            b'D' => Self::D,
            b'W' => Self::W,
            b'M' => Self::M,
            b'Q' => Self::Q,
            b'Y' => Self::Y,
            _ => return None,
        })
    }

    /// Single-letter spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::B => "B",
            Self::D => "D",
            Self::W => "W",
            Self::M => "M",
            Self::Q => "Q",
            Self::Y => "Y",
        }
    }
}

/// Token kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// `[a-z_][a-z0-9_]*` (keywords included; the parser decides by context).
    Ident(String),
    /// `[A-Z][A-Z0-9_]*` that is not a duration or fiscal literal.
    Enum(String),
    /// Plain integer (no fraction, exponent or magnitude).
    Int(i64),
    /// Number with fraction, exponent or magnitude (folded to F64).
    Num(f64),
    /// `DIGITS DUNIT`.
    Dur(u32, DUnit),
    /// `YYYYQn` (quarter `Some`) or `FYYYYY` (quarter `None`).
    Fiscal(i32, Option<u8>),
    /// `YYYY-MM-DD`.
    Date(Date),
    /// RFC 3339 instant, normalised to UTC.
    Ts(Timestamp),
    /// Unescaped string literal body.
    Str(String),
    /// Punctuation / operators.
    Pipe,
    Comma,
    LParen,
    RParen,
    Assign,
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Amp,
    Dot,
    DotDot,
    /// End of input.
    Eof,
}

impl Tok {
    /// Short description for error messages (never the literal value).
    #[must_use]
    pub fn describe(&self) -> &'static str {
        match self {
            Tok::Ident(_) => "a name",
            Tok::Enum(_) => "an upper-case enum value",
            Tok::Int(_) => "an integer",
            Tok::Num(_) => "a number",
            Tok::Dur(..) => "a duration",
            Tok::Fiscal(..) => "a fiscal period",
            Tok::Date(_) => "a date",
            Tok::Ts(_) => "a timestamp",
            Tok::Str(_) => "a string",
            Tok::Pipe => "`|`",
            Tok::Comma => "`,`",
            Tok::LParen => "`(`",
            Tok::RParen => "`)`",
            Tok::Assign => "`=`",
            Tok::EqEq => "`==`",
            Tok::NotEq => "`!=`",
            Tok::Lt => "`<`",
            Tok::Le => "`<=`",
            Tok::Gt => "`>`",
            Tok::Ge => "`>=`",
            Tok::Plus => "`+`",
            Tok::Minus => "`-`",
            Tok::Star => "`*`",
            Tok::Slash => "`/`",
            Tok::Caret => "`^`",
            Tok::Amp => "`&`",
            Tok::Dot => "`.`",
            Tok::DotDot => "`..`",
            Tok::Eof => "end of query",
        }
    }
}

/// A token with its byte span.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// Kind and payload.
    pub tok: Tok,
    /// Byte span in the source.
    pub span: Span,
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Tokenises SQQ text. The final token is always [`Tok::Eof`].
pub fn lex(src: &str) -> QResult<Vec<Token>> {
    if src.len() > MAX_QUERY_BYTES {
        return Err(QueryError::new(
            ErrorCode::QueryTextTooLong,
            Span::new(MAX_QUERY_BYTES, src.len()),
            "SQQ text is larger than 16 KiB",
        ));
    }
    lex_unbounded(src)
}

/// [`lex`] without the 16 KiB text cap: only for re-parsing the canonical print of an AST
/// that arrived as JSON (already bounded by the 256 KiB JSON cap and [`super::validate`]).
pub(crate) fn lex_unbounded(src: &str) -> QResult<Vec<Token>> {
    let mut lx = Lexer {
        src,
        b: src.as_bytes(),
        i: 0,
        out: Vec::new(),
    };
    lx.run()?;
    Ok(lx.out)
}

struct Lexer<'a> {
    src: &'a str,
    b: &'a [u8],
    i: usize,
    out: Vec<Token>,
}

impl Lexer<'_> {
    fn peek(&self, k: usize) -> Option<u8> {
        self.b.get(self.i + k).copied()
    }

    fn push(&mut self, tok: Tok, start: usize) {
        self.out.push(Token {
            tok,
            span: Span::new(start, self.i),
        });
    }

    fn err(&self, code: ErrorCode, start: usize, end: usize, msg: &str) -> QueryError {
        QueryError::new(code, Span::new(start, end), msg)
    }

    fn run(&mut self) -> QResult<()> {
        while let Some(c) = self.peek(0) {
            let start = self.i;
            match c {
                b' ' | b'\t' | b'\r' | b'\n' => self.i += 1,
                b'|' => self.single(Tok::Pipe),
                b',' => self.single(Tok::Comma),
                b'(' => self.single(Tok::LParen),
                b')' => self.single(Tok::RParen),
                b'+' => self.single(Tok::Plus),
                b'-' => self.single(Tok::Minus),
                b'*' => self.single(Tok::Star),
                b'/' => self.single(Tok::Slash),
                b'^' => self.single(Tok::Caret),
                b'&' => self.single(Tok::Amp),
                b'.' => {
                    if self.peek(1) == Some(b'.') {
                        self.i += 2;
                        self.push(Tok::DotDot, start);
                    } else {
                        self.single(Tok::Dot);
                    }
                }
                b'=' => {
                    if self.peek(1) == Some(b'=') {
                        self.i += 2;
                        self.push(Tok::EqEq, start);
                    } else {
                        self.single(Tok::Assign);
                    }
                }
                b'!' => {
                    if self.peek(1) == Some(b'=') {
                        self.i += 2;
                        self.push(Tok::NotEq, start);
                    } else {
                        return Err(self.err(
                            ErrorCode::InvalidCharacter,
                            start,
                            start + 1,
                            "`!` must be followed by `=`; use `not` for negation",
                        ));
                    }
                }
                b'<' => self.cmp(Tok::Lt, Tok::Le),
                b'>' => self.cmp(Tok::Gt, Tok::Ge),
                b'"' => self.string()?,
                b'0'..=b'9' => self.number()?,
                b'a'..=b'z' | b'_' => self.ident()?,
                b'A'..=b'Z' => self.upper()?,
                _ => {
                    let ch_len = self.src[start..].chars().next().map_or(1, char::len_utf8);
                    return Err(self.err(
                        ErrorCode::InvalidCharacter,
                        start,
                        start + ch_len,
                        "character that starts no SQQ token",
                    ));
                }
            }
        }
        let end = self.i;
        self.out.push(Token {
            tok: Tok::Eof,
            span: Span::new(end, end),
        });
        Ok(())
    }

    fn single(&mut self, tok: Tok) {
        let start = self.i;
        self.i += 1;
        self.push(tok, start);
    }

    fn cmp(&mut self, lone: Tok, with_eq: Tok) {
        let start = self.i;
        if self.peek(1) == Some(b'=') {
            self.i += 2;
            self.push(with_eq, start);
        } else {
            self.i += 1;
            self.push(lone, start);
        }
    }

    fn string(&mut self) -> QResult<()> {
        let start = self.i;
        self.i += 1;
        let mut body = String::new();
        loop {
            let Some(c) = self.peek(0) else {
                return Err(self.err(
                    ErrorCode::UnterminatedString,
                    start,
                    self.i,
                    "string literal is missing its closing quote",
                ));
            };
            match c {
                b'"' => {
                    self.i += 1;
                    break;
                }
                b'\\' => match self.peek(1) {
                    Some(b'"') => {
                        body.push('"');
                        self.i += 2;
                    }
                    Some(b'\\') => {
                        body.push('\\');
                        self.i += 2;
                    }
                    _ => {
                        return Err(self.err(
                            ErrorCode::UnterminatedString,
                            self.i,
                            self.i + 1,
                            "only `\\\"` and `\\\\` escapes are allowed in strings",
                        ))
                    }
                },
                _ => {
                    let ch = self.src[self.i..].chars().next().unwrap_or('\u{fffd}');
                    body.push(ch);
                    self.i += ch.len_utf8();
                }
            }
        }
        if body.len() > MAX_STRING_BYTES {
            return Err(QueryError::too_large(
                "string literal longer than 256 bytes",
                Span::new(start, self.i),
            ));
        }
        self.push(Tok::Str(body), start);
        Ok(())
    }

    fn ident(&mut self) -> QResult<()> {
        let start = self.i;
        while self
            .peek(0)
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            self.i += 1;
        }
        if self.peek(0).is_some_and(|b| b.is_ascii_uppercase()) {
            return Err(self.err(
                ErrorCode::InvalidCharacter,
                start,
                self.i + 1,
                "names are lower-case (`[a-z_][a-z0-9_]*`)",
            ));
        }
        let text = &self.src[start..self.i];
        match text {
            "today" | "now" => return Err(self
                .err(
                    ErrorCode::WallClockForbidden,
                    start,
                    self.i,
                    "the wall clock is never an anchor in SQQ",
                )
                .with_hint(
                    "use a relative bound such as `0D` or `-1M`, which resolves against `as_of`",
                )),
            "nan" => {
                return Err(self
                    .err(
                        ErrorCode::InvalidNumericLiteral,
                        start,
                        self.i,
                        "`nan` is not an SQQ literal",
                    )
                    .with_hint("use `null`"))
            }
            _ => {}
        }
        self.push(Tok::Ident(text.to_owned()), start);
        Ok(())
    }

    fn upper(&mut self) -> QResult<()> {
        let start = self.i;
        while self
            .peek(0)
            .is_some_and(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            self.i += 1;
        }
        if self.peek(0).is_some_and(|b| b.is_ascii_lowercase()) {
            return Err(self.err(
                ErrorCode::InvalidCharacter,
                start,
                self.i + 1,
                "enum values are upper-case (`[A-Z][A-Z0-9_]*`)",
            ));
        }
        let text = &self.src[start..self.i];
        if let Some(rest) = text.strip_prefix("FY") {
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                if rest.len() != 4 {
                    return Err(self.err(
                        ErrorCode::InvalidFiscalLiteral,
                        start,
                        self.i,
                        "fiscal years are written with four digits (`FY2022`)",
                    ));
                }
                let year: i32 = rest.parse().map_err(|_| {
                    self.err(
                        ErrorCode::InvalidFiscalLiteral,
                        start,
                        self.i,
                        "invalid fiscal year",
                    )
                })?;
                self.push(Tok::Fiscal(year, None), start);
                return Ok(());
            }
        }
        self.push(Tok::Enum(text.to_owned()), start);
        Ok(())
    }

    fn digits(&mut self) -> usize {
        let s = self.i;
        while self.peek(0).is_some_and(|b| b.is_ascii_digit()) {
            self.i += 1;
        }
        self.i - s
    }

    fn number(&mut self) -> QResult<()> {
        let start = self.i;
        let n_int = self.digits();
        // DATE / TIMESTAMP: YYYY-MM-DD[THH:MM:SS...]
        if n_int == 4
            && self.peek(0) == Some(b'-')
            && self.peek(1).is_some_and(|b| b.is_ascii_digit())
            && self.peek(2).is_some_and(|b| b.is_ascii_digit())
            && self.peek(3) == Some(b'-')
        {
            return self.date_or_ts(start);
        }
        // FISCAL: YYYYQn
        if n_int == 4 && self.peek(0) == Some(b'Q') {
            let q = self.peek(1);
            let after = self.peek(2);
            if q.is_some_and(|b| b.is_ascii_digit()) && !after.is_some_and(is_ident_byte) {
                self.i += 2;
                let year: i32 = self.src[start..start + 4].parse().map_err(|_| {
                    self.err(
                        ErrorCode::InvalidFiscalLiteral,
                        start,
                        self.i,
                        "invalid fiscal year",
                    )
                })?;
                let qd = q.unwrap_or(b'0') - b'0';
                if !(1..=4).contains(&qd) {
                    return Err(self.err(
                        ErrorCode::InvalidFiscalLiteral,
                        start,
                        self.i,
                        "fiscal quarters are `Q1`..`Q4`",
                    ));
                }
                self.push(Tok::Fiscal(year, Some(qd)), start);
                return Ok(());
            }
            if q.is_some_and(|b| b.is_ascii_digit()) {
                // e.g. `2023Q12`
                while self.peek(0).is_some_and(is_ident_byte) {
                    self.i += 1;
                }
                return Err(self.err(
                    ErrorCode::InvalidFiscalLiteral,
                    start,
                    self.i,
                    "fiscal quarters are `Q1`..`Q4`",
                ));
            }
        }
        let mut is_int = true;
        // Fraction: a single `.` followed by a digit (`..` is the range operator).
        if self.peek(0) == Some(b'.') && self.peek(1).is_some_and(|b| b.is_ascii_digit()) {
            self.i += 1;
            self.digits();
            is_int = false;
        }
        // Exponent: e[+-]DIGITS (only if digits follow; otherwise `e` is a bad suffix).
        if matches!(self.peek(0), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(self.peek(1), Some(b'+' | b'-')));
            if self.peek(1 + sign).is_some_and(|b| b.is_ascii_digit()) {
                self.i += 1 + sign;
                self.digits();
                is_int = false;
            }
        }
        let num_end = self.i;
        let num_text = &self.src[start..num_end];
        // DURATION: DIGITS DUNIT not followed by an identifier character.
        if is_int {
            if let Some(unit) = self.peek(0).and_then(DUnit::from_byte) {
                if !self.peek(1).is_some_and(is_ident_byte) {
                    self.i += 1;
                    let n: u32 = num_text.parse().map_err(|_| {
                        self.err(
                            ErrorCode::InvalidDuration,
                            start,
                            self.i,
                            "duration count out of range",
                        )
                    })?;
                    self.push(Tok::Dur(n, unit), start);
                    return Ok(());
                }
            }
        }
        // Magnitude suffix (lower-case) or invalid suffix.
        let mut value: f64 = num_text.parse().map_err(|_| {
            self.err(
                ErrorCode::InvalidNumericLiteral,
                start,
                num_end,
                "invalid number",
            )
        })?;
        if self
            .peek(0)
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        {
            let suf_start = self.i;
            while self.peek(0).is_some_and(is_ident_byte) {
                self.i += 1;
            }
            let mult = match &self.src[suf_start..self.i] {
                "k" => 1e3,
                "m" => 1e6,
                "bn" => 1e9,
                "tn" => 1e12,
                _ => {
                    return Err(self
                        .err(
                            ErrorCode::InvalidNumericLiteral,
                            start,
                            self.i,
                            "unknown number suffix",
                        )
                        .with_hint("magnitudes are lower-case `k`, `m`, `bn`, `tn`; durations are upper-case `B D W M Q Y` on integers"));
                }
            };
            value *= mult;
            if !value.is_finite() {
                return Err(self.err(
                    ErrorCode::InvalidNumericLiteral,
                    start,
                    self.i,
                    "number out of range",
                ));
            }
            self.push(Tok::Num(value), start);
            return Ok(());
        }
        if !value.is_finite() {
            return Err(self.err(
                ErrorCode::InvalidNumericLiteral,
                start,
                num_end,
                "number out of range",
            ));
        }
        if is_int {
            // A digits-only literal above i64::MAX is an error, never a float (§4.6.12).
            let v: i64 = num_text.parse().map_err(|_| {
                self.err(
                    ErrorCode::InvalidNumericLiteral,
                    start,
                    num_end,
                    "integer literal larger than 9223372036854775807",
                )
                .with_hint("write a decimal such as `1e23` for a floating-point value")
            })?;
            self.push(Tok::Int(v), start);
        } else {
            self.push(Tok::Num(value), start);
        }
        Ok(())
    }

    fn date_or_ts(&mut self, start: usize) -> QResult<()> {
        // `start..self.i` holds YYYY; consume -MM-DD.
        self.i += 1;
        self.digits();
        if self.peek(0) != Some(b'-') {
            return Err(self.err(
                ErrorCode::InvalidDate,
                start,
                self.i,
                "dates are `YYYY-MM-DD`",
            ));
        }
        self.i += 1;
        let d_len = self.digits();
        let date_text = &self.src[start..self.i];
        if date_text.len() != 10 || d_len != 2 {
            return Err(self.err(
                ErrorCode::InvalidDate,
                start,
                self.i,
                "dates are `YYYY-MM-DD`",
            ));
        }
        let date: Date = date_text.parse().map_err(|_| {
            self.err(
                ErrorCode::InvalidDate,
                start,
                self.i,
                "impossible calendar date",
            )
        })?;
        if self.peek(0) != Some(b'T') {
            if self.peek(0).is_some_and(is_ident_byte) {
                return Err(self.err(
                    ErrorCode::InvalidDate,
                    start,
                    self.i + 1,
                    "unexpected characters after a date",
                ));
            }
            self.push(Tok::Date(date), start);
            return Ok(());
        }
        // Timestamp: consume [T0-9:.+-Z] greedily, then validate with jiff (RFC 3339).
        self.i += 1;
        while self
            .peek(0)
            .is_some_and(|b| b.is_ascii_digit() || matches!(b, b':' | b'.' | b'+' | b'-' | b'Z'))
        {
            // Stop before `..` (range operator) following a timestamp.
            if self.peek(0) == Some(b'.') && self.peek(1) == Some(b'.') {
                break;
            }
            self.i += 1;
        }
        let text = &self.src[start..self.i];
        let has_offset = text.ends_with('Z') || {
            let tail = if text.len() >= 6 {
                &text[text.len() - 6..]
            } else {
                text
            };
            tail.len() == 6
                && (tail.starts_with('+') || tail.starts_with('-'))
                && tail.as_bytes()[3] == b':'
        };
        if !has_offset {
            return Err(self
                .err(
                    ErrorCode::InvalidTimestamp,
                    start,
                    self.i,
                    "timestamps need `Z` or a numeric UTC offset",
                )
                .with_hint("write e.g. `2024-12-31T21:00:00Z`"));
        }
        let ts: Timestamp = text.parse().map_err(|_| {
            // A valid date outside the instant range (e.g. `9999-12-31T…`, beyond what any
            // instant type represents) is a range error, not a syntax error.
            if date < super::dates::min_date() || date > super::dates::max_date() {
                return super::dates::out_of_range(Span::new(start, self.i), "timestamp");
            }
            self.err(
                ErrorCode::InvalidTimestamp,
                start,
                self.i,
                "malformed RFC 3339 timestamp",
            )
        })?;
        self.push(Tok::Ts(ts), start);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn toks(s: &str) -> Vec<Tok> {
        lex(s).unwrap().into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn magnitudes_vs_durations() {
        assert_eq!(toks("5m"), vec![Tok::Num(5e6), Tok::Eof]);
        assert_eq!(toks("5M"), vec![Tok::Dur(5, DUnit::M), Tok::Eof]);
        assert_eq!(toks("1.5e3k"), vec![Tok::Num(1.5e6), Tok::Eof]);
        assert_eq!(
            toks("0..5"),
            vec![Tok::Int(0), Tok::DotDot, Tok::Int(5), Tok::Eof]
        );
        assert_eq!(toks("2023Q3"), vec![Tok::Fiscal(2023, Some(3)), Tok::Eof]);
        assert_eq!(toks("FY2022"), vec![Tok::Fiscal(2022, None), Tok::Eof]);
    }

    #[test]
    fn errors() {
        assert_eq!(
            lex("2023Q5").unwrap_err().code,
            ErrorCode::InvalidFiscalLiteral
        );
        assert_eq!(
            lex("nan").unwrap_err().code,
            ErrorCode::InvalidNumericLiteral
        );
        assert_eq!(
            lex("5x").unwrap_err().code,
            ErrorCode::InvalidNumericLiteral
        );
        assert_eq!(
            lex("today").unwrap_err().code,
            ErrorCode::WallClockForbidden
        );
        assert_eq!(
            lex("FY99").unwrap_err().code,
            ErrorCode::InvalidFiscalLiteral
        );
    }
}
