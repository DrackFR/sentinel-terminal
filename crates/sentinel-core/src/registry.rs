//! Compile-time registry of the 219 canonical commands.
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
//! the `registry_has_219_unique_codes_matching_the_catalog` test turns any drift between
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

#[sentinel_cmd(code = "FAV", domain = "CoreNavigation", status = "Implemented")]
pub struct Fav;

#[sentinel_cmd(code = "RTN", domain = "CoreNavigation", status = "Implemented")]
pub struct Rtn;

#[sentinel_cmd(code = "SNAP", domain = "CoreNavigation", status = "Implemented")]
pub struct Snap;

#[sentinel_cmd(code = "CLOCK", domain = "CoreNavigation", status = "Implemented")]
pub struct Clock;

#[sentinel_cmd(code = "IMPORT", domain = "CoreNavigation", status = "Implemented")]
pub struct Import;

#[sentinel_cmd(code = "XL", domain = "CoreNavigation", status = "Implemented")]
pub struct Xl;

#[sentinel_cmd(code = "FLDS", domain = "CoreNavigation", status = "Implemented")]
pub struct Flds;

#[sentinel_cmd(code = "HOME", domain = "CoreNavigation", status = "Implemented")]
pub struct Home;

#[sentinel_cmd(code = "TV", domain = "CoreNavigation", status = "Implemented")]
pub struct Tv;

#[sentinel_cmd(code = "IB", domain = "CoreNavigation", status = "Implemented")]
pub struct Ib;

#[sentinel_cmd(code = "MT5", domain = "CoreNavigation", status = "Planned")]
pub struct Mt5;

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

#[sentinel_cmd(code = "SEGM", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Segm;

#[sentinel_cmd(code = "OWNN", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ownn;

#[sentinel_cmd(code = "COMP", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Comp;

#[sentinel_cmd(code = "FDMT", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Fdmt;

#[sentinel_cmd(code = "MGMT", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Mgmt;

#[sentinel_cmd(code = "FH", domain = "EquitiesFundamentals", status = "Planned")]
pub struct Fh;

#[sentinel_cmd(code = "INS", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ins;

#[sentinel_cmd(code = "FHLD", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Fhld;

#[sentinel_cmd(code = "FHLDU", domain = "EquitiesFundamentals", status = "Planned")]
pub struct Fhldu;

#[sentinel_cmd(code = "RELS", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Rels;

#[sentinel_cmd(code = "IDS", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ids;

#[sentinel_cmd(code = "CNPJ", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Cnpj;

#[sentinel_cmd(code = "RATG", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ratg;

#[sentinel_cmd(
    code = "BANKS",
    domain = "EquitiesFundamentals",
    status = "Implemented"
)]
pub struct Banks;

#[sentinel_cmd(code = "GOVC", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Govc;

#[sentinel_cmd(code = "CO2", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Co2;

#[sentinel_cmd(code = "SKPI", domain = "EquitiesFundamentals", status = "Planned")]
pub struct Skpi;

#[sentinel_cmd(
    code = "SETOR",
    domain = "EquitiesFundamentals",
    status = "Implemented"
)]
pub struct Setor;

#[sentinel_cmd(code = "EST", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Est;

#[sentinel_cmd(code = "MODL", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Modl;

#[sentinel_cmd(code = "ERNM", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ernm;

#[sentinel_cmd(code = "WACC", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Wacc;

#[sentinel_cmd(code = "DCF", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Dcf;

#[sentinel_cmd(
    code = "DCFMC",
    domain = "EquitiesFundamentals",
    status = "Implemented"
)]
pub struct Dcfmc;

#[sentinel_cmd(code = "FFLD", domain = "EquitiesFundamentals", status = "Implemented")]
pub struct Ffld;

#[sentinel_cmd(
    code = "SCORE",
    domain = "EquitiesFundamentals",
    status = "Implemented"
)]
pub struct Score;

#[sentinel_cmd(code = "G", domain = "ChartingQuantStats", status = "Implemented")]
pub struct G;

#[sentinel_cmd(code = "GIP", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Gip;

#[sentinel_cmd(code = "GN", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Gn;

#[sentinel_cmd(code = "HMS", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Hms;

#[sentinel_cmd(code = "HP", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Hp;

