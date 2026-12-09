//! Single Architect-owned command-status table. Implementers never edit it; after a widget or
//! backend Spec merges, the Architect promotes its commands here in one commit.
use crate::commands::CommandStatus;

/// Commands whose status differs from `Planned`, sorted by code, each code at most once.
/// Empty at SPEC-0011 and after Wave 3 (SPEC-0006/0007 promote nothing). v0.1 live wiring
/// (TECHLEAD-directed, verified in the built app on a Dev profile): `G` draws real daily bars
/// the host synced and persisted; `KEYS` unlocks the host vault and stores a provider key.
/// `DES` is `Stub` (partly live): its price card shows the real last close, and vertical slice 2
/// fills its identity, stats and rail from US filings (EDGAR); it becomes `Implemented` once the
/// B3 (CVM) host path is live too. `FA` (vertical slice 2) shows the issuer's statements from
/// stored filings.
pub const PROMOTIONS: &[(&str, CommandStatus)] = &[
    ("DES", CommandStatus::Stub),
    ("FA", CommandStatus::Implemented),
    ("G", CommandStatus::Implemented),
    ("KEYS", CommandStatus::Implemented),
];

/// Status of a canonical code (`Planned` when absent). Const, allocation-free.
#[must_use]
pub const fn status_of(code: &str) -> CommandStatus {
    lookup(PROMOTIONS, code)
}

/// Linear const lookup of `code` in a promotion table (`Planned` when absent).
const fn lookup(table: &[(&str, CommandStatus)], code: &str) -> CommandStatus {
    let mut i = 0;
    while i < table.len() {
        let (candidate, status) = table[i];
        if bytes_eq(candidate.as_bytes(), code.as_bytes()) {
            return status;
        }
        i += 1;
    }
    CommandStatus::Planned
}

const fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CANONICAL_COMMANDS;
    use crate::registry::REGISTERED;

    #[test]
    fn promotions_are_canonical_unique_sorted_and_never_planned() {
        for window in PROMOTIONS.windows(2) {
            assert!(window[0].0 < window[1].0, "sorted and unique: {window:?}");
        }
        for (code, status) in PROMOTIONS {
            assert!(
                CANONICAL_COMMANDS.iter().any(|c| c.code == *code),
                "{code} is not canonical"
            );
            assert_ne!(
                *status,
                CommandStatus::Planned,
                "{code} promoted to Planned"
            );
        }
    }

    #[test]
    fn promotions_are_the_v01_live_commands() {
        assert_eq!(
            PROMOTIONS,
            &[
                ("DES", CommandStatus::Stub),
                ("FA", CommandStatus::Implemented),
                ("G", CommandStatus::Implemented),
                ("KEYS", CommandStatus::Implemented),
            ]
        );
        assert_eq!(status_of("QM"), CommandStatus::Planned);
    }

    #[test]
    fn registry_attributes_agree_with_the_table() {
        assert_eq!(REGISTERED.len(), 82);
        for reg in &REGISTERED {
            assert_eq!(reg.status, status_of(reg.code).as_str(), "{}", reg.code);
        }
    }

    #[test]
    fn lookup_finds_exact_codes_only() {
        const TABLE: &[(&str, CommandStatus)] = &[
            ("DES", CommandStatus::Implemented),
            ("G", CommandStatus::BackendOnly),
            ("KEYS", CommandStatus::BlockedByKey),
        ];
        assert_eq!(lookup(TABLE, "DES"), CommandStatus::Implemented);
        assert_eq!(lookup(TABLE, "G"), CommandStatus::BackendOnly);
        assert_eq!(lookup(TABLE, "KEYS"), CommandStatus::BlockedByKey);
        assert_eq!(lookup(TABLE, "des"), CommandStatus::Planned);
        assert_eq!(lookup(TABLE, "GG"), CommandStatus::Planned);
        assert_eq!(lookup(TABLE, ""), CommandStatus::Planned);
        assert_eq!(status_of("DES"), CommandStatus::Stub);
        assert_eq!(status_of("GG"), CommandStatus::Planned);
    }
}
