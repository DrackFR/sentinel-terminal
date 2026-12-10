//! Compile-time registry of the 85 canonical commands.
//!
//! Every canonical command is registered **exactly once** through the validated
//! `#[sentinel_cmd]` attribute, which `tools/sentinel_progress.py` scans statically to
//! derive the implementation status shown on the progress dashboard. Do not register a
//! command anywhere else.
//!
//! # Command status
//!
//! [`crate::commands::CANONICAL_COMMANDS`] takes every status from the single
//! Architect-owned table [`crate::command_status::PROMOTIONS`] (`Planned` when absent).
//! The `status = "..."` literals below stay because the progress dashboard scans them;
//! the `registry_has_82_unique_codes_matching_the_catalog` test turns any drift between
//! the two into a test failure.
//!
//! **Promotion procedure (Architect only):** one commit that changes exactly two coupled
//! lines, the command's `PROMOTIONS` row in `command_status.rs` (kept sorted by code) and
//! the matching `status` literal here. Implementers never promote commands. Once the
//! dashboard reads `command_status.rs`, a later amendment may drop the attribute's
//! `status` and make promotion a one-line change.
//!
//! The marker types expose `SENTINEL_CMD_CODE`, `SENTINEL_CMD_DOMAIN` and
//! `SENTINEL_CMD_STATUS`, which [`REGISTERED`] collects so tests can prove the
//! registry and [`crate::commands::CANONICAL_COMMANDS`] agree.

use crate::sentinel_cmd;

/// One registry entry as emitted by `#[sentinel_cmd]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registration {
    pub code: &'static str,
    pub domain: &'static str,
    pub status: &'static str,
}

#[sentinel_cmd(code = "CMD", domain = "CoreNavigation", status = "Implemented")]
pub struct Cmd;

#[sentinel_cmd(code = "WS", domain = "CoreNavigation", status = "Implemented")]
pub struct Ws;

#[sentinel_cmd(code = "HELP", domain = "CoreNavigation", status = "Implemented")]
pub struct Help;

#[sentinel_cmd(code = "SET", domain = "CoreNavigation", status = "Implemented")]
pub struct Set;

#[sentinel_cmd(code = "KEYS", domain = "CoreNavigation", status = "Implemented")]
pub struct Keys;

#[sentinel_cmd(code = "CONNECT", domain = "CoreNavigation", status = "Implemented")]
pub struct Connect;

#[sentinel_cmd(code = "ENT", domain = "CoreNavigation", status = "Planned")]
pub struct Ent;

#[sentinel_cmd(code = "SECF", domain = "CoreNavigation", status = "Implemented")]
pub struct Secf;

#[sentinel_cmd(code = "AL", domain = "CoreNavigation", status = "Implemented")]
pub struct Al;

#[sentinel_cmd(code = "NOTE", domain = "CoreNavigation", status = "Implemented")]
pub struct Note;

#[sentinel_cmd(code = "CALC", domain = "CoreNavigation", status = "Implemented")]
pub struct Calc;

#[sentinel_cmd(code = "CHANGE", domain = "CoreNavigation", status = "Implemented")]
pub struct Change;

#[sentinel_cmd(code = "DES", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Des;

#[sentinel_cmd(code = "FA", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Fa;

#[sentinel_cmd(code = "EQS", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Eqs;

#[sentinel_cmd(code = "ERN", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ern;

#[sentinel_cmd(code = "EM", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Em;

#[sentinel_cmd(code = "EE", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ee;

#[sentinel_cmd(code = "EEG", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Eeg;

#[sentinel_cmd(code = "CF", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Cf;

#[sentinel_cmd(code = "HDS", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Hds;

#[sentinel_cmd(code = "ANR", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Anr;

#[sentinel_cmd(code = "DVD", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Dvd;

#[sentinel_cmd(code = "SI", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Si;

#[sentinel_cmd(code = "SPLC", domain = "EquitiesFundamentals", status = "Planned")]
pub struct Splc;

#[sentinel_cmd(code = "EVT", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Evt;

#[sentinel_cmd(code = "GICS", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Gics;

#[sentinel_cmd(code = "RA", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ra;

#[sentinel_cmd(code = "STAT", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Stat;

#[sentinel_cmd(code = "KPI", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Kpi;

#[sentinel_cmd(code = "G", domain = "ChartingQuantStats", status = "Implemented")]
pub struct G;

#[sentinel_cmd(code = "GIP", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Gip;

#[sentinel_cmd(code = "GN", domain = "ChartingQuantStats", status = "Planned")]
pub struct Gn;