#[sentinel_cmd(code = "BETA", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Beta;

#[sentinel_cmd(code = "HRH", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Hrh;

#[sentinel_cmd(code = "GV", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Gv;

#[sentinel_cmd(code = "GR", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Gr;

#[sentinel_cmd(code = "GG", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Gg;

#[sentinel_cmd(code = "GRID", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Grid;

#[sentinel_cmd(code = "GLIB", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Glib;

#[sentinel_cmd(code = "SEAS", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Seas;

#[sentinel_cmd(code = "CIX", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Cix;

#[sentinel_cmd(code = "CORR", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Corr;

#[sentinel_cmd(code = "CORM", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Corm;

#[sentinel_cmd(code = "REG", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Reg;

#[sentinel_cmd(code = "SDIAG", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Sdiag;

#[sentinel_cmd(code = "DRAW", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Draw;

#[sentinel_cmd(code = "VOLS", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Vols;

#[sentinel_cmd(code = "ANOM", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Anom;

#[sentinel_cmd(code = "EVTS", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Evts;

#[sentinel_cmd(code = "FCST", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Fcst;

#[sentinel_cmd(code = "BENCH", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Bench;

#[sentinel_cmd(code = "NEFIN", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Nefin;

#[sentinel_cmd(code = "FAMA", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Fama;

#[sentinel_cmd(code = "FCTR", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Fctr;

#[sentinel_cmd(code = "TSCR", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Tscr;

#[sentinel_cmd(code = "RRG", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Rrg;

#[sentinel_cmd(code = "RMAP", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Rmap;

#[sentinel_cmd(code = "REGM", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Regm;

#[sentinel_cmd(code = "PAIR", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Pair;

#[sentinel_cmd(code = "HYPO", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Hypo;

#[sentinel_cmd(code = "OBT", domain = "ChartingQuantStats", status = "Implemented")]
pub struct Obt;

#[sentinel_cmd(
    code = "QM",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Qm;

#[sentinel_cmd(
    code = "WL",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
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

#[sentinel_cmd(
    code = "WEIF",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Weif;

#[sentinel_cmd(
    code = "MKT",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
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

#[sentinel_cmd(
    code = "COT",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Cot;

#[sentinel_cmd(
    code = "MAP",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Map;

#[sentinel_cmd(
    code = "BRDTH",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Brdth;

#[sentinel_cmd(
    code = "GMM",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Gmm;

#[sentinel_cmd(
    code = "DSET",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Dset;

#[sentinel_cmd(
    code = "FII",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Fii;

#[sentinel_cmd(
    code = "FIIS",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Fiis;

#[sentinel_cmd(
    code = "FIIM",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Fiim;

#[sentinel_cmd(
    code = "FUND",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Fund;

#[sentinel_cmd(
    code = "FUNDS",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Funds;

#[sentinel_cmd(
    code = "FFLOW",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Fflow;

#[sentinel_cmd(
    code = "FSCR",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Fscr;

#[sentinel_cmd(
    code = "FCOMP",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Fcomp;

#[sentinel_cmd(
    code = "ICOMP",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Icomp;

#[sentinel_cmd(
    code = "MEMB",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Memb;

#[sentinel_cmd(
    code = "CROWD",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Crowd;

#[sentinel_cmd(
    code = "SWAP",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Swap;

#[sentinel_cmd(
    code = "BOND",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Bond;

#[sentinel_cmd(
    code = "TD",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Td;

#[sentinel_cmd(
    code = "DEB",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Deb;

#[sentinel_cmd(
    code = "AUCT",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Auct;

#[sentinel_cmd(
    code = "CRED",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Cred;

#[sentinel_cmd(
    code = "CRPR",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Crpr;

#[sentinel_cmd(
    code = "TERMP",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Termp;

#[sentinel_cmd(
    code = "TRACE",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Trace;

#[sentinel_cmd(
    code = "LIQ",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Liq;

#[sentinel_cmd(
    code = "FLOW",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Flow;

#[sentinel_cmd(
    code = "FEDS",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Feds;

#[sentinel_cmd(
    code = "CYCL",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Cycl;

#[sentinel_cmd(
    code = "NOWC",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Nowc;

#[sentinel_cmd(
    code = "WMA",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Wma;

