//! Static descriptor catalog of the 219 canonical Sentinel terminal commands.
//!
//! The catalog spans 7 domains (`23 + 44 + 34 + 50 + 29 + 20 + 19 = 219`; `GRID` joined Charting in SPEC-0021 A3; `CRYP` and `CENB` joined in A4; 131 PersonalBB-parity codes joined in SPEC-0011 A9; `BAS`, `OPOS` and `PRED` joined on 2026-12-10). Every entry
//! takes its status from the Architect-owned table [`crate::command_status`]
//! (`Planned` unless promoted there). The same catalog is
//! mirrored by `tools/sentinel_progress.py`, which reconciles it against
//! `sentinel_cmd` registry annotations found in the source tree.

use crate::datahub::AssetClass;
use crate::error::CoreError;

/// Lifecycle state of a canonical command (5 strict states).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandStatus {
    /// Backend + UI + passing integration test + zero `todo!()`.
    Implemented,
    /// Rust backend implemented, UI widget missing.
    BackendOnly,
    /// Registered in code but still contains `todo!()` / `unimplemented!()`.
    Stub,
    /// Awaiting BYOK credential verification.
    BlockedByKey,
    /// Cataloged in Spec/registry only.
    Planned,
}

impl CommandStatus {
    /// Canonical string form, identical to the one used by `sentinel_cmd(status = "...")`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Implemented => "Implemented",
            Self::BackendOnly => "BackendOnly",
            Self::Stub => "Stub",
            Self::BlockedByKey => "BlockedByKey",
            Self::Planned => "Planned",
        }
    }
}

/// The 7 canonical command domains, in catalog order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Domain {
    CoreNavigation,
    EquitiesFundamentals,
    ChartingQuantStats,
    MarketSurveillanceMacro,
    DerivativesFxCryptoPerps,
    NewsEventsPredictions,
    SQuantAiCockpit,
}

impl Domain {
    /// All domains in canonical order.
    pub const ALL: [Self; 7] = [
        Self::CoreNavigation,
        Self::EquitiesFundamentals,
        Self::ChartingQuantStats,
        Self::MarketSurveillanceMacro,
        Self::DerivativesFxCryptoPerps,
        Self::NewsEventsPredictions,
        Self::SQuantAiCockpit,
    ];

    /// Human-readable domain name, identical to the one used by the progress dashboard.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::CoreNavigation => "Core & Navigation",
            Self::EquitiesFundamentals => "Equities & Fundamentals",
            Self::ChartingQuantStats => "Charting & Quant Stats",
            Self::MarketSurveillanceMacro => "Market Surveillance & Macro",
            Self::DerivativesFxCryptoPerps => "Derivatives, FX & Crypto/Perps",
            Self::NewsEventsPredictions => "News, Events & Predictions",
            Self::SQuantAiCockpit => "SQuant & AI Cockpit",
        }
    }

    /// Identifier form used by `sentinel_cmd(domain = "...")` annotations.
    #[must_use]
    pub const fn ident(self) -> &'static str {
        match self {
            Self::CoreNavigation => "CoreNavigation",
            Self::EquitiesFundamentals => "EquitiesFundamentals",
            Self::ChartingQuantStats => "ChartingQuantStats",
            Self::MarketSurveillanceMacro => "MarketSurveillanceMacro",
            Self::DerivativesFxCryptoPerps => "DerivativesFxCryptoPerps",
            Self::NewsEventsPredictions => "NewsEventsPredictions",
            Self::SQuantAiCockpit => "SQuantAiCockpit",
        }
    }
}

/// Grammar scope of a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandScope {
    /// Global no-ticker command (`MOST`, `WEI`, `HELP`, ...).
    Global,
    /// Requires a leading symbol (`<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND>`).
    Security,
    /// Usable both stand-alone and with a symbol (e.g. `N`).
    Either,
}

/// Static descriptor of one canonical command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandDescriptor {
    /// Canonical command mnemonic (e.g. `DES`).
    pub code: &'static str,
    /// Documented aliases resolving to the canonical code (e.g. `OWN` → `HDS`).
    pub aliases: &'static [&'static str],
    /// Owning domain.
    pub domain: Domain,
    /// Whether the command takes a symbol (`<SYMBOL> ... <COMMAND>`) or stands alone.
    pub scope: CommandScope,
    /// Asset classes the command applies to (empty = not asset-class scoped).
    pub asset_classes: &'static [AssetClass],
    /// Current lifecycle state.
    pub status: CommandStatus,
}

