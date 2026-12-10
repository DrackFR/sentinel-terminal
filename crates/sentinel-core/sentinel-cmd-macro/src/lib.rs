//! `#[sentinel_cmd(code = "...", domain = "...", status = "...")]` attribute macro.
//!
//! The macro validates, at compile time, that a registered command is one of the 219
//! canonical Sentinel commands (`SPEC-0001` section 4.4), that its `domain` matches the
//! canonical domain of that command and that `status` is one of the five lifecycle
//! states. The annotated item is passed through unchanged; for non-generic `struct` /
//! `enum` items the macro additionally emits the associated constants
//! `SENTINEL_CMD_CODE`, `SENTINEL_CMD_DOMAIN` and `SENTINEL_CMD_STATUS`.
//!
//! The crate has zero dependencies (Rule S1) and works on raw `proc_macro` tokens.
//!
//! # Accepted
//!
//! ```
//! use sentinel_cmd_macro::sentinel_cmd;
//!
//! #[sentinel_cmd(code = "DES", domain = "EquitiesFundamentals", status = "Planned")]
//! pub struct Des;
//!
//! assert_eq!(Des::SENTINEL_CMD_CODE, "DES");
//! assert_eq!(Des::SENTINEL_CMD_DOMAIN, "EquitiesFundamentals");
//! assert_eq!(Des::SENTINEL_CMD_STATUS, "Planned");
//! ```
//!
//! # Rejected: unknown command code
//!
//! ```compile_fail
//! use sentinel_cmd_macro::sentinel_cmd;
//! #[sentinel_cmd(code = "NOPE", domain = "CoreNavigation", status = "Planned")]
//! pub struct Nope;
//! ```
//!
//! # Rejected: domain does not match the canonical domain of the code
//!
//! ```compile_fail
//! use sentinel_cmd_macro::sentinel_cmd;
//! #[sentinel_cmd(code = "DES", domain = "CoreNavigation", status = "Planned")]
//! pub struct Des;
//! ```
//!
//! # Rejected: unknown domain
//!
//! ```compile_fail
//! use sentinel_cmd_macro::sentinel_cmd;
//! #[sentinel_cmd(code = "DES", domain = "Nowhere", status = "Planned")]
//! pub struct Des;
//! ```
//!
//! # Rejected: invalid status
//!
//! ```compile_fail
//! use sentinel_cmd_macro::sentinel_cmd;
//! #[sentinel_cmd(code = "DES", domain = "EquitiesFundamentals", status = "Done")]
//! pub struct Des;
//! ```
//!
//! # Rejected: missing or unknown keys
//!
//! ```compile_fail
//! use sentinel_cmd_macro::sentinel_cmd;
//! #[sentinel_cmd(code = "DES", domain = "EquitiesFundamentals")]
//! pub struct Des;
//! ```
//!
//! ```compile_fail
//! use sentinel_cmd_macro::sentinel_cmd;
//! #[sentinel_cmd(code = "DES", domain = "EquitiesFundamentals", status = "Planned", extra = "x")]
//! pub struct Des;
//! ```

use proc_macro::{Group, Span, TokenStream, TokenTree};