#[sentinel_cmd(
    code = "ECFC",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Ecfc;

#[sentinel_cmd(
    code = "BECO",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Beco;

#[sentinel_cmd(
    code = "FEDM",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Fedm;

#[sentinel_cmd(code = "ALT", domain = "MarketSurveillanceMacro", status = "Planned")]
pub struct Alt;

#[sentinel_cmd(
    code = "FORM",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Form;

#[sentinel_cmd(
    code = "BAS",
    domain = "MarketSurveillanceMacro",
    status = "Implemented"
)]
pub struct Bas;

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

#[sentinel_cmd(
    code = "FG",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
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

#[sentinel_cmd(
    code = "COMM",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Comm;

#[sentinel_cmd(
    code = "CT",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Ct;

#[sentinel_cmd(
    code = "CFVL",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Cfvl;

#[sentinel_cmd(
    code = "FUTOPT",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Futopt;

#[sentinel_cmd(
    code = "OPTA",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Opta;

#[sentinel_cmd(
    code = "VXC",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Vxc;

#[sentinel_cmd(
    code = "DEFI",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Defi;

#[sentinel_cmd(code = "DVOL", domain = "DerivativesFxCryptoPerps", status = "Planned")]
pub struct Dvol;

#[sentinel_cmd(
    code = "USD",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Usd;

#[sentinel_cmd(
    code = "FXFC",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Fxfc;

#[sentinel_cmd(
    code = "FXFM",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Fxfm;

#[sentinel_cmd(
    code = "FRD",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Frd;

#[sentinel_cmd(
    code = "BRMFX",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Brmfx;

#[sentinel_cmd(
    code = "SDRV",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Sdrv;

#[sentinel_cmd(
    code = "YASQ",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Yasq;

#[sentinel_cmd(
    code = "CDSW",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Cdsw;

#[sentinel_cmd(
    code = "SWPM",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Swpm;

#[sentinel_cmd(
    code = "OPOS",
    domain = "DerivativesFxCryptoPerps",
    status = "Implemented"
)]
pub struct Opos;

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

#[sentinel_cmd(
    code = "TRAN",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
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

#[sentinel_cmd(code = "GEO", domain = "NewsEventsPredictions", status = "Implemented")]
pub struct Geo;

#[sentinel_cmd(code = "MNA", domain = "NewsEventsPredictions", status = "Implemented")]
pub struct Mna;

#[sentinel_cmd(code = "ALTD", domain = "NewsEventsPredictions", status = "Planned")]
pub struct Altd;

#[sentinel_cmd(
    code = "ATTN",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Attn;

#[sentinel_cmd(code = "REGS", domain = "NewsEventsPredictions", status = "Planned")]
pub struct Regs;

#[sentinel_cmd(code = "SMF", domain = "NewsEventsPredictions", status = "Planned")]
pub struct Smf;

#[sentinel_cmd(code = "BI", domain = "NewsEventsPredictions", status = "Implemented")]
pub struct Bi;

#[sentinel_cmd(code = "BNEF", domain = "NewsEventsPredictions", status = "Planned")]
pub struct Bnef;

#[sentinel_cmd(
    code = "NSIG",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Nsig;

#[sentinel_cmd(
    code = "ALRT",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Alrt;

#[sentinel_cmd(
    code = "PRED",
    domain = "NewsEventsPredictions",
    status = "Implemented"
)]
pub struct Pred;

#[sentinel_cmd(code = "QNT", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Qnt;

#[sentinel_cmd(code = "WIDGETS", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Widgets;

#[sentinel_cmd(code = "NASK", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Nask;

#[sentinel_cmd(code = "MATRIX", domain = "SQuantAiCockpit", status = "Planned")]
pub struct Matrix;

#[sentinel_cmd(code = "KPI_EXT", domain = "SQuantAiCockpit", status = "Planned")]
pub struct KpiExt;

#[sentinel_cmd(code = "MCP", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Mcp;

#[sentinel_cmd(code = "PORT", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Port;

#[sentinel_cmd(code = "JRNL", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Jrnl;

#[sentinel_cmd(code = "ALOC", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Aloc;

#[sentinel_cmd(code = "VTGT", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Vtgt;

#[sentinel_cmd(code = "PLAN", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Plan;