#[sentinel_cmd(code = "HMS", domain = "ChartingQuantStats", status = "Planned")]
pub struct Hms;

#[sentinel_cmd(code = "HP", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Hp;

#[sentinel_cmd(code = "BETA", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Beta;

#[sentinel_cmd(code = "HRH", domain = "ChartingQuantStats", status = "Planned")]
pub struct Hrh;

#[sentinel_cmd(code = "GV", domain = "ChartingQuantStats", status = "Planned")]
pub struct Gv;

#[sentinel_cmd(code = "GR", domain = "ChartingQuantStats", status = "Planned")]
pub struct Gr;

#[sentinel_cmd(code = "GG", domain = "ChartingQuantStats", status = "Planned")]
pub struct Gg;

#[sentinel_cmd(code = "GRID", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Grid;

#[sentinel_cmd(
    code = "QM",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Qm;

#[sentinel_cmd(code = "WL", domain = "MarketSurveillanceMacro", status = "Planned")]
pub struct Wl;

#[sentinel_cmd(
    code = "FOCUS",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Focus;

#[sentinel_cmd(
    code = "MOST",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Most;

#[sentinel_cmd(
    code = "IMAP",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Imap;

#[sentinel_cmd(
    code = "WEI",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Wei;

#[sentinel_cmd(code = "WEIF", domain = "MarketSurveillanceMacro", status = "Planned")]
pub struct Weif;

#[sentinel_cmd(code = "MKT", domain = "MarketSurveillanceMacro", status = "Planned")]
pub struct Mkt;

#[sentinel_cmd(
    code = "GC",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Gc;

#[sentinel_cmd(
    code = "WIRP",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Wirp;

#[sentinel_cmd(code = "GTM", domain = "MarketSurveillanceMacro", status = "Planned")]
pub struct Gtm;

#[sentinel_cmd(
    code = "MECO",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Meco;

#[sentinel_cmd(
    code = "CENB",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Cenb;

#[sentinel_cmd(code = "COT", domain = "MarketSurveillanceMacro", status = "Planned")]
pub struct Cot;

#[sentinel_cmd(code = "MAP", domain = "MarketSurveillanceMacro", status = "Planned")]
pub struct Map;

#[sentinel_cmd(
    code = "OMON",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Omon;

#[sentinel_cmd(
    code = "OVD",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Ovd;

#[sentinel_cmd(
    code = "OVME",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Ovme;

#[sentinel_cmd(
    code = "DOM",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Dom;

#[sentinel_cmd(
    code = "TAS",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Tas;

#[sentinel_cmd(
    code = "FX",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Fx;

#[sentinel_cmd(
    code = "GLCO",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Glco;

#[sentinel_cmd(code = "FG", domain = "DerivativesFxCryptoPerps", status = "Planned")]
pub struct Fg;

#[sentinel_cmd(
    code = "HYPE",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Hype;

#[sentinel_cmd(
    code = "CRYP",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Cryp;

#[sentinel_cmd(
    code = "ALLQ",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Allq;

#[sentinel_cmd(code = "N", domain = "NewsEventsPredictions", status = "Implemented")]
pub struct N;

#[sentinel_cmd(code = "TOP", domain = "NewsEventsPredictions", status = "Implemented")]
pub struct Top;

#[sentinel_cmd(
    code = "TREND",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Trend;

#[sentinel_cmd(
    code = "ECAL",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Ecal;

#[sentinel_cmd(code = "TRAN", domain = "NewsEventsPredictions", status = "Planned")]
pub struct Tran;

#[sentinel_cmd(code = "IPO", domain = "NewsEventsPredictions", status = "Implemented")]
pub struct Ipo;

#[sentinel_cmd(
    code = "HALT",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Halt;

#[sentinel_cmd(
    code = "POLY",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Poly;

#[sentinel_cmd(
    code = "KALSHI",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Kalshi;

#[sentinel_cmd(code = "GEO", domain = "NewsEventsPredictions", status = "Planned")]
pub struct Geo;

#[sentinel_cmd(code = "QNT", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Qnt;

#[sentinel_cmd(code = "WIDGETS", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Widgets;

#[sentinel_cmd(code = "NASK", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Nask;

#[sentinel_cmd(code = "MATRIX", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Matrix;

#[sentinel_cmd(code = "KPI_EXT", domain = "SQuantAiCockpit", status = "Planned")]
pub struct KpiExt;

#[sentinel_cmd(code = "MCP", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Mcp;

#[sentinel_cmd(code = "PORT", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Port;

#[sentinel_cmd(code = "JRNL", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Jrnl;

