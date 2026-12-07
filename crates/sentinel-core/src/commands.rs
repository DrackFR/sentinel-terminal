//! Static descriptor catalog of the 82 canonical Sentinel terminal commands.
//!
//! The catalog spans 7 domains (`12 + 18 + 10 + 14 + 10 + 10 + 8 = 82`) and every
//! entry starts in [`CommandStatus::Planned`] (`SPEC-0001`). The same catalog is
//! mirrored by `tools/sentinel_progress.py`, which reconciles it against
//! `sentinel_cmd` registry annotations found in the source tree.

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
    BQuantAiCockpit,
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
        Self::BQuantAiCockpit,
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
            Self::BQuantAiCockpit => "BQuant & AI Cockpit",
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
            Self::BQuantAiCockpit => "BQuantAiCockpit",
        }
    }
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
    /// Current lifecycle state.
    pub status: CommandStatus,
}

const fn planned(
    code: &'static str,
    aliases: &'static [&'static str],
    domain: Domain,
) -> CommandDescriptor {
    CommandDescriptor {
        code,
        aliases,
        domain,
        status: CommandStatus::Planned,
    }
}

use Domain::{
    BQuantAiCockpit as BQ, ChartingQuantStats as CH, CoreNavigation as CN,
    DerivativesFxCryptoPerps as DX, EquitiesFundamentals as EQ, MarketSurveillanceMacro as MS,
    NewsEventsPredictions as NE,
};

/// Total number of canonical commands.
pub const COMMAND_COUNT: usize = 82;

/// The canonical 82-command catalog, grouped by domain in canonical order.
pub const CANONICAL_COMMANDS: [CommandDescriptor; COMMAND_COUNT] = [
    // 1. Core & Navigation (12)
    planned("CMD", &[], CN),
    planned("WS", &[], CN),
    planned("HELP", &[], CN),
    planned("SET", &[], CN),
    planned("KEYS", &[], CN),
    planned("CONNECT", &[], CN),
    planned("ENT", &[], CN),
    planned("SECF", &[], CN),
    planned("AL", &[], CN),
    planned("NOTE", &[], CN),
    planned("CALC", &[], CN),
    planned("CHANGE", &[], CN),
    // 2. Equities & Fundamentals (18)
    planned("DES", &[], EQ),
    planned("FA", &[], EQ),
    planned("EQS", &[], EQ),
    planned("ERN", &[], EQ),
    planned("EM", &[], EQ),
    planned("EE", &[], EQ),
    planned("EEG", &[], EQ),
    planned("CF", &[], EQ),
    planned("HDS", &["OWN"], EQ),
    planned("ANR", &[], EQ),
    planned("DVD", &["DIV"], EQ),
    planned("SI", &[], EQ),
    planned("SPLC", &[], EQ),
    planned("EVT", &[], EQ),
    planned("GICS", &[], EQ),
    planned("RA", &[], EQ),
    planned("STAT", &[], EQ),
    planned("KPI", &[], EQ),
    // 3. Charting & Quant Stats (10)
    planned("G", &[], CH),
    planned("GIP", &["GIP5"], CH),
    planned("GN", &[], CH),
    planned("HMS", &[], CH),
    planned("HP", &[], CH),
    planned("BETA", &[], CH),
    planned("HRH", &[], CH),
    planned("GV", &[], CH),
    planned("GR", &[], CH),
    planned("GG", &[], CH),
    // 4. Market Surveillance & Macro (14)
    planned("QM", &[], MS),
    planned("WL", &[], MS),
    planned("FOCUS", &[], MS),
    planned("MOST", &["MOV"], MS),
    planned("IMAP", &["HMAP"], MS),
    planned("WEI", &[], MS),
    planned("WEIF", &[], MS),
    planned("MKT", &[], MS),
    planned("GC", &[], MS),
    planned("WIRP", &[], MS),
    planned("GTM", &[], MS),
    planned("MECO", &["ECO"], MS),
    planned("COT", &[], MS),
    planned("MAP", &[], MS),
    // 5. Derivatives, FX & Crypto/Perps (10)
    planned("OMON", &["VOMON"], DX),
    planned("OVD", &[], DX),
    planned("OVME", &[], DX),
    planned("DOM", &[], DX),
    planned("TAS", &[], DX),
    planned("FX", &["FXIP", "FXG"], DX),
    planned("GLCO", &["CO"], DX),
    planned("FG", &[], DX),
    planned("HYPE", &["PERP"], DX),
    planned("ALLQ", &[], DX),
    // 6. News, Events & Predictions (10)
    planned("N", &[], NE),
    planned("TOP", &[], NE),
    planned("TREND", &[], NE),
    planned("ECAL", &[], NE),
    planned("TRAN", &["CALL"], NE),
    planned("IPO", &[], NE),
    planned("HALT", &[], NE),
    planned("POLY", &[], NE),
    planned("KALSHI", &[], NE),
    planned("GEO", &[], NE),
    // 7. BQuant & AI Cockpit (8)
    planned("QNT", &[], BQ),
    planned("WIDGETS", &[], BQ),
    planned("NASK", &[], BQ),
    planned("MATRIX", &[], BQ),
    planned("KPI_EXT", &[], BQ),
    planned("MCP", &[], BQ),
    planned("PORT", &["PRTU"], BQ),
    planned("JRNL", &[], BQ),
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
    CANONICAL_COMMANDS.iter().filter(|cmd| cmd.domain == domain).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_has_exactly_82_unique_canonical_commands() {
        assert_eq!(CANONICAL_COMMANDS.len(), 82);
        let codes: HashSet<&str> = CANONICAL_COMMANDS.iter().map(|cmd| cmd.code).collect();
        assert_eq!(codes.len(), 82, "duplicate canonical command codes");
    }

    #[test]
    fn domain_counts_match_canonical_split() {
        let counts: Vec<usize> = Domain::ALL.iter().map(|d| count_in_domain(*d)).collect();
        assert_eq!(counts, vec![12, 18, 10, 14, 10, 10, 8]);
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
    fn every_command_starts_planned() {
        assert!(CANONICAL_COMMANDS
            .iter()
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
        assert_eq!(Domain::DerivativesFxCryptoPerps.name(), "Derivatives, FX & Crypto/Perps");
    }
}