#[sentinel_cmd(code = "LOOK", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Look;

#[sentinel_cmd(code = "RMSI", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Rmsi;

#[sentinel_cmd(code = "RMST", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Rmst;

#[sentinel_cmd(code = "UDF", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Udf;

#[sentinel_cmd(code = "AIOD", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Aiod;

#[sentinel_cmd(code = "BRIEF", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Brief;

#[sentinel_cmd(code = "WATCH", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Watch;

#[sentinel_cmd(code = "RPT", domain = "SQuantAiCockpit", status = "Implemented")]
pub struct Rpt;

/// All registrations in canonical catalog order.
pub const REGISTERED: [Registration; 219] = [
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
        code: Fav::SENTINEL_CMD_CODE,
        domain: Fav::SENTINEL_CMD_DOMAIN,
        status: Fav::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Rtn::SENTINEL_CMD_CODE,
        domain: Rtn::SENTINEL_CMD_DOMAIN,
        status: Rtn::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Snap::SENTINEL_CMD_CODE,
        domain: Snap::SENTINEL_CMD_DOMAIN,
        status: Snap::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Clock::SENTINEL_CMD_CODE,
        domain: Clock::SENTINEL_CMD_DOMAIN,
        status: Clock::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Import::SENTINEL_CMD_CODE,
        domain: Import::SENTINEL_CMD_DOMAIN,
        status: Import::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Xl::SENTINEL_CMD_CODE,
        domain: Xl::SENTINEL_CMD_DOMAIN,
        status: Xl::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Flds::SENTINEL_CMD_CODE,
        domain: Flds::SENTINEL_CMD_DOMAIN,
        status: Flds::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Home::SENTINEL_CMD_CODE,
        domain: Home::SENTINEL_CMD_DOMAIN,
        status: Home::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Tv::SENTINEL_CMD_CODE,
        domain: Tv::SENTINEL_CMD_DOMAIN,
        status: Tv::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ib::SENTINEL_CMD_CODE,
        domain: Ib::SENTINEL_CMD_DOMAIN,
        status: Ib::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Mt5::SENTINEL_CMD_CODE,
        domain: Mt5::SENTINEL_CMD_DOMAIN,
        status: Mt5::SENTINEL_CMD_STATUS,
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
        code: Segm::SENTINEL_CMD_CODE,
        domain: Segm::SENTINEL_CMD_DOMAIN,
        status: Segm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ownn::SENTINEL_CMD_CODE,
        domain: Ownn::SENTINEL_CMD_DOMAIN,
        status: Ownn::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Comp::SENTINEL_CMD_CODE,
        domain: Comp::SENTINEL_CMD_DOMAIN,
        status: Comp::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fdmt::SENTINEL_CMD_CODE,
        domain: Fdmt::SENTINEL_CMD_DOMAIN,
        status: Fdmt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Mgmt::SENTINEL_CMD_CODE,
        domain: Mgmt::SENTINEL_CMD_DOMAIN,
        status: Mgmt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fh::SENTINEL_CMD_CODE,
        domain: Fh::SENTINEL_CMD_DOMAIN,
        status: Fh::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ins::SENTINEL_CMD_CODE,
        domain: Ins::SENTINEL_CMD_DOMAIN,
        status: Ins::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fhld::SENTINEL_CMD_CODE,
        domain: Fhld::SENTINEL_CMD_DOMAIN,
        status: Fhld::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fhldu::SENTINEL_CMD_CODE,
        domain: Fhldu::SENTINEL_CMD_DOMAIN,
        status: Fhldu::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Rels::SENTINEL_CMD_CODE,
        domain: Rels::SENTINEL_CMD_DOMAIN,
        status: Rels::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ids::SENTINEL_CMD_CODE,
        domain: Ids::SENTINEL_CMD_DOMAIN,
        status: Ids::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cnpj::SENTINEL_CMD_CODE,
        domain: Cnpj::SENTINEL_CMD_DOMAIN,
        status: Cnpj::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ratg::SENTINEL_CMD_CODE,
        domain: Ratg::SENTINEL_CMD_DOMAIN,
        status: Ratg::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Banks::SENTINEL_CMD_CODE,
        domain: Banks::SENTINEL_CMD_DOMAIN,
        status: Banks::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Govc::SENTINEL_CMD_CODE,
        domain: Govc::SENTINEL_CMD_DOMAIN,
        status: Govc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Co2::SENTINEL_CMD_CODE,
        domain: Co2::SENTINEL_CMD_DOMAIN,
        status: Co2::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Skpi::SENTINEL_CMD_CODE,
        domain: Skpi::SENTINEL_CMD_DOMAIN,
        status: Skpi::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Setor::SENTINEL_CMD_CODE,
        domain: Setor::SENTINEL_CMD_DOMAIN,
        status: Setor::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Est::SENTINEL_CMD_CODE,
        domain: Est::SENTINEL_CMD_DOMAIN,
        status: Est::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Modl::SENTINEL_CMD_CODE,
        domain: Modl::SENTINEL_CMD_DOMAIN,
        status: Modl::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ernm::SENTINEL_CMD_CODE,
        domain: Ernm::SENTINEL_CMD_DOMAIN,
        status: Ernm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Wacc::SENTINEL_CMD_CODE,
        domain: Wacc::SENTINEL_CMD_DOMAIN,
        status: Wacc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Dcf::SENTINEL_CMD_CODE,
        domain: Dcf::SENTINEL_CMD_DOMAIN,
        status: Dcf::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Dcfmc::SENTINEL_CMD_CODE,
        domain: Dcfmc::SENTINEL_CMD_DOMAIN,
        status: Dcfmc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ffld::SENTINEL_CMD_CODE,
        domain: Ffld::SENTINEL_CMD_DOMAIN,
        status: Ffld::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Score::SENTINEL_CMD_CODE,
        domain: Score::SENTINEL_CMD_DOMAIN,
        status: Score::SENTINEL_CMD_STATUS,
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
        code: Glib::SENTINEL_CMD_CODE,
        domain: Glib::SENTINEL_CMD_DOMAIN,
        status: Glib::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Seas::SENTINEL_CMD_CODE,
        domain: Seas::SENTINEL_CMD_DOMAIN,
        status: Seas::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cix::SENTINEL_CMD_CODE,
        domain: Cix::SENTINEL_CMD_DOMAIN,
        status: Cix::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Corr::SENTINEL_CMD_CODE,
        domain: Corr::SENTINEL_CMD_DOMAIN,
        status: Corr::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Corm::SENTINEL_CMD_CODE,
        domain: Corm::SENTINEL_CMD_DOMAIN,
        status: Corm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Reg::SENTINEL_CMD_CODE,
        domain: Reg::SENTINEL_CMD_DOMAIN,
        status: Reg::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Sdiag::SENTINEL_CMD_CODE,
        domain: Sdiag::SENTINEL_CMD_DOMAIN,
        status: Sdiag::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Draw::SENTINEL_CMD_CODE,
        domain: Draw::SENTINEL_CMD_DOMAIN,
        status: Draw::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Vols::SENTINEL_CMD_CODE,
        domain: Vols::SENTINEL_CMD_DOMAIN,
        status: Vols::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Anom::SENTINEL_CMD_CODE,
        domain: Anom::SENTINEL_CMD_DOMAIN,
        status: Anom::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Evts::SENTINEL_CMD_CODE,
        domain: Evts::SENTINEL_CMD_DOMAIN,
        status: Evts::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fcst::SENTINEL_CMD_CODE,
        domain: Fcst::SENTINEL_CMD_DOMAIN,
        status: Fcst::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Bench::SENTINEL_CMD_CODE,
        domain: Bench::SENTINEL_CMD_DOMAIN,
        status: Bench::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Nefin::SENTINEL_CMD_CODE,
        domain: Nefin::SENTINEL_CMD_DOMAIN,
        status: Nefin::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fama::SENTINEL_CMD_CODE,
        domain: Fama::SENTINEL_CMD_DOMAIN,
        status: Fama::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fctr::SENTINEL_CMD_CODE,
        domain: Fctr::SENTINEL_CMD_DOMAIN,
        status: Fctr::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Tscr::SENTINEL_CMD_CODE,
        domain: Tscr::SENTINEL_CMD_DOMAIN,
        status: Tscr::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Rrg::SENTINEL_CMD_CODE,
        domain: Rrg::SENTINEL_CMD_DOMAIN,
        status: Rrg::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Rmap::SENTINEL_CMD_CODE,
        domain: Rmap::SENTINEL_CMD_DOMAIN,
        status: Rmap::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Regm::SENTINEL_CMD_CODE,
        domain: Regm::SENTINEL_CMD_DOMAIN,
        status: Regm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Pair::SENTINEL_CMD_CODE,
        domain: Pair::SENTINEL_CMD_DOMAIN,
        status: Pair::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Hypo::SENTINEL_CMD_CODE,
        domain: Hypo::SENTINEL_CMD_DOMAIN,
        status: Hypo::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Obt::SENTINEL_CMD_CODE,
        domain: Obt::SENTINEL_CMD_DOMAIN,
        status: Obt::SENTINEL_CMD_STATUS,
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
        code: Brdth::SENTINEL_CMD_CODE,
        domain: Brdth::SENTINEL_CMD_DOMAIN,
        status: Brdth::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Gmm::SENTINEL_CMD_CODE,
        domain: Gmm::SENTINEL_CMD_DOMAIN,
        status: Gmm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Dset::SENTINEL_CMD_CODE,
        domain: Dset::SENTINEL_CMD_DOMAIN,
        status: Dset::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fii::SENTINEL_CMD_CODE,
        domain: Fii::SENTINEL_CMD_DOMAIN,
        status: Fii::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fiis::SENTINEL_CMD_CODE,
        domain: Fiis::SENTINEL_CMD_DOMAIN,
        status: Fiis::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fiim::SENTINEL_CMD_CODE,
        domain: Fiim::SENTINEL_CMD_DOMAIN,
        status: Fiim::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fund::SENTINEL_CMD_CODE,
        domain: Fund::SENTINEL_CMD_DOMAIN,
        status: Fund::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Funds::SENTINEL_CMD_CODE,
        domain: Funds::SENTINEL_CMD_DOMAIN,
        status: Funds::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fflow::SENTINEL_CMD_CODE,
        domain: Fflow::SENTINEL_CMD_DOMAIN,
        status: Fflow::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fscr::SENTINEL_CMD_CODE,
        domain: Fscr::SENTINEL_CMD_DOMAIN,
        status: Fscr::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fcomp::SENTINEL_CMD_CODE,
        domain: Fcomp::SENTINEL_CMD_DOMAIN,
        status: Fcomp::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Icomp::SENTINEL_CMD_CODE,
        domain: Icomp::SENTINEL_CMD_DOMAIN,
        status: Icomp::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Memb::SENTINEL_CMD_CODE,
        domain: Memb::SENTINEL_CMD_DOMAIN,
        status: Memb::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Crowd::SENTINEL_CMD_CODE,
        domain: Crowd::SENTINEL_CMD_DOMAIN,
        status: Crowd::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Swap::SENTINEL_CMD_CODE,
        domain: Swap::SENTINEL_CMD_DOMAIN,
        status: Swap::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Bond::SENTINEL_CMD_CODE,
        domain: Bond::SENTINEL_CMD_DOMAIN,
        status: Bond::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Td::SENTINEL_CMD_CODE,
        domain: Td::SENTINEL_CMD_DOMAIN,
        status: Td::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Deb::SENTINEL_CMD_CODE,
        domain: Deb::SENTINEL_CMD_DOMAIN,
        status: Deb::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Auct::SENTINEL_CMD_CODE,
        domain: Auct::SENTINEL_CMD_DOMAIN,
        status: Auct::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cred::SENTINEL_CMD_CODE,
        domain: Cred::SENTINEL_CMD_DOMAIN,
        status: Cred::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Crpr::SENTINEL_CMD_CODE,
        domain: Crpr::SENTINEL_CMD_DOMAIN,
        status: Crpr::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Termp::SENTINEL_CMD_CODE,
        domain: Termp::SENTINEL_CMD_DOMAIN,
        status: Termp::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Trace::SENTINEL_CMD_CODE,
        domain: Trace::SENTINEL_CMD_DOMAIN,
        status: Trace::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Liq::SENTINEL_CMD_CODE,
        domain: Liq::SENTINEL_CMD_DOMAIN,
        status: Liq::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Flow::SENTINEL_CMD_CODE,
        domain: Flow::SENTINEL_CMD_DOMAIN,
        status: Flow::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Feds::SENTINEL_CMD_CODE,
        domain: Feds::SENTINEL_CMD_DOMAIN,
        status: Feds::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cycl::SENTINEL_CMD_CODE,
        domain: Cycl::SENTINEL_CMD_DOMAIN,
        status: Cycl::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Nowc::SENTINEL_CMD_CODE,
        domain: Nowc::SENTINEL_CMD_DOMAIN,
        status: Nowc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Wma::SENTINEL_CMD_CODE,
        domain: Wma::SENTINEL_CMD_DOMAIN,
        status: Wma::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ecfc::SENTINEL_CMD_CODE,
        domain: Ecfc::SENTINEL_CMD_DOMAIN,
        status: Ecfc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Beco::SENTINEL_CMD_CODE,
        domain: Beco::SENTINEL_CMD_DOMAIN,
        status: Beco::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fedm::SENTINEL_CMD_CODE,
        domain: Fedm::SENTINEL_CMD_DOMAIN,
        status: Fedm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Alt::SENTINEL_CMD_CODE,
        domain: Alt::SENTINEL_CMD_DOMAIN,
        status: Alt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Form::SENTINEL_CMD_CODE,
        domain: Form::SENTINEL_CMD_DOMAIN,
        status: Form::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Bas::SENTINEL_CMD_CODE,
        domain: Bas::SENTINEL_CMD_DOMAIN,
        status: Bas::SENTINEL_CMD_STATUS,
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
        code: Comm::SENTINEL_CMD_CODE,
        domain: Comm::SENTINEL_CMD_DOMAIN,
        status: Comm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Ct::SENTINEL_CMD_CODE,
        domain: Ct::SENTINEL_CMD_DOMAIN,
        status: Ct::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cfvl::SENTINEL_CMD_CODE,
        domain: Cfvl::SENTINEL_CMD_DOMAIN,
        status: Cfvl::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Futopt::SENTINEL_CMD_CODE,
        domain: Futopt::SENTINEL_CMD_DOMAIN,
        status: Futopt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Opta::SENTINEL_CMD_CODE,
        domain: Opta::SENTINEL_CMD_DOMAIN,
        status: Opta::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Vxc::SENTINEL_CMD_CODE,
        domain: Vxc::SENTINEL_CMD_DOMAIN,
        status: Vxc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Defi::SENTINEL_CMD_CODE,
        domain: Defi::SENTINEL_CMD_DOMAIN,
        status: Defi::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Dvol::SENTINEL_CMD_CODE,
        domain: Dvol::SENTINEL_CMD_DOMAIN,
        status: Dvol::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Usd::SENTINEL_CMD_CODE,
        domain: Usd::SENTINEL_CMD_DOMAIN,
        status: Usd::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fxfc::SENTINEL_CMD_CODE,
        domain: Fxfc::SENTINEL_CMD_DOMAIN,
        status: Fxfc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Fxfm::SENTINEL_CMD_CODE,
        domain: Fxfm::SENTINEL_CMD_DOMAIN,
        status: Fxfm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Frd::SENTINEL_CMD_CODE,
        domain: Frd::SENTINEL_CMD_DOMAIN,
        status: Frd::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Brmfx::SENTINEL_CMD_CODE,
        domain: Brmfx::SENTINEL_CMD_DOMAIN,
        status: Brmfx::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Sdrv::SENTINEL_CMD_CODE,
        domain: Sdrv::SENTINEL_CMD_DOMAIN,
        status: Sdrv::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Yasq::SENTINEL_CMD_CODE,
        domain: Yasq::SENTINEL_CMD_DOMAIN,
        status: Yasq::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Cdsw::SENTINEL_CMD_CODE,
        domain: Cdsw::SENTINEL_CMD_DOMAIN,
        status: Cdsw::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Swpm::SENTINEL_CMD_CODE,
        domain: Swpm::SENTINEL_CMD_DOMAIN,
        status: Swpm::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Opos::SENTINEL_CMD_CODE,
        domain: Opos::SENTINEL_CMD_DOMAIN,
        status: Opos::SENTINEL_CMD_STATUS,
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
        code: Mna::SENTINEL_CMD_CODE,
        domain: Mna::SENTINEL_CMD_DOMAIN,
        status: Mna::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Altd::SENTINEL_CMD_CODE,
        domain: Altd::SENTINEL_CMD_DOMAIN,
        status: Altd::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Attn::SENTINEL_CMD_CODE,
        domain: Attn::SENTINEL_CMD_DOMAIN,
        status: Attn::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Regs::SENTINEL_CMD_CODE,
        domain: Regs::SENTINEL_CMD_DOMAIN,
        status: Regs::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Smf::SENTINEL_CMD_CODE,
        domain: Smf::SENTINEL_CMD_DOMAIN,
        status: Smf::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Bi::SENTINEL_CMD_CODE,
        domain: Bi::SENTINEL_CMD_DOMAIN,
        status: Bi::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Bnef::SENTINEL_CMD_CODE,
        domain: Bnef::SENTINEL_CMD_DOMAIN,
        status: Bnef::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Nsig::SENTINEL_CMD_CODE,
        domain: Nsig::SENTINEL_CMD_DOMAIN,
        status: Nsig::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Alrt::SENTINEL_CMD_CODE,
        domain: Alrt::SENTINEL_CMD_DOMAIN,
        status: Alrt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Pred::SENTINEL_CMD_CODE,
        domain: Pred::SENTINEL_CMD_DOMAIN,
        status: Pred::SENTINEL_CMD_STATUS,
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
    Registration {
        code: Aloc::SENTINEL_CMD_CODE,
        domain: Aloc::SENTINEL_CMD_DOMAIN,
        status: Aloc::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Vtgt::SENTINEL_CMD_CODE,
        domain: Vtgt::SENTINEL_CMD_DOMAIN,
        status: Vtgt::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Plan::SENTINEL_CMD_CODE,
        domain: Plan::SENTINEL_CMD_DOMAIN,
        status: Plan::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Look::SENTINEL_CMD_CODE,
        domain: Look::SENTINEL_CMD_DOMAIN,
        status: Look::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Rmsi::SENTINEL_CMD_CODE,
        domain: Rmsi::SENTINEL_CMD_DOMAIN,
        status: Rmsi::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Rmst::SENTINEL_CMD_CODE,
        domain: Rmst::SENTINEL_CMD_DOMAIN,
        status: Rmst::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Udf::SENTINEL_CMD_CODE,
        domain: Udf::SENTINEL_CMD_DOMAIN,
        status: Udf::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Aiod::SENTINEL_CMD_CODE,
        domain: Aiod::SENTINEL_CMD_DOMAIN,
        status: Aiod::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Brief::SENTINEL_CMD_CODE,
        domain: Brief::SENTINEL_CMD_DOMAIN,
        status: Brief::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Watch::SENTINEL_CMD_CODE,
        domain: Watch::SENTINEL_CMD_DOMAIN,
        status: Watch::SENTINEL_CMD_STATUS,
    },
    Registration {
        code: Rpt::SENTINEL_CMD_CODE,
        domain: Rpt::SENTINEL_CMD_DOMAIN,
        status: Rpt::SENTINEL_CMD_STATUS,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{count_in_domain, Domain, CANONICAL_COMMANDS};
    use std::collections::HashSet;

    #[test]
    fn registry_has_219_unique_codes_matching_the_catalog() {
        assert_eq!(REGISTERED.len(), 219);
        let codes: HashSet<&str> = REGISTERED.iter().map(|r| r.code).collect();
        assert_eq!(codes.len(), 219, "duplicate registrations");
        for (reg, cmd) in REGISTERED.iter().zip(CANONICAL_COMMANDS.iter()) {
            assert_eq!(reg.code, cmd.code);
            assert_eq!(reg.domain, cmd.domain.ident(), "domain of {}", reg.code);
            assert_eq!(reg.status, cmd.status.as_str(), "status of {}", reg.code);
        }
    }

    #[test]
    fn registry_domain_counts_are_23_44_34_50_29_20_19() {
        let counts: Vec<usize> = Domain::ALL
            .iter()
            .map(|d| REGISTERED.iter().filter(|r| r.domain == d.ident()).count())
            .collect();
        assert_eq!(counts, vec![23, 44, 34, 50, 29, 20, 19]);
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