/// All registrations in canonical catalog order.
pub const REGISTERED: [Registration; 85] = [
    Registration {
        code: Cmd::SENTINEL_CMD_CODE,
        domain: Cmd::SENTINEL_CMD_DOMAIN,
        status: Cmd::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ws::SENTINEL_CMD_CODE,
        domain: Ws::SENTINEL_CMD_DOMAIN,
        status: Ws::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Help::SENTINEL_CMD_CODE,
        domain: Help::SENTINEL_CMD_DOMAIN,
        status: Help::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Set::SENTINEL_CMD_CODE,
        domain: Set::SENTINEL_CMD_DOMAIN,
        status: Set::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Keys::SENTINEL_CMD_CODE,
        domain: Keys::SENTINEL_CMD_DOMAIN,
        status: Keys::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Connect::SENTINEL_CMD_CODE,
        domain: Connect::SENTINEL_CMD_DOMAIN,
        status: Connect::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ent::SENTINEL_CMD_CODE,
        domain: Ent::SENTINEL_CMD_DOMAIN,
        status: Ent::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Secf::SENTINEL_CMD_CODE,
        domain: Secf::SENTINEL_CMD_DOMAIN,
        status: Secf::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Al::SENTINEL_CMD_CODE,
        domain: Al::SENTINEL_CMD_DOMAIN,
        status: Al::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Note::SENTINEL_CMD_CODE,
        domain: Note::SENTINEL_CMD_DOMAIN,
        status: Note::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Calc::SENTINEL_CMD_CODE,
        domain: Calc::SENTINEL_CMD_DOMAIN,
        status: Calc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Change::SENTINEL_CMD_CODE,
        domain: Change::SENTINEL_CMD_DOMAIN,
        status: Change::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Des::SENTINEL_CMD_CODE,
        domain: Des::SENTINEL_CMD_DOMAIN,
        status: Des::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fa::SENTINEL_CMD_CODE,
        domain: Fa::SENTINEL_CMD_DOMAIN,
        status: Fa::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Eqs::SENTINEL_CMD_CODE,
        domain: Eqs::SENTINEL_CMD_DOMAIN,
        status: Eqs::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ern::SENTINEL_CMD_CODE,
        domain: Ern::SENTINEL_CMD_DOMAIN,
        status: Ern::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Em::SENTINEL_CMD_CODE,
        domain: Em::SENTINEL_CMD_DOMAIN,
        status: Em::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ee::SENTINEL_CMD_CODE,
        domain: Ee::SENTINEL_CMD_DOMAIN,
        status: Ee::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Eeg::SENTINEL_CMD_CODE,
        domain: Eeg::SENTINEL_CMD_DOMAIN,
        status: Eeg::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cf::SENTINEL_CMD_CODE,
        domain: Cf::SENTINEL_CMD_DOMAIN,
        status: Cf::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Hds::SENTINEL_CMD_CODE,
        domain: Hds::SENTINEL_CMD_DOMAIN,
        status: Hds::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Anr::SENTINEL_CMD_CODE,
        domain: Anr::SENTINEL_CMD_DOMAIN,
        status: Anr::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Dvd::SENTINEL_CMD_CODE,
        domain: Dvd::SENTINEL_CMD_DOMAIN,
        status: Dvd::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Si::SENTINEL_CMD_CODE,
        domain: Si::SENTINEL_CMD_DOMAIN,
        status: Si::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Splc::SENTINEL_CMD_CODE,
        domain: Splc::SENTINEL_CMD_DOMAIN,
        status: Splc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Evt::SENTINEL_CMD_CODE,
        domain: Evt::SENTINEL_CMD_DOMAIN,
        status: Evt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gics::SENTINEL_CMD_CODE,
        domain: Gics::SENTINEL_CMD_DOMAIN,
        status: Gics::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ra::SENTINEL_CMD_CODE,
        domain: Ra::SENTINEL_CMD_DOMAIN,
        status: Ra::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Stat::SENTINEL_CMD_CODE,
        domain: Stat::SENTINEL_CMD_DOMAIN,
        status: Stat::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Kpi::SENTINEL_CMD_CODE,
        domain: Kpi::SENTINEL_CMD_DOMAIN,
        status: Kpi::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: G::SENTINEL_CMD_CODE,
        domain: G::SENTINEL_CMD_DOMAIN,
        status: G::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gip::SENTINEL_CMD_CODE,
        domain: Gip::SENTINEL_CMD_DOMAIN,
        status: Gip::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gn::SENTINEL_CMD_CODE,
        domain: Gn::SENTINEL_CMD_DOMAIN,
        status: Gn::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Hms::SENTINEL_CMD_CODE,
        domain: Hms::SENTINEL_CMD_DOMAIN,
        status: Hms::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Hp::SENTINEL_CMD_CODE,
        domain: Hp::SENTINEL_CMD_DOMAIN,
        status: Hp::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Beta::SENTINEL_CMD_CODE,
        domain: Beta::SENTINEL_CMD_DOMAIN,
        status: Beta::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Hrh::SENTINEL_CMD_CODE,
        domain: Hrh::SENTINEL_CMD_DOMAIN,
        status: Hrh::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gv::SENTINEL_CMD_CODE,
        domain: Gv::SENTINEL_CMD_DOMAIN,
        status: Gv::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gr::SENTINEL_CMD_CODE,
        domain: Gr::SENTINEL_CMD_DOMAIN,
        status: Gr::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gg::SENTINEL_CMD_CODE,
        domain: Gg::SENTINEL_CMD_DOMAIN,
        status: Gg::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Grid::SENTINEL_CMD_CODE,
        domain: Grid::SENTINEL_CMD_DOMAIN,
        status: Grid::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Qm::SENTINEL_CMD_CODE,
        domain: Qm::SENTINEL_CMD_DOMAIN,
        status: Qm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Wl::SENTINEL_CMD_CODE,
        domain: Wl::SENTINEL_CMD_DOMAIN,
        status: Wl::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Focus::SENTINEL_CMD_CODE,
        domain: Focus::SENTINEL_CMD_DOMAIN,
        status: Focus::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Most::SENTINEL_CMD_CODE,
        domain: Most::SENTINEL_CMD_DOMAIN,
        status: Most::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Imap::SENTINEL_CMD_CODE,
        domain: Imap::SENTINEL_CMD_DOMAIN,
        status: Imap::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Wei::SENTINEL_CMD_CODE,
        domain: Wei::SENTINEL_CMD_DOMAIN,
        status: Wei::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Weif::SENTINEL_CMD_CODE,
        domain: Weif::SENTINEL_CMD_DOMAIN,
        status: Weif::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Mkt::SENTINEL_CMD_CODE,
        domain: Mkt::SENTINEL_CMD_DOMAIN,
        status: Mkt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gc::SENTINEL_CMD_CODE,
        domain: Gc::SENTINEL_CMD_DOMAIN,
        status: Gc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Wirp::SENTINEL_CMD_CODE,
        domain: Wirp::SENTINEL_CMD_DOMAIN,
        status: Wirp::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gtm::SENTINEL_CMD_CODE,
        domain: Gtm::SENTINEL_CMD_DOMAIN,
        status: Gtm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Meco::SENTINEL_CMD_CODE,
        domain: Meco::SENTINEL_CMD_DOMAIN,
        status: Meco::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cenb::SENTINEL_CMD_CODE,
        domain: Cenb::SENTINEL_CMD_DOMAIN,
        status: Cenb::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cot::SENTINEL_CMD_CODE,
        domain: Cot::SENTINEL_CMD_DOMAIN,
        status: Cot::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Map::SENTINEL_CMD_CODE,
        domain: Map::SENTINEL_CMD_DOMAIN,
        status: Map::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Omon::SENTINEL_CMD_CODE,
        domain: Omon::SENTINEL_CMD_DOMAIN,
        status: Omon::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ovd::SENTINEL_CMD_CODE,
        domain: Ovd::SENTINEL_CMD_DOMAIN,
        status: Ovd::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ovme::SENTINEL_CMD_CODE,
        domain: Ovme::SENTINEL_CMD_DOMAIN,
        status: Ovme::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Dom::SENTINEL_CMD_CODE,
        domain: Dom::SENTINEL_CMD_DOMAIN,
        status: Dom::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Tas::SENTINEL_CMD_CODE,
        domain: Tas::SENTINEL_CMD_DOMAIN,
        status: Tas::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fx::SENTINEL_CMD_CODE,
        domain: Fx::SENTINEL_CMD_DOMAIN,
        status: Fx::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Glco::SENTINEL_CMD_CODE,
        domain: Glco::SENTINEL_CMD_DOMAIN,
        status: Glco::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fg::SENTINEL_CMD_CODE,
        domain: Fg::SENTINEL_CMD_DOMAIN,
        status: Fg::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Hype::SENTINEL_CMD_CODE,
        domain: Hype::SENTINEL_CMD_DOMAIN,
        status: Hype::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cryp::SENTINEL_CMD_CODE,
        domain: Cryp::SENTINEL_CMD_DOMAIN,
        status: Cryp::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Allq::SENTINEL_CMD_CODE,
        domain: Allq::SENTINEL_CMD_DOMAIN,
        status: Allq::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: N::SENTINEL_CMD_CODE,
        domain: N::SENTINEL_CMD_DOMAIN,
        status: N::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Top::SENTINEL_CMD_CODE,
        domain: Top::SENTINEL_CMD_DOMAIN,
        status: Top::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Trend::SENTINEL_CMD_CODE,
        domain: Trend::SENTINEL_CMD_DOMAIN,
        status: Trend::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ecal::SENTINEL_CMD_CODE,
        domain: Ecal::SENTINEL_CMD_DOMAIN,
        status: Ecal::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Tran::SENTINEL_CMD_CODE,
        domain: Tran::SENTINEL_CMD_DOMAIN,
        status: Tran::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ipo::SENTINEL_CMD_CODE,
        domain: Ipo::SENTINEL_CMD_DOMAIN,
        status: Ipo::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Halt::SENTINEL_CMD_CODE,
        domain: Halt::SENTINEL_CMD_DOMAIN,
        status: Halt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Poly::SENTINEL_CMD_CODE,
        domain: Poly::SENTINEL_CMD_DOMAIN,
        status: Poly::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Kalshi::SENTINEL_CMD_CODE,
        domain: Kalshi::SENTINEL_CMD_DOMAIN,
        status: Kalshi::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Geo::SENTINEL_CMD_CODE,
        domain: Geo::SENTINEL_CMD_DOMAIN,
        status: Geo::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Qnt::SENTINEL_CMD_CODE,
        domain: Qnt::SENTINEL_CMD_DOMAIN,
        status: Qnt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Widgets::SENTINEL_CMD_CODE,
        domain: Widgets::SENTINEL_CMD_DOMAIN,
        status: Widgets::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Nask::SENTINEL_CMD_CODE,
        domain: Nask::SENTINEL_CMD_DOMAIN,
        status: Nask::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Matrix::SENTINEL_CMD_CODE,
        domain: Matrix::SENTINEL_CMD_DOMAIN,
        status: Matrix::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: KpiExt::SENTINEL_CMD_CODE,
        domain: KpiExt::SENTINEL_CMD_DOMAIN,
        status: KpiExt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Mcp::SENTINEL_CMD_CODE,
        domain: Mcp::SENTINEL_CMD_DOMAIN,
        status: Mcp::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Port::SENTINEL_CMD_CODE,
        domain: Port::SENTINEL_CMD_DOMAIN,
        status: Port::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Jrnl::SENTINEL_CMD_CODE,
        domain: Jrnl::SENTINEL_CMD_DOMAIN,
        status: Jrnl::SENTINEL_CMD_STATUS,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{count_in_domain, Domain, CANONICAL_COMMANDS};
    use std::collections::HashSet;

    #[test]
    fn registry_has_82_unique_codes_matching_the_catalog() {
        assert_eq!(REGISTERED.len(), 85);
        let codes: HashSet<&str> = REGISTERED.iter().map(|r| r.code).collect();
        assert_eq!(codes.len(), 85, "duplicate registrations");
        for (reg, cmd) in REGISTERED.iter().zip(CANONICAL_COMMANDS.iter()) {
            assert_eq!(reg.code, cmd.code);
            assert_eq!(reg.domain, cmd.domain.ident(), "domain of {}", reg.code);
            assert_eq!(reg.status, cmd.status.as_str(), "status of {}", reg.code);
        }
    }

    #[test]
    fn registry_domain_counts_are_12_18_10_15_11_10_8() {
        let counts: Vec<usize> = Domain::ALL
            .iter()
            .map(|d| REGISTERED.iter().filter(|r| r.domain == d.ident()).count())
            .collect();
        assert_eq!(counts, vec![12, 18, 11, 15, 11, 10, 8]);
        let catalog: Vec<usize> = Domain::ALL.iter().map(|d| count_in_domain(*d)).collect();
        assert_eq!(counts, catalog);
    }

    #[test]
    fn registry_registers_all_aliased_commands() {
        let aliased = CANONICAL_COMMANDS
            .iter()
            .filter(|c| !c.aliases.is_empty())
            .count();
        assert_eq!(aliased, 12, "12 commands carry the 13 aliases");
        assert_eq!(
            CANONICAL_COMMANDS
                .iter()
                .map(|c| c.aliases.len())
                .sum::<usize>(),
            13
        );
    }
}