const fn entry(
    code: &'static str,
    aliases: &'static [&'static str],
    domain: Domain,
    scope: CommandScope,
    asset_classes: &'static [AssetClass],
) -> CommandDescriptor {
    CommandDescriptor {
        code,
        aliases,
        domain,
        scope,
        asset_classes,
        status: crate::command_status::status_of(code),
    }
}

/// Asset-class sets used by the catalog (`NO_CLASSES` = not asset-class scoped).
const NO_CLASSES: &[AssetClass] = &[];
const ANY: &[AssetClass] = &AssetClass::ALL;
const PRICED: &[AssetClass] = &[
    AssetClass::Eq,
    AssetClass::Etf,
    AssetClass::Idx,
    AssetClass::Cur,
    AssetClass::Cmd,
    AssetClass::Fut,
    AssetClass::Bnd,
    AssetClass::Cc,
    AssetClass::Perp,
    AssetClass::Opt,
];
const EQ_ONLY: &[AssetClass] = &[AssetClass::Eq];
const EQ_ETF: &[AssetClass] = &[AssetClass::Eq, AssetClass::Etf];
const EQ_ETF_FUT: &[AssetClass] = &[AssetClass::Eq, AssetClass::Etf, AssetClass::Fut];
const OPOS_CLASSES: &[AssetClass] = &[
    AssetClass::Eq,
    AssetClass::Etf,
    AssetClass::Idx,
    AssetClass::Cc,
];
const OPT_LIKE: &[AssetClass] = &[
    AssetClass::Opt,
    AssetClass::Eq,
    AssetClass::Etf,
    AssetClass::Idx,
    AssetClass::Fut,
];
const CURVE: &[AssetClass] = &[
    AssetClass::Bnd,
    AssetClass::Cur,
    AssetClass::Cmd,
    AssetClass::Fut,
    AssetClass::Idx,
];
const COT: &[AssetClass] = &[AssetClass::Cmd, AssetClass::Fut, AssetClass::Cur];
const CUR_ONLY: &[AssetClass] = &[AssetClass::Cur];
const COMMODITY: &[AssetClass] = &[AssetClass::Cmd, AssetClass::Fut];
const CRYPTO: &[AssetClass] = &[AssetClass::Perp, AssetClass::Cc];
const INDEX: &[AssetClass] = &[AssetClass::Idx, AssetClass::Etf];
const BND_ONLY: &[AssetClass] = &[AssetClass::Bnd];

use Domain::{
    ChartingQuantStats as CH, CoreNavigation as CN, DerivativesFxCryptoPerps as DX,
    EquitiesFundamentals as EQ, MarketSurveillanceMacro as MS, NewsEventsPredictions as NE,
    SQuantAiCockpit as SQ,
};

/// Total number of canonical commands.
pub const COMMAND_COUNT: usize = 219;