/// Canonical `(code, domain)` pairs; the order mirrors `SPEC-0001` section 4.4.
const CANONICAL: [(&str, &str); 219] = [
    ("CMD", "CoreNavigation"),
    ("WS", "CoreNavigation"),
    ("HELP", "CoreNavigation"),
    ("SET", "CoreNavigation"),
    ("KEYS", "CoreNavigation"),
    ("CONNECT", "CoreNavigation"),
    ("ENT", "CoreNavigation"),
    ("SECF", "CoreNavigation"),
    ("AL", "CoreNavigation"),
    ("NOTE", "CoreNavigation"),
    ("CALC", "CoreNavigation"),
    ("CHANGE", "CoreNavigation"),
    ("FAV", "CoreNavigation"),
    ("RTN", "CoreNavigation"),
    ("SNAP", "CoreNavigation"),
    ("CLOCK", "CoreNavigation"),
    ("IMPORT", "CoreNavigation"),
    ("XL", "CoreNavigation"),
    ("FLDS", "CoreNavigation"),
    ("HOME", "CoreNavigation"),
    ("TV", "CoreNavigation"),
    ("IB", "CoreNavigation"),
    ("MT5", "CoreNavigation"),
    ("DES", "EquitiesFundamentals"),
    ("FA", "EquitiesFundamentals"),
    ("EQS", "EquitiesFundamentals"),
    ("ERN", "EquitiesFundamentals"),
    ("EM", "EquitiesFundamentals"),
    ("EE", "EquitiesFundamentals"),
    ("EEG", "EquitiesFundamentals"),
    ("CF", "EquitiesFundamentals"),
    ("HDS", "EquitiesFundamentals"),
    ("ANR", "EquitiesFundamentals"),
    ("DVD", "EquitiesFundamentals"),
    ("SI", "EquitiesFundamentals"),
    ("SPLC", "EquitiesFundamentals"),
    ("EVT", "EquitiesFundamentals"),
    ("GICS", "EquitiesFundamentals"),
    ("RA", "EquitiesFundamentals"),
    ("STAT", "EquitiesFundamentals"),
    ("KPI", "EquitiesFundamentals"),
    ("SEGM", "EquitiesFundamentals"),
    ("OWNN", "EquitiesFundamentals"),
    ("COMP", "EquitiesFundamentals"),
    ("FDMT", "EquitiesFundamentals"),
    ("MGMT", "EquitiesFundamentals"),
    ("FH", "EquitiesFundamentals"),
    ("INS", "EquitiesFundamentals"),
    ("FHLD", "EquitiesFundamentals"),
    ("FHLDU", "EquitiesFundamentals"),
    ("RELS", "EquitiesFundamentals"),
    ("IDS", "EquitiesFundamentals"),
    ("CNPJ", "EquitiesFundamentals"),
    ("RATG", "EquitiesFundamentals"),
    ("BANKS", "EquitiesFundamentals"),
    ("GOVC", "EquitiesFundamentals"),
    ("CO2", "EquitiesFundamentals"),
    ("SKPI", "EquitiesFundamentals"),
    ("SETOR", "EquitiesFundamentals"),
    ("EST", "EquitiesFundamentals"),
    ("MODL", "EquitiesFundamentals"),
    ("ERNM", "EquitiesFundamentals"),
    ("WACC", "EquitiesFundamentals"),
    ("DCF", "EquitiesFundamentals"),
    ("DCFMC", "EquitiesFundamentals"),
    ("FFLD", "EquitiesFundamentals"),
    ("SCORE", "EquitiesFundamentals"),
    ("G", "ChartingQuantStats"),
    ("GIP", "ChartingQuantStats"),
    ("GN", "ChartingQuantStats"),
    ("HMS", "ChartingQuantStats"),
    ("HP", "ChartingQuantStats"),
    ("BETA", "ChartingQuantStats"),
    ("HRH", "ChartingQuantStats"),
    ("GV", "ChartingQuantStats"),
    ("GR", "ChartingQuantStats"),
    ("GG", "ChartingQuantStats"),
    ("GRID", "ChartingQuantStats"),
    ("GLIB", "ChartingQuantStats"),
    ("SEAS", "ChartingQuantStats"),
    ("CIX", "ChartingQuantStats"),
    ("CORR", "ChartingQuantStats"),
    ("CORM", "ChartingQuantStats"),
    ("REG", "ChartingQuantStats"),
    ("SDIAG", "ChartingQuantStats"),
    ("DRAW", "ChartingQuantStats"),
    ("VOLS", "ChartingQuantStats"),
    ("ANOM", "ChartingQuantStats"),
    ("EVTS", "ChartingQuantStats"),
    ("FCST", "ChartingQuantStats"),
    ("BENCH", "ChartingQuantStats"),
    ("NEFIN", "ChartingQuantStats"),
    ("FAMA", "ChartingQuantStats"),
    ("FCTR", "ChartingQuantStats"),
    ("TSCR", "ChartingQuantStats"),
    ("RRG", "ChartingQuantStats"),
    ("RMAP", "ChartingQuantStats"),
    ("REGM", "ChartingQuantStats"),
    ("PAIR", "ChartingQuantStats"),
    ("HYPO", "ChartingQuantStats"),
    ("OBT", "ChartingQuantStats"),
    ("QM", "MarketSurveillanceMacro"),
    ("WL", "MarketSurveillanceMacro"),
    ("FOCUS", "MarketSurveillanceMacro"),
    ("MOST", "MarketSurveillanceMacro"),
    ("IMAP", "MarketSurveillanceMacro"),
    ("WEI", "MarketSurveillanceMacro"),
    ("WEIF", "MarketSurveillanceMacro"),
    ("MKT", "MarketSurveillanceMacro"),
    ("GC", "MarketSurveillanceMacro"),
    ("WIRP", "MarketSurveillanceMacro"),
    ("GTM", "MarketSurveillanceMacro"),
    ("MECO", "MarketSurveillanceMacro"),
    ("CENB", "MarketSurveillanceMacro"),
    ("COT", "MarketSurveillanceMacro"),
    ("MAP", "MarketSurveillanceMacro"),
    ("BRDTH", "MarketSurveillanceMacro"),
    ("GMM", "MarketSurveillanceMacro"),
    ("DSET", "MarketSurveillanceMacro"),
    ("FII", "MarketSurveillanceMacro"),
    ("FIIS", "MarketSurveillanceMacro"),
    ("FIIM", "MarketSurveillanceMacro"),
    ("FUND", "MarketSurveillanceMacro"),
    ("FUNDS", "MarketSurveillanceMacro"),
    ("FFLOW", "MarketSurveillanceMacro"),
    ("FSCR", "MarketSurveillanceMacro"),
    ("FCOMP", "MarketSurveillanceMacro"),
    ("ICOMP", "MarketSurveillanceMacro"),
    ("MEMB", "MarketSurveillanceMacro"),
    ("CROWD", "MarketSurveillanceMacro"),
    ("SWAP", "MarketSurveillanceMacro"),
    ("BOND", "MarketSurveillanceMacro"),
    ("TD", "MarketSurveillanceMacro"),
    ("DEB", "MarketSurveillanceMacro"),
    ("AUCT", "MarketSurveillanceMacro"),
    ("CRED", "MarketSurveillanceMacro"),
    ("CRPR", "MarketSurveillanceMacro"),
    ("TERMP", "MarketSurveillanceMacro"),
    ("TRACE", "MarketSurveillanceMacro"),
    ("LIQ", "MarketSurveillanceMacro"),
    ("FLOW", "MarketSurveillanceMacro"),
    ("FEDS", "MarketSurveillanceMacro"),
    ("CYCL", "MarketSurveillanceMacro"),
    ("NOWC", "MarketSurveillanceMacro"),
    ("WMA", "MarketSurveillanceMacro"),
    ("ECFC", "MarketSurveillanceMacro"),
    ("BECO", "MarketSurveillanceMacro"),
    ("FEDM", "MarketSurveillanceMacro"),
    ("ALT", "MarketSurveillanceMacro"),
    ("FORM", "MarketSurveillanceMacro"),
    ("BAS", "MarketSurveillanceMacro"),
    ("OMON", "DerivativesFxCryptoPerps"),
    ("OVD", "DerivativesFxCryptoPerps"),
    ("OVME", "DerivativesFxCryptoPerps"),
    ("DOM", "DerivativesFxCryptoPerps"),
    ("TAS", "DerivativesFxCryptoPerps"),
    ("FX", "DerivativesFxCryptoPerps"),
    ("GLCO", "DerivativesFxCryptoPerps"),
    ("FG", "DerivativesFxCryptoPerps"),
    ("HYPE", "DerivativesFxCryptoPerps"),
    ("CRYP", "DerivativesFxCryptoPerps"),
    ("ALLQ", "DerivativesFxCryptoPerps"),
    ("COMM", "DerivativesFxCryptoPerps"),
    ("CT", "DerivativesFxCryptoPerps"),
    ("CFVL", "DerivativesFxCryptoPerps"),
    ("FUTOPT", "DerivativesFxCryptoPerps"),
    ("OPTA", "DerivativesFxCryptoPerps"),
    ("VXC", "DerivativesFxCryptoPerps"),
    ("DEFI", "DerivativesFxCryptoPerps"),
    ("DVOL", "DerivativesFxCryptoPerps"),
    ("USD", "DerivativesFxCryptoPerps"),
    ("FXFC", "DerivativesFxCryptoPerps"),
    ("FXFM", "DerivativesFxCryptoPerps"),
    ("FRD", "DerivativesFxCryptoPerps"),
    ("BRMFX", "DerivativesFxCryptoPerps"),
    ("SDRV", "DerivativesFxCryptoPerps"),
    ("YASQ", "DerivativesFxCryptoPerps"),
    ("CDSW", "DerivativesFxCryptoPerps"),
    ("SWPM", "DerivativesFxCryptoPerps"),
    ("OPOS", "DerivativesFxCryptoPerps"),
    ("N", "NewsEventsPredictions"),
    ("TOP", "NewsEventsPredictions"),
    ("TREND", "NewsEventsPredictions"),
    ("ECAL", "NewsEventsPredictions"),
    ("TRAN", "NewsEventsPredictions"),
    ("IPO", "NewsEventsPredictions"),
    ("HALT", "NewsEventsPredictions"),
    ("POLY", "NewsEventsPredictions"),
    ("KALSHI", "NewsEventsPredictions"),
    ("GEO", "NewsEventsPredictions"),
    ("MNA", "NewsEventsPredictions"),
    ("ALTD", "NewsEventsPredictions"),
    ("ATTN", "NewsEventsPredictions"),
    ("REGS", "NewsEventsPredictions"),
    ("SMF", "NewsEventsPredictions"),
    ("BI", "NewsEventsPredictions"),
    ("BNEF", "NewsEventsPredictions"),
    ("NSIG", "NewsEventsPredictions"),
    ("ALRT", "NewsEventsPredictions"),
    ("PRED", "NewsEventsPredictions"),
    ("QNT", "SQuantAiCockpit"),
    ("WIDGETS", "SQuantAiCockpit"),
    ("NASK", "SQuantAiCockpit"),
    ("MATRIX", "SQuantAiCockpit"),
    ("KPI_EXT", "SQuantAiCockpit"),
    ("MCP", "SQuantAiCockpit"),
    ("PORT", "SQuantAiCockpit"),
    ("JRNL", "SQuantAiCockpit"),
    ("ALOC", "SQuantAiCockpit"),
    ("VTGT", "SQuantAiCockpit"),
    ("PLAN", "SQuantAiCockpit"),
    ("LOOK", "SQuantAiCockpit"),
    ("RMSI", "SQuantAiCockpit"),
    ("RMST", "SQuantAiCockpit"),
    ("UDF", "SQuantAiCockpit"),
    ("AIOD", "SQuantAiCockpit"),
    ("BRIEF", "SQuantAiCockpit"),
    ("WATCH", "SQuantAiCockpit"),
    ("RPT", "SQuantAiCockpit"),
];