/// The canonical 219-command catalog, grouped by domain in canonical order.
pub const CANONICAL_COMMANDS: [CommandDescriptor; COMMAND_COUNT] = [
    // 1. Core & Navigation (23)
    entry("CMD", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("WS", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("HELP", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("SET", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("KEYS", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("CONNECT", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("ENT", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("SECF", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("AL", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("NOTE", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("CALC", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("CHANGE", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("FAV", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("RTN", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("SNAP", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("CLOCK", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("IMPORT", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("XL", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("FLDS", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("HOME", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("TV", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("IB", &[], CN, CommandScope::Global, NO_CLASSES),
    entry("MT5", &[], CN, CommandScope::Global, NO_CLASSES),
    // 2. Equities & Fundamentals (44)
    entry("DES", &[], EQ, CommandScope::Security, PRICED),
    entry("FA", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("EQS", &[], EQ, CommandScope::Global, NO_CLASSES),
    entry("ERN", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("EM", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("EE", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("EEG", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("CF", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("HDS", &["OWN"], EQ, CommandScope::Security, EQ_ETF),
    entry("ANR", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("DVD", &["DIV"], EQ, CommandScope::Security, EQ_ETF),
    entry("SI", &[], EQ, CommandScope::Security, EQ_ETF),
    entry("SPLC", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("EVT", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("GICS", &[], EQ, CommandScope::Global, NO_CLASSES),
    entry("RA", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("STAT", &[], EQ, CommandScope::Security, PRICED),
    entry("KPI", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("SEGM", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("OWNN", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("COMP", &[], EQ, CommandScope::Either, EQ_ONLY),
    entry("FDMT", &[], EQ, CommandScope::Either, EQ_ONLY),
    entry("MGMT", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("FH", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("INS", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("FHLD", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("FHLDU", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("RELS", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("IDS", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("CNPJ", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("RATG", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("BANKS", &[], EQ, CommandScope::Global, NO_CLASSES),
    entry("GOVC", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("CO2", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("SKPI", &[], EQ, CommandScope::Either, EQ_ONLY),
    entry("SETOR", &[], EQ, CommandScope::Either, EQ_ONLY),
    entry("EST", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("MODL", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("ERNM", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("WACC", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("DCF", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("DCFMC", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("FFLD", &[], EQ, CommandScope::Security, EQ_ONLY),
    entry("SCORE", &[], EQ, CommandScope::Security, EQ_ONLY),
    // 3. Charting & Quant Stats (34)
    entry("G", &[], CH, CommandScope::Security, ANY),
    entry("GIP", &["GIP5"], CH, CommandScope::Security, PRICED),
    entry("GN", &[], CH, CommandScope::Security, PRICED),
    entry("HMS", &[], CH, CommandScope::Security, PRICED),
    entry("HP", &[], CH, CommandScope::Security, ANY),
    entry("BETA", &[], CH, CommandScope::Security, PRICED),
    entry("HRH", &[], CH, CommandScope::Security, PRICED),
    entry("GV", &[], CH, CommandScope::Security, ANY),
    entry("GR", &[], CH, CommandScope::Security, ANY),
    entry("GG", &[], CH, CommandScope::Security, ANY),
    entry("GRID", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("GLIB", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("SEAS", &[], CH, CommandScope::Security, PRICED),
    entry("CIX", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("CORR", &[], CH, CommandScope::Either, PRICED),
    entry("CORM", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("REG", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("SDIAG", &[], CH, CommandScope::Either, PRICED),
    entry("DRAW", &[], CH, CommandScope::Either, PRICED),
    entry("VOLS", &[], CH, CommandScope::Either, PRICED),
    entry("ANOM", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("EVTS", &[], CH, CommandScope::Either, PRICED),
    entry("FCST", &[], CH, CommandScope::Either, ANY),
    entry("BENCH", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("NEFIN", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("FAMA", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("FCTR", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("TSCR", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("RRG", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("RMAP", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("REGM", &[], CH, CommandScope::Either, PRICED),
    entry("PAIR", &[], CH, CommandScope::Either, PRICED),
    entry("HYPO", &[], CH, CommandScope::Global, NO_CLASSES),
    entry("OBT", &[], CH, CommandScope::Security, EQ_ETF),
    // 4. Market Surveillance & Macro (49)
    entry("QM", &[], MS, CommandScope::Either, PRICED),
    entry("WL", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FOCUS", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("MOST", &["MOV"], MS, CommandScope::Global, NO_CLASSES),
    entry("IMAP", &["HMAP"], MS, CommandScope::Global, NO_CLASSES),
    entry("WEI", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("WEIF", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("MKT", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("GC", &[], MS, CommandScope::Either, CURVE),
    entry("WIRP", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("GTM", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("MECO", &["ECO"], MS, CommandScope::Global, NO_CLASSES),
    entry("CENB", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("COT", &[], MS, CommandScope::Security, COT),
    entry("MAP", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("BRDTH", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("GMM", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("DSET", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FII", &[], MS, CommandScope::Security, EQ_ETF),
    entry("FIIS", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FIIM", &[], MS, CommandScope::Either, EQ_ETF),
    entry("FUND", &[], MS, CommandScope::Security, EQ_ETF),
    entry("FUNDS", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FFLOW", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FSCR", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FCOMP", &[], MS, CommandScope::Security, EQ_ETF),
    entry("ICOMP", &[], MS, CommandScope::Either, INDEX),
    entry("MEMB", &[], MS, CommandScope::Either, INDEX),
    entry("CROWD", &[], MS, CommandScope::Either, EQ_ONLY),
    entry("SWAP", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("BOND", &[], MS, CommandScope::Either, BND_ONLY),
    entry("TD", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("DEB", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("AUCT", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("CRED", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("CRPR", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("TERMP", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("TRACE", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("LIQ", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FLOW", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FEDS", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("CYCL", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("NOWC", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("WMA", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("ECFC", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("BECO", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FEDM", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("ALT", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("FORM", &[], MS, CommandScope::Global, NO_CLASSES),
    entry("BAS", &[], MS, CommandScope::Either, EQ_ETF_FUT),
    // 5. Derivatives, FX & Crypto/Perps (29)
    entry("OMON", &["VOMON"], DX, CommandScope::Security, OPT_LIKE),
    entry("OVD", &[], DX, CommandScope::Security, OPT_LIKE),
    entry("OVME", &[], DX, CommandScope::Security, OPT_LIKE),
    entry("DOM", &[], DX, CommandScope::Security, PRICED),
    entry("TAS", &[], DX, CommandScope::Security, PRICED),
    entry("FX", &["FXIP", "FXG"], DX, CommandScope::Either, CUR_ONLY),
    entry("GLCO", &["CO"], DX, CommandScope::Either, COMMODITY),
    entry("FG", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("HYPE", &["PERP"], DX, CommandScope::Security, CRYPTO),
    entry("CRYP", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("ALLQ", &[], DX, CommandScope::Security, PRICED),
    entry("COMM", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("CT", &[], DX, CommandScope::Security, COMMODITY),
    entry("CFVL", &[], DX, CommandScope::Either, COMMODITY),
    entry("FUTOPT", &[], DX, CommandScope::Security, COMMODITY),
    entry("OPTA", &[], DX, CommandScope::Security, OPT_LIKE),
    entry("VXC", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("DEFI", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("DVOL", &[], DX, CommandScope::Either, CRYPTO),
    entry("USD", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("FXFC", &[], DX, CommandScope::Either, CUR_ONLY),
    entry("FXFM", &[], DX, CommandScope::Either, CUR_ONLY),
    entry("FRD", &[], DX, CommandScope::Either, CUR_ONLY),
    entry("BRMFX", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("SDRV", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("YASQ", &[], DX, CommandScope::Security, BND_ONLY),
    entry("CDSW", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("SWPM", &[], DX, CommandScope::Global, NO_CLASSES),
    entry("OPOS", &[], DX, CommandScope::Security, OPOS_CLASSES),
    // 6. News, Events & Predictions (20)
    entry("N", &[], NE, CommandScope::Either, ANY),
    entry("TOP", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("TREND", &[], NE, CommandScope::Either, ANY),
    entry("ECAL", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("TRAN", &["CALL"], NE, CommandScope::Security, EQ_ONLY),
    entry("IPO", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("HALT", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("POLY", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("KALSHI", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("GEO", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("MNA", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("ALTD", &[], NE, CommandScope::Security, EQ_ONLY),
    entry("ATTN", &[], NE, CommandScope::Either, EQ_ONLY),
    entry("REGS", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("SMF", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("BI", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("BNEF", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("NSIG", &[], NE, CommandScope::Either, EQ_ONLY),
    entry("ALRT", &[], NE, CommandScope::Global, NO_CLASSES),
    entry("PRED", &[], NE, CommandScope::Global, NO_CLASSES),
    // 7. SQuant & AI Cockpit (19)
    entry("QNT", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("WIDGETS", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("NASK", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("MATRIX", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("KPI_EXT", &[], SQ, CommandScope::Security, EQ_ONLY),
    entry("MCP", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("PORT", &["PRTU"], SQ, CommandScope::Global, NO_CLASSES),
    entry("JRNL", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("ALOC", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("VTGT", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("PLAN", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("LOOK", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("RMSI", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("RMST", &[], SQ, CommandScope::Security, EQ_ONLY),
    entry("UDF", &[], SQ, CommandScope::Either, EQ_ONLY),
    entry("AIOD", &[], SQ, CommandScope::Security, EQ_ONLY),
    entry("BRIEF", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("WATCH", &[], SQ, CommandScope::Global, NO_CLASSES),
    entry("RPT", &[], SQ, CommandScope::Either, EQ_ONLY),
];

/// Returns the full catalog.
#[must_use]
pub fn catalog() -> &'static [CommandDescriptor] {
    &CANONICAL_COMMANDS
}

/// Resolves a canonical code or a documented alias (case-insensitive) to its descriptor.
#[must_use]
pub fn resolve(code_or_alias: &str) -> Option<&'static CommandDescriptor> {
    CANONICAL_COMMANDS.iter().find(|cmd| {
        cmd.code.eq_ignore_ascii_case(code_or_alias)
            || cmd
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(code_or_alias))
    })
}

/// Number of catalog entries in `domain`.
#[must_use]
pub fn count_in_domain(domain: Domain) -> usize {
    CANONICAL_COMMANDS
        .iter()
        .filter(|cmd| cmd.domain == domain)
        .count()
}

/// Maximum accepted command-bar input length in bytes.
pub const MAX_INPUT_LEN: usize = 512;
const MAX_TOKENS: usize = 8;

/// Prefix of an AI Copilot query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopilotPrefix {
    /// `?` free-form question.
    Question,
    /// `/` slash instruction.
    Slash,
}

/// Result of parsing one line of command-bar input.
#[derive(Debug, Clone, PartialEq)]
pub enum ParsedCommand {
    /// `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]`
    Security {
        symbol: String,
        exchange: Option<String>,
        asset_class: Option<AssetClass>,
        command: &'static CommandDescriptor,
        /// The command token exactly as typed, ASCII upper-cased, alias preserved
        /// (TS parity: `invokedCode`). `AAPL OWN` → `command.code == "HDS"`, `"OWN"` here.
        invoked_code: String,
        modifier: Option<String>,
    },
    /// Global no-ticker command with an optional modifier.
    Global {
        command: &'static CommandDescriptor,
        /// The command token exactly as typed, ASCII upper-cased, alias preserved.
        invoked_code: String,
        modifier: Option<String>,
    },
    /// SQuant `.CMD` widget command (name upper-cased, arguments verbatim).
    Dot { name: String, args: Vec<String> },
    /// AI Copilot query (`?...` or `/...`), text verbatim after the prefix.
    Copilot {
        prefix: CopilotPrefix,
        query: String,
    },
}

fn parse_err<T>(msg: impl Into<String>) -> Result<T, CoreError> {
    Err(CoreError::CommandParse(msg.into()))
}

fn valid_symbol(tok: &str) -> bool {
    let first_ok = tok
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'^');
    first_ok
        && tok.len() <= 24
        && tok.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'^' | b'=' | b'&')
        })
}

fn valid_exchange(tok: &str) -> bool {
    !tok.is_empty() && tok.len() <= 6 && tok.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn modifier_after(tokens: &[&str], command_idx: usize) -> Result<Option<String>, CoreError> {
    match &tokens[command_idx + 1..] {
        [] => Ok(None),
        [one] => Ok(Some(one.to_ascii_uppercase())),
        _ => parse_err("at most one modifier is allowed after the command"),
    }
}

/// Parses command-bar input (case-insensitive for symbols/commands).
///
/// Supported forms: `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]`, global
/// commands (`MOST`, `WEI`, ...), dot-commands (`.VOLARB`) and Copilot queries
/// (`?...`, `/...`). A bare token that is itself a global command code is read as that
/// command; the first token is the only one inspected for that, so a ticker equal to
/// a global code is not addressable as a bare first token.
pub fn parse_command_input(input: &str) -> Result<ParsedCommand, CoreError> {
    let input = input.trim();
    if input.is_empty() {
        return parse_err("empty input");
    }
    if input.len() > MAX_INPUT_LEN {
        return parse_err(format!("input longer than {MAX_INPUT_LEN} bytes"));
    }
    if let Some(rest) = input.strip_prefix('?') {
        return copilot(CopilotPrefix::Question, rest);
    }
    if let Some(rest) = input.strip_prefix('/') {
        return copilot(CopilotPrefix::Slash, rest);
    }
    if let Some(rest) = input.strip_prefix('.') {
        return dot_command(rest);
    }

    let mut buf = [""; MAX_TOKENS];
    let mut n = 0;
    for tok in input.split_ascii_whitespace() {
        let Some(slot) = buf.get_mut(n) else {
            return parse_err(format!("more than {MAX_TOKENS} tokens"));
        };
        *slot = tok;
        n += 1;
    }
    let tokens = &buf[..n];
    let first = tokens[0];

    if let Some(command) = resolve(first) {
        match command.scope {
            CommandScope::Global | CommandScope::Either => {
                return Ok(ParsedCommand::Global {
                    command,
                    invoked_code: first.to_ascii_uppercase(),
                    modifier: modifier_after(tokens, 0)?,
                });
            }
            CommandScope::Security if n == 1 => {
                return parse_err(format!(
                    "command {} requires a symbol: `<SYMBOL> {}`",
                    command.code, command.code
                ));
            }
            CommandScope::Security => {}
        }
    }

    if !valid_symbol(first) {
        return parse_err(format!("invalid symbol `{first}`"));
    }
    let mut exchange = None;
    let mut asset_class = None;
    let mut i = 1;
    while i < n {
        let tok = tokens[i];
        if asset_class.is_none() {
            if let Some(ac) = AssetClass::from_code(tok) {
                if tokens
                    .get(i + 1)
                    .is_some_and(|next| resolve(next).is_some())
                {
                    asset_class = Some(ac);
                    i += 1;
                    continue;
                }
            }
        }
        if let Some(command) = resolve(tok) {
            if command.scope == CommandScope::Global {
                return parse_err(format!("command {} does not take a symbol", command.code));
            }
            if let Some(ac) = asset_class {
                if !command.asset_classes.is_empty() && !command.asset_classes.contains(&ac) {
                    return parse_err(format!(
                        "command {} does not apply to asset class {ac}",
                        command.code
                    ));
                }
            }
            return Ok(ParsedCommand::Security {
                symbol: first.to_ascii_uppercase(),
                exchange,
                asset_class,
                command,
                invoked_code: tok.to_ascii_uppercase(),
                modifier: modifier_after(tokens, i)?,
            });
        }
        if exchange.is_none() && asset_class.is_none() && valid_exchange(tok) {
            exchange = Some(tok.to_ascii_uppercase());
            i += 1;
            continue;
        }
        return parse_err(format!("unrecognized token `{tok}`"));
    }
    parse_err(format!("missing command after `{first}`"))
}

fn copilot(prefix: CopilotPrefix, rest: &str) -> Result<ParsedCommand, CoreError> {
    let query = rest.trim();
    if query.is_empty() {
        return parse_err("empty copilot query");
    }
    Ok(ParsedCommand::Copilot {
        prefix,
        query: query.to_owned(),
    })
}

fn dot_command(rest: &str) -> Result<ParsedCommand, CoreError> {
    if rest.starts_with(char::is_whitespace) {
        return parse_err("dot-command name must follow `.` directly");
    }
    let mut parts = rest.split_ascii_whitespace();
    let name = parts.next().unwrap_or_default();
    let ok = !name.is_empty()
        && name.len() <= 48
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !ok {
        return parse_err(format!("invalid dot-command name `{name}`"));
    }
    Ok(ParsedCommand::Dot {
        name: name.to_ascii_uppercase(),
        args: parts.map(str::to_owned).collect(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_has_exactly_219_unique_canonical_commands() {
        assert_eq!(CANONICAL_COMMANDS.len(), 219);
        let codes: HashSet<&str> = CANONICAL_COMMANDS.iter().map(|cmd| cmd.code).collect();
        assert_eq!(codes.len(), 219, "duplicate canonical command codes");
    }

    #[test]
    fn domain_counts_match_canonical_split() {
        let counts: Vec<usize> = Domain::ALL.iter().map(|d| count_in_domain(*d)).collect();
        assert_eq!(counts, vec![23, 44, 34, 50, 29, 20, 19]);
        assert_eq!(counts.iter().sum::<usize>(), COMMAND_COUNT);
    }

    #[test]
    fn catalog_is_grouped_in_canonical_domain_order() {
        let mut seen = Vec::new();
        for cmd in &CANONICAL_COMMANDS {
            if seen.last() != Some(&cmd.domain) {
                seen.push(cmd.domain);
            }
        }
        assert_eq!(seen, Domain::ALL.to_vec());
    }

    #[test]
    fn every_command_status_comes_from_the_table() {
        for cmd in &CANONICAL_COMMANDS {
            assert_eq!(
                cmd.status,
                crate::command_status::status_of(cmd.code),
                "{}",
                cmd.code
            );
        }
        let promoted = |code: &str| {
            crate::command_status::PROMOTIONS
                .iter()
                .any(|(c, _)| *c == code)
        };
        assert!(CANONICAL_COMMANDS
            .iter()
            .filter(|cmd| !promoted(cmd.code))
            .all(|cmd| cmd.status == CommandStatus::Planned));
    }

    #[test]
    fn aliases_never_collide_with_codes_or_each_other() {
        let mut names = HashSet::new();
        for cmd in &CANONICAL_COMMANDS {
            assert!(names.insert(cmd.code), "collision on {}", cmd.code);
            for alias in cmd.aliases {
                assert!(names.insert(*alias), "collision on alias {alias}");
            }
        }
    }

    #[test]
    fn resolve_handles_codes_and_aliases() {
        assert_eq!(resolve("des").map(|c| c.code), Some("DES"));
        assert_eq!(resolve("OWN").map(|c| c.code), Some("HDS"));
        assert_eq!(resolve("fxg").map(|c| c.code), Some("FX"));
        assert_eq!(resolve("PRTU").map(|c| c.code), Some("PORT"));
        assert!(resolve("NOPE").is_none());
    }

    #[test]
    fn status_strings_are_canonical() {
        assert_eq!(CommandStatus::Planned.as_str(), "Planned");
        assert_eq!(CommandStatus::BlockedByKey.as_str(), "BlockedByKey");
        assert_eq!(
            Domain::DerivativesFxCryptoPerps.name(),
            "Derivatives, FX & Crypto/Perps"
        );
        assert_eq!(Domain::SQuantAiCockpit.name(), "SQuant & AI Cockpit");
        assert_eq!(Domain::SQuantAiCockpit.ident(), "SQuantAiCockpit");
    }

    fn sec(
        input: &str,
    ) -> (
        String,
        Option<String>,
        Option<AssetClass>,
        &'static str,
        Option<String>,
    ) {
        match parse_command_input(input) {
            Ok(ParsedCommand::Security {
                symbol,
                exchange,
                asset_class,
                command,
                modifier,
                ..
            }) => (symbol, exchange, asset_class, command.code, modifier),
            other => panic!("{input:?} -> {other:?}"),
        }
    }

    fn global(input: &str) -> (&'static str, Option<String>) {
        match parse_command_input(input) {
            Ok(ParsedCommand::Global {
                command, modifier, ..
            }) => (command.code, modifier),
            other => panic!("{input:?} -> {other:?}"),
        }
    }

    #[test]
    fn parses_symbol_exchange_class_command() {
        assert_eq!(
            sec("SMFT3 B3 EQ DES"),
            (
                "SMFT3".into(),
                Some("B3".into()),
                Some(AssetClass::Eq),
                "DES",
                None
            )
        );
        assert_eq!(
            sec("NVDA G 5Y"),
            ("NVDA".into(), None, None, "G", Some("5Y".into()))
        );
        assert_eq!(
            sec("BTC PERP HYPE"),
            ("BTC".into(), None, Some(AssetClass::Perp), "HYPE", None)
        );
        assert_eq!(
            sec("US10Y BND GC"),
            ("US10Y".into(), None, Some(AssetClass::Bnd), "GC", None)
        );
        assert_eq!(
            sec("  smft3   b3  eq  des  "),
            (
                "SMFT3".into(),
                Some("B3".into()),
                Some(AssetClass::Eq),
                "DES",
                None
            ),
            "case-insensitive, whitespace-tolerant"
        );
        assert_eq!(
            sec("AAPL US EQ G 5y"),
            (
                "AAPL".into(),
                Some("US".into()),
                Some(AssetClass::Eq),
                "G",
                Some("5Y".into())
            )
        );
        assert_eq!(sec("BRK.B DES"), ("BRK.B".into(), None, None, "DES", None));
    }

    #[test]
    fn alias_after_symbol_resolves_to_canonical_code() {
        assert_eq!(sec("PETR4 B3 OWN").3, "HDS");
        // `PERP` is both an asset class and an alias: alone it is the command alias.
        assert_eq!(sec("BTC PERP").3, "HYPE");
    }

    #[test]
    fn parses_global_commands() {
        for code in [
            "MOST", "WEI", "TOP", "MECO", "POLY", "KALSHI", "HELP", "ENT",
        ] {
            assert_eq!(global(code), (code, None), "{code}");
            assert_eq!(global(&code.to_lowercase()), (code, None));
        }
        assert_eq!(global("ECO"), ("MECO", None));
        assert_eq!(global("MOST us"), ("MOST", Some("US".into())));
    }

    #[test]
    fn invoked_code_preserves_the_typed_alias() {
        match parse_command_input("AAPL OWN") {
            Ok(ParsedCommand::Security {
                command,
                invoked_code,
                ..
            }) => {
                assert_eq!(command.code, "HDS");
                assert_eq!(invoked_code, "OWN");
            }
            other => panic!("{other:?}"),
        }
        match parse_command_input("most") {
            Ok(ParsedCommand::Global {
                command,
                invoked_code,
                ..
            }) => {
                assert_eq!(command.code, "MOST");
                assert_eq!(invoked_code, "MOST");
            }
            other => panic!("{other:?}"),
        }
        match parse_command_input("eco us") {
            Ok(ParsedCommand::Global {
                command,
                invoked_code,
                modifier,
            }) => {
                assert_eq!(command.code, "MECO");
                assert_eq!(invoked_code, "ECO");
                assert_eq!(modifier.as_deref(), Some("US"));
            }
            other => panic!("{other:?}"),
        }
        match parse_command_input("nvda gip5 5y") {
            Ok(ParsedCommand::Security {
                command,
                invoked_code,
                ..
            }) => {
                assert_eq!(command.code, "GIP");
                assert_eq!(invoked_code, "GIP5");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_dot_commands() {
        assert_eq!(
            parse_command_input(".VOLARB"),
            Ok(ParsedCommand::Dot {
                name: "VOLARB".into(),
                args: vec![]
            })
        );
        assert_eq!(
            parse_command_input(".smft_kpi PETR4 2024"),
            Ok(ParsedCommand::Dot {
                name: "SMFT_KPI".into(),
                args: vec!["PETR4".into(), "2024".into()]
            })
        );
    }

    #[test]
    fn parses_copilot_prefixes() {
        assert_eq!(
            parse_command_input("?why did NVDA gap up"),
            Ok(ParsedCommand::Copilot {
                prefix: CopilotPrefix::Question,
                query: "why did NVDA gap up".into()
            })
        );
        assert_eq!(
            parse_command_input("/summarize PETR4"),
            Ok(ParsedCommand::Copilot {
                prefix: CopilotPrefix::Slash,
                query: "summarize PETR4".into()
            })
        );
    }

    #[test]
    fn rejects_malformed_input() {
        let long = "A".repeat(MAX_INPUT_LEN + 1);
        let many = "A B C D E F G H I";
        for bad in [
            "",
            "   ",
            "?",
            "/",
            "?   ",
            ".",
            ". VOLARB",
            ".BAD-NAME",
            "DES",
            "AAPL",
            "AAPL FOO!",
            "AAPL B3 EQ",
            "AAPL EQ",
            "AAPL DES 1Y 2Y",
            "AAPL HELP",
            "$$$ DES",
            "BTC EQ HYPE",
            "AAPL WEI",
            "HELP 1 2",
            &long,
            many,
        ] {
            assert!(
                matches!(parse_command_input(bad), Err(CoreError::CommandParse(_))),
                "{bad:?} must fail, got {:?}",
                parse_command_input(bad)
            );
        }
    }

    #[test]
    fn catalog_has_thirteen_aliases_and_scopes_are_consistent() {
        let aliases: Vec<&str> = CANONICAL_COMMANDS
            .iter()
            .flat_map(|c| c.aliases.iter().copied())
            .collect();
        assert_eq!(aliases.len(), 13);
        for expected in [
            "OWN", "DIV", "GIP5", "MOV", "HMAP", "ECO", "VOMON", "FXIP", "FXG", "CO", "PERP",
            "CALL", "PRTU",
        ] {
            assert!(aliases.contains(&expected), "{expected}");
        }
        for cmd in &CANONICAL_COMMANDS {
            if cmd.scope == CommandScope::Global {
                assert!(
                    cmd.asset_classes.is_empty(),
                    "{} global but class-scoped",
                    cmd.code
                );
            } else {
                assert!(
                    !cmd.asset_classes.is_empty(),
                    "{} needs asset classes",
                    cmd.code
                );
            }
        }
        for g in [
            "MOST", "WEI", "TOP", "MECO", "POLY", "KALSHI", "HELP", "ENT",
        ] {
            assert_eq!(
                resolve(g).map(|c| c.scope),
                Some(CommandScope::Global),
                "{g}"
            );
        }
    }
}