const STATUSES: [&str; 5] = [
    "Implemented",
    "BackendOnly",
    "Stub",
    "BlockedByKey",
    "Planned",
];

/// Registers and validates a canonical Sentinel command.
///
/// See the [crate documentation](crate) for accepted and rejected forms.
#[proc_macro_attribute]
pub fn sentinel_cmd(args: TokenStream, item: TokenStream) -> TokenStream {
    match validate(args) {
        Ok(spec) => {
            let mut out = item.clone();
            if let Some(name) = plain_type_name(&item) {
                let extra = format!(
                    "impl {name} {{ \
                     pub const SENTINEL_CMD_CODE: &'static str = {code:?}; \
                     pub const SENTINEL_CMD_DOMAIN: &'static str = {domain:?}; \
                     pub const SENTINEL_CMD_STATUS: &'static str = {status:?}; }}",
                    code = spec.code,
                    domain = spec.domain,
                    status = spec.status,
                );
                if let Ok(ts) = extra.parse::<TokenStream>() {
                    out.extend(ts);
                }
            }
            out
        }
        Err(message) => {
            let mut err = compile_error(&message);
            err.extend(item);
            err
        }
    }
}

struct Spec {
    code: String,
    domain: String,
    status: String,
}

fn validate(args: TokenStream) -> Result<Spec, String> {
    let mut code = None;
    let mut domain = None;
    let mut status = None;

    let mut tokens = args.into_iter().peekable();
    while let Some(tree) = tokens.next() {
        let key = match tree {
            TokenTree::Ident(ident) => ident.to_string(),
            other => return Err(format!("sentinel_cmd: expected a key, found `{other}`")),
        };
        match tokens.next() {
            Some(TokenTree::Punct(p)) if p.as_char() == '=' => {}
            _ => return Err(format!("sentinel_cmd: expected `=` after `{key}`")),
        }
        let value = match tokens.next() {
            Some(TokenTree::Literal(lit)) => string_literal(&lit.to_string())
                .ok_or_else(|| format!("sentinel_cmd: `{key}` must be a plain string literal"))?,
            _ => return Err(format!("sentinel_cmd: `{key}` must be a string literal")),
        };
        let slot = match key.as_str() {
            "code" => &mut code,
            "domain" => &mut domain,
            "status" => &mut status,
            other => {
                return Err(format!(
                    "sentinel_cmd: unknown key `{other}` (expected code, domain, status)"
                ))
            }
        };
        if slot.replace(value).is_some() {
            return Err(format!("sentinel_cmd: duplicate key `{key}`"));
        }
        match tokens.next() {
            None => {}
            Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
            Some(other) => return Err(format!("sentinel_cmd: expected `,`, found `{other}`")),
        }
    }

    let code = code.ok_or("sentinel_cmd: missing `code = \"...\"`")?;
    let domain = domain.ok_or("sentinel_cmd: missing `domain = \"...\"`")?;
    let status = status.ok_or("sentinel_cmd: missing `status = \"...\"`")?;

    let Some((_, canonical_domain)) = CANONICAL.iter().find(|(c, _)| *c == code) else {
        return Err(format!(
            "sentinel_cmd: unknown command code `{code}` (not one of the 219 canonical commands)"
        ));
    };
    if domain != *canonical_domain {
        return Err(format!(
            "sentinel_cmd: command `{code}` belongs to domain `{canonical_domain}`, not `{domain}`"
        ));
    }
    if !STATUSES.contains(&status.as_str()) {
        return Err(format!(
            "sentinel_cmd: invalid status `{status}` (expected one of {})",
            STATUSES.join(" | ")
        ));
    }
    Ok(Spec {
        code,
        domain,
        status,
    })
}

/// Extracts the contents of a plain (non-raw, escape-free) string literal.
fn string_literal(repr: &str) -> Option<String> {
    let inner = repr.strip_prefix('"')?.strip_suffix('"')?;
    if inner.contains('\\') || inner.contains('"') {
        return None;
    }
    Some(inner.to_owned())
}

/// Name of a non-generic `struct` / `enum` item, if the item is one.
fn plain_type_name(item: &TokenStream) -> Option<String> {
    let mut tokens = item.clone().into_iter();
    while let Some(tree) = tokens.next() {
        if let TokenTree::Ident(ident) = &tree {
            let kw = ident.to_string();
            if kw == "struct" || kw == "enum" {
                let name = match tokens.next() {
                    Some(TokenTree::Ident(name)) => name.to_string(),
                    _ => return None,
                };
                return match tokens.next() {
                    Some(TokenTree::Punct(p)) if p.as_char() == '<' => None,
                    _ => Some(name),
                };
            }
            if kw == "fn"
                || kw == "impl"
                || kw == "trait"
                || kw == "mod"
                || kw == "const"
                || kw == "static"
                || kw == "type"
            {
                return None;
            }
        }
    }
    None
}

fn compile_error(message: &str) -> TokenStream {
    let span = Span::call_site();
    let stream = format!("compile_error!({message:?});")
        .parse::<TokenStream>()
        .unwrap_or_default();
    respan(stream, span)
}

fn respan(stream: TokenStream, span: Span) -> TokenStream {
    stream
        .into_iter()
        .map(|mut tree| {
            if let TokenTree::Group(group) = &tree {
                let mut inner = Group::new(group.delimiter(), respan(group.stream(), span));
                inner.set_span(span);
                tree = TokenTree::Group(inner);
            } else {
                tree.set_span(span);
            }
            tree
        })
        .collect()
}
