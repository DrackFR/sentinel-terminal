//! Single Architect-owned command-status table. Implementers never edit it; after a widget or
//! backend Spec merges, the Architect promotes its commands here in one commit.
use crate::commands::CommandStatus;

/// Commands whose status differs from `Planned`, sorted by code, each code at most once.
/// Empty at SPEC-0011 and after Wave 3 (SPEC-0006/0007 promote nothing). v0.1 live wiring
/// (TECHLEAD-directed, verified in the built app on a Dev profile): `G` draws real daily bars
/// the host synced and persisted; `KEYS` unlocks the host vault and stores a provider key.
/// Vertical slice 2 (live fundamentals, verified in the built app on a Dev profile): `DES` fills
/// its identity, stats and rail from stored filings (EDGAR for US, CVM for B3; `PETR4 B3` shows
/// the registered name, address, sector, fiscal year end, trailing P/E and the last close, and the
/// B3 share count and its derived ratios read "—" as not captured), and `FA` shows the issuer's
/// statements from the same stored filings.
/// Vertical slice 3 (live Brazilian macro, verified in the built app on a Dev profile, keyless):
/// `MECO` (`ECO BR`) shows the BCB/IBGE monitor with releases, revisions, the as-of view and the
/// Focus expectations; `ECAL` (`ECAL BR`) shows the IBGE release calendar with `Released` only on
/// a stored first print. `ECO US` / `ECAL US` wait for the user's FRED key (PR4).
/// Vertical slice 4 (market monitors, verified in the built app on a Dev profile): `WEI` shows
/// the 22 cash world equity indices from the host (`market.index_snapshot`, SPEC-0021 A2):
/// delayed personal-use Yahoo levels when that setting is on, else the keyed FRED EOD close of
/// the S&P 500, Dow and Nasdaq-100, every other row an honest empty state. `WEIF` stays planned.
/// Market monitors batch A (SPEC-0021 A3, verified in the built app on a Dev profile): `GLCO`
/// shows 26 front-month commodity futures (personal-use Yahoo; keyed FRED spot EOD for WTI,
/// Brent and Henry Hub when that setting is off); `MOST` ranks gainers, losers and most active
/// of a market from the personal-use TradingView screener plus the GLCO commodities; `IMAP`
/// draws the S&P 500, Nasdaq-100, Dow and Ibovespa treemaps from the same screener; `GRID`
/// draws a page of mini charts from personal-use Yahoo bars. With personal use off each shows
/// an honest empty state.
/// Monitors batch B (SPEC-0021 A4, verified in the built app on a Dev profile): `CRYP` shows the
/// Binance USD-M spot indices and the Binance / Hyperliquid perpetuals (mark, funding, open
/// interest) with the "Sentinel Crypto 10" header; `TOP` shows the official central-bank press
/// feeds (Fed always; ECB / BCB / IBGE with personal-use sources on); `CENB` shows the BCB, Fed
/// (FRED key) and ECB (DBnomics) figures, decisions, calendar and forecasts. `N` stays planned
/// (no ticker-resolved news source yet).
/// Markets batch D (SPEC-0021 A6, SPEC-0011 C2): `QM` quotes from synced daily bars; `GIP`
/// 1m/5m/15m personal-use Yahoo bars (display-only); `HP` and `BETA` over stored daily bars;
/// `GC` (FRED Treasuries, DI1 curve) and `WIRP` (DI1 / fed funds futures, Focus Selic);
/// `FOCUS` the BCB Focus annual medians. `WL` stays planned (no host watchlist path yet).
/// Derivatives / FX batch E (SPEC-0021 A5, verified in the built app on a Dev profile): `OMON`
/// shows a US option chain by expiry and `OVD` its volume, open interest and IV smiles
/// (personal-use Yahoo; B3 chains from brapi Pro since batch K); `OVME` prices an option with
/// Black-Scholes-Merton and solves its implied volatility from the chain's inputs; `FX` shows
/// majors and BRL crosses (personal-use Yahoo, keyless BCB PTAX for USD/EUR) with a cross
/// matrix; `HYPE`, `DOM` and `TAS` show a Hyperliquid perpetual's context and funding, book and
/// trades; `ALLQ` shows a coin across Binance and Hyperliquid and a share across its listings.
/// Equities batch C (SPEC-0011 amendment, verified in the built app on a Dev profile): `ANR`,
/// `EE`, `EEG`, `ERN`, `DVD`, `HDS` and `SI` show the linked US or B3 listing's personal-use
/// Yahoo quote summary (SI US only; B3 says not covered); `EQS` screens the personal-use
/// TradingView universe of the US or B3 market. With personal use off each shows an honest
/// empty state.
/// News / events batch G (SPEC-0021 A7, verified in the built app on a Dev profile): `POLY`
/// lists Polymarket markets by category or search with the selected outcome's book and
/// probability history (public data, labelled personal use); `KALSHI` does the same for Kalshi
/// as a personal-use source, on demand and never stored (SPEC-0036 A1; verified in the app in
/// its off state, its live path on synthetic fixtures only, owner decision Q1); `N` adds the linked
/// security's personal-use Yahoo stories to the official feeds; `IPO` shows the personal-use
/// Nasdaq.com US IPO calendar; `HALT` the official, keyless Nasdaq Trader halts; `TREND` Yahoo's
/// trending US tickers with quotes. With personal use off each personal-use code shows an
/// honest empty state.
/// PersonalBB parity batch K (verified on synthetic fixtures through the host path): `COMM`
/// (commodity catalogue), `CT` (contract table), `CFVL` (futures swaps matrix) from personal-use
/// Yahoo months and brapi Pro B3 settlements; `FUTOPT` and `OPTA` (B3 options via brapi Pro, US
/// via personal-use Yahoo); `VXC` (Cboe CFE settlements); `DSET` (DBnomics); `DEFI` (DefiLlama);
/// `COT` (CFTC); `FG` (alternative.me). B3 options also feed `OMON`, `OVD` and `OVME`.
/// PersonalBB parity batch J (charts and breadth): `SEAS`, `HRH`, `GV`, `GG`, `GR`, `HMS`,
/// `CIX` and `GN` over the stored daily bars (`sentinel_core::charts`, split-like moves
/// neutralised; `GN` adds the personal-use security news); `BRDTH` reads an index's members
/// from the personal-use screener (`market.breadth`); `GMM` ranks the `GMM.DEFAULT` snapshot
/// (personal-use Yahoo, keyed FRED EOD fallback); `HOME` composes the host's monitors.
/// PersonalBB parity batch N (verified on synthetic fixtures through the host path): `ATTN`
/// (Wikimedia pageviews), `BANKS` (BCB IF.data), `CO2` (Climate TRACE, reviewed owner links),
/// `SETOR` (IBrA members with brapi Pro multiples), `GOVC` (PNCP contracts), `RATG` (CVM IPE
/// rating filings) and `MNA` (SEC EDGAR full-text search and CVM IPE).
/// Shell and tools batch I (PersonalBB parity): `FAV`, `RTN`, `GLIB` and `WL` keep their
/// documents in the host's `user.state`; `SNAP` hashes panel tables, `XL` writes them as
/// spreadsheet files, `FLDS` is the field dictionary, `CLOCK` the market calendars' clocks,
/// `IMPORT` reads COTAHIST files the user dropped in the import folder, and `MKT` boards the
/// WEI / GLCO snapshots and the Treasury curve.
/// PersonalBB parity batch R (portfolio and research): `PORT` (positions rebuilt from the
/// host's append-only ledger, point in time by record time, Rule D3), `ALOC`, `VTGT`, `PLAN`
/// and `LOOK` over that ledger, `UDF` (custom fields with history), `RMSI` and `RMST` over
/// those fields, and `JRNL` (journal notes); all through `portfolio.write` / `portfolio.board`.
/// PersonalBB parity batch L (funds and FIIs): every code is a board of the host's
/// `market.funds`: `FII`, `FIIS`, `FUND`, `FUNDS`, `FSCR`, `FCOMP`, `ICOMP` and `CROWD` over
/// the keyed brapi v2 fund endpoints; `MEMB` over the exchange's keyless theoretical portfolio;
/// `FIIM` and `FFLOW` over the regulator's open FII monthly and daily fund reports (point in
/// time by delivery / report day, Rule D3).
/// PersonalBB parity batch P (statistics): `CORR`, `CORM`, `REG`, `SDIAG`, `VOLS`, `DRAW`,
/// `ANOM`, `EVTS` and `FCST` run `sentinel_core::quant` kernels over the stored daily bars known
/// at the read's cutoff (split-like moves neutralised). `DVOL` stays Planned (needs a Deribit
/// connector).
/// PersonalBB parity batch Q (quant): `REGM`, `RMAP`, `RRG`, `PAIR`, `TSCR`, `HYPO`, `OBT`,
/// `BENCH` and `FCTR` over the stored daily bars (price-only signals); `NEFIN` and `FAMA` are
/// `market.board` boards over the NEFIN-USP and French library published factor files.
/// PersonalBB parity batch T (FX and global flows): `USD`, `LIQ`, `FLOW`, `FRD`, `FXFM`, `FXFC`,
/// `BRMFX`, `SDRV` and `FEDS` over the generic `market.board` (official series point in time by
/// capture, Rule D3; the Yahoo live FX spot is personal use, off by default). `BNEF` stays
/// Planned (multi-source energy research suite outside this batch).
/// PersonalBB parity batch U (macro, verified on synthetic fixtures through the host path): every
/// code is a board of `market.board`: `CYCL` (OECD CLI via FRED/ALFRED vintages, IBC-Br gap),
/// `NOWC` (IBC-Br nowcast from BCB SGS indicators), `WMA` (SIDRA IPCA group contributions),
/// `ECFC` (IMF WEO, BCB Focus, Fed SEP, recession probit), `FEDM` (NY Fed markets), `FORM` (the
/// formula workbench, PersonalBB `CALC`, evaluated in the host), `WEIF` (personal-use Yahoo index
/// futures against the cash index) and the `BECO` hub. `ALT`, `SMF` and `GTM` stay Planned.
/// PersonalBB parity batch W (news signals and AI tools): `NSIG`, `ALRT`, `AIOD`, `BRIEF` and
/// `BI` are host research boards over the news backlog, personal-use Yahoo stories and charts,
/// SEC EDGAR and CVM IPE filings (point in time by capture / acceptance, Rule D3); `NASK`,
/// `RPT`, `WATCH` and `IB` ask the owner's own LLM key through `ai.ask` with numbered host
/// context and say "AI not configured" without one. `WIDGETS` stays Planned (no SQuant app
/// runtime).
pub const PROMOTIONS: &[(&str, CommandStatus)] = &[
    ("AIOD", CommandStatus::Implemented),
    ("AL", CommandStatus::Implemented),
    ("ALLQ", CommandStatus::Implemented),
    ("ALOC", CommandStatus::Implemented),
    ("ALRT", CommandStatus::Implemented),
    ("ANOM", CommandStatus::Implemented),
    ("ANR", CommandStatus::Implemented),
    ("ATTN", CommandStatus::Implemented),
    ("AUCT", CommandStatus::Implemented),
    ("BANKS", CommandStatus::Implemented),
    ("BAS", CommandStatus::Implemented),
    ("BECO", CommandStatus::Implemented),
    ("BENCH", CommandStatus::Implemented),
    ("BETA", CommandStatus::Implemented),
    ("BI", CommandStatus::Implemented),
    ("BOND", CommandStatus::Implemented),
    ("BRDTH", CommandStatus::Implemented),
    ("BRIEF", CommandStatus::Implemented),
    ("BRMFX", CommandStatus::Implemented),
    ("CALC", CommandStatus::Implemented),
    ("CDSW", CommandStatus::Implemented),
    ("CENB", CommandStatus::Implemented),
    ("CF", CommandStatus::Implemented),
    ("CFVL", CommandStatus::Implemented),
    ("CHANGE", CommandStatus::Implemented),
    ("CIX", CommandStatus::Implemented),
    ("CLOCK", CommandStatus::Implemented),
    ("CMD", CommandStatus::Implemented),
    ("CNPJ", CommandStatus::Implemented),
    ("CO2", CommandStatus::Implemented),
    ("COMM", CommandStatus::Implemented),
    ("COMP", CommandStatus::Implemented),
    ("CONNECT", CommandStatus::Implemented),
    ("CORM", CommandStatus::Implemented),
    ("CORR", CommandStatus::Implemented),
    ("COT", CommandStatus::Implemented),
    ("CRED", CommandStatus::Implemented),
    ("CROWD", CommandStatus::Implemented),
    ("CRPR", CommandStatus::Implemented),
    ("CRYP", CommandStatus::Implemented),
    ("CT", CommandStatus::Implemented),
    ("CYCL", CommandStatus::Implemented),
    ("DCF", CommandStatus::Implemented),
    ("DCFMC", CommandStatus::Implemented),
    ("DEB", CommandStatus::Implemented),
    ("DEFI", CommandStatus::Implemented),
    ("DES", CommandStatus::Implemented),
    ("DOM", CommandStatus::Implemented),
    ("DRAW", CommandStatus::Implemented),
    ("DSET", CommandStatus::Implemented),
    ("DVD", CommandStatus::Implemented),
    ("ECAL", CommandStatus::Implemented),
    ("ECFC", CommandStatus::Implemented),
    ("EE", CommandStatus::Implemented),
    ("EEG", CommandStatus::Implemented),
    ("EM", CommandStatus::Implemented),
    ("EQS", CommandStatus::Implemented),
    ("ERN", CommandStatus::Implemented),
    ("ERNM", CommandStatus::Implemented),
    ("EST", CommandStatus::Implemented),
    ("EVT", CommandStatus::Implemented),
    ("EVTS", CommandStatus::Implemented),
    ("FA", CommandStatus::Implemented),
    ("FAMA", CommandStatus::Implemented),
    ("FAV", CommandStatus::Implemented),
    ("FCOMP", CommandStatus::Implemented),
    ("FCST", CommandStatus::Implemented),
    ("FCTR", CommandStatus::Implemented),
    ("FDMT", CommandStatus::Implemented),
    ("FEDM", CommandStatus::Implemented),
    ("FEDS", CommandStatus::Implemented),
    ("FFLD", CommandStatus::Implemented),
    ("FFLOW", CommandStatus::Implemented),
    ("FG", CommandStatus::Implemented),
    ("FHLD", CommandStatus::Implemented),
    ("FII", CommandStatus::Implemented),
    ("FIIM", CommandStatus::Implemented),
    ("FIIS", CommandStatus::Implemented),
    ("FLDS", CommandStatus::Implemented),
    ("FLOW", CommandStatus::Implemented),
    ("FOCUS", CommandStatus::Implemented),
    ("FORM", CommandStatus::Implemented),
    ("FRD", CommandStatus::Implemented),
    ("FSCR", CommandStatus::Implemented),
    ("FUND", CommandStatus::Implemented),
    ("FUNDS", CommandStatus::Implemented),
    ("FUTOPT", CommandStatus::Implemented),
    ("FX", CommandStatus::Implemented),
    ("FXFC", CommandStatus::Implemented),
    ("FXFM", CommandStatus::Implemented),
    ("G", CommandStatus::Implemented),
    ("GC", CommandStatus::Implemented),
    ("GEO", CommandStatus::Implemented),
    ("GG", CommandStatus::Implemented),
    ("GICS", CommandStatus::Implemented),
    ("GIP", CommandStatus::Implemented),
    ("GLCO", CommandStatus::Implemented),
    ("GLIB", CommandStatus::Implemented),
    ("GMM", CommandStatus::Implemented),
    ("GN", CommandStatus::Implemented),
    ("GOVC", CommandStatus::Implemented),
    ("GR", CommandStatus::Implemented),
    ("GRID", CommandStatus::Implemented),
    ("GV", CommandStatus::Implemented),
    ("HALT", CommandStatus::Implemented),
    ("HDS", CommandStatus::Implemented),
    ("HELP", CommandStatus::Implemented),
    ("HMS", CommandStatus::Implemented),
    ("HOME", CommandStatus::Implemented),
    ("HP", CommandStatus::Implemented),
    ("HRH", CommandStatus::Implemented),
    ("HYPE", CommandStatus::Implemented),
    ("HYPO", CommandStatus::Implemented),
    ("IB", CommandStatus::Implemented),
    ("ICOMP", CommandStatus::Implemented),
    ("IDS", CommandStatus::Implemented),
    ("IMAP", CommandStatus::Implemented),
    ("IMPORT", CommandStatus::Implemented),
    ("INS", CommandStatus::Implemented),
    ("IPO", CommandStatus::Implemented),
    ("JRNL", CommandStatus::Implemented),
    ("KALSHI", CommandStatus::Implemented),
    ("KEYS", CommandStatus::Implemented),
    ("KPI", CommandStatus::Implemented),
    ("LIQ", CommandStatus::Implemented),
    ("LOOK", CommandStatus::Implemented),
    ("MAP", CommandStatus::Implemented),
    ("MCP", CommandStatus::Implemented),
    ("MECO", CommandStatus::Implemented),
    ("MEMB", CommandStatus::Implemented),
    ("MGMT", CommandStatus::Implemented),
    ("MKT", CommandStatus::Implemented),
    ("MNA", CommandStatus::Implemented),
    ("MODL", CommandStatus::Implemented),
    ("MOST", CommandStatus::Implemented),
    ("N", CommandStatus::Implemented),
    ("NASK", CommandStatus::Implemented),
    ("NEFIN", CommandStatus::Implemented),
    ("NOTE", CommandStatus::Implemented),
    ("NOWC", CommandStatus::Implemented),
    ("NSIG", CommandStatus::Implemented),
    ("OBT", CommandStatus::Implemented),
    ("OMON", CommandStatus::Implemented),
    ("OPOS", CommandStatus::Implemented),
    ("OPTA", CommandStatus::Implemented),
    ("OVD", CommandStatus::Implemented),
    ("OVME", CommandStatus::Implemented),
    ("OWNN", CommandStatus::Implemented),
    ("PAIR", CommandStatus::Implemented),
    ("PLAN", CommandStatus::Implemented),
    ("POLY", CommandStatus::Implemented),
    ("PORT", CommandStatus::Implemented),
    ("PRED", CommandStatus::Implemented),
    ("QM", CommandStatus::Implemented),
    ("RA", CommandStatus::Implemented),
    ("RATG", CommandStatus::Implemented),
    ("REG", CommandStatus::Implemented),
    ("REGM", CommandStatus::Implemented),
    ("RELS", CommandStatus::Implemented),
    ("RMAP", CommandStatus::Implemented),
    ("RMSI", CommandStatus::Implemented),
    ("RMST", CommandStatus::Implemented),
    ("RPT", CommandStatus::Implemented),
    ("RRG", CommandStatus::Implemented),
    ("RTN", CommandStatus::Implemented),
    ("SCORE", CommandStatus::Implemented),
    ("SDIAG", CommandStatus::Implemented),
    ("SDRV", CommandStatus::Implemented),
    ("SEAS", CommandStatus::Implemented),
    ("SECF", CommandStatus::Implemented),
    ("SEGM", CommandStatus::Implemented),
    ("SET", CommandStatus::Implemented),
    ("SETOR", CommandStatus::Implemented),
    ("SI", CommandStatus::Implemented),
    ("SNAP", CommandStatus::Implemented),
    ("STAT", CommandStatus::Implemented),
    ("SWAP", CommandStatus::Implemented),
    ("SWPM", CommandStatus::Implemented),
    ("TAS", CommandStatus::Implemented),
    ("TD", CommandStatus::Implemented),
    ("TERMP", CommandStatus::Implemented),
    ("TOP", CommandStatus::Implemented),
    ("TRACE", CommandStatus::Implemented),
    ("TRAN", CommandStatus::Implemented),
    ("TREND", CommandStatus::Implemented),
    ("TSCR", CommandStatus::Implemented),
    ("TV", CommandStatus::Implemented),
    ("UDF", CommandStatus::Implemented),
    ("USD", CommandStatus::Implemented),
    ("VOLS", CommandStatus::Implemented),
    ("VTGT", CommandStatus::Implemented),
    ("VXC", CommandStatus::Implemented),
    ("WACC", CommandStatus::Implemented),
    ("WATCH", CommandStatus::Implemented),
    ("WEI", CommandStatus::Implemented),
    ("WEIF", CommandStatus::Implemented),
    ("WIRP", CommandStatus::Implemented),
    ("WL", CommandStatus::Implemented),
    ("WMA", CommandStatus::Implemented),
    ("WS", CommandStatus::Implemented),
    ("XL", CommandStatus::Implemented),
    ("YASQ", CommandStatus::Implemented),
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
                ("AIOD", CommandStatus::Implemented),
                ("AL", CommandStatus::Implemented),
                ("ALLQ", CommandStatus::Implemented),
                ("ALOC", CommandStatus::Implemented),
                ("ALRT", CommandStatus::Implemented),
                ("ANOM", CommandStatus::Implemented),
                ("ANR", CommandStatus::Implemented),
                ("ATTN", CommandStatus::Implemented),
                ("AUCT", CommandStatus::Implemented),
                ("BANKS", CommandStatus::Implemented),
                ("BAS", CommandStatus::Implemented),
                ("BECO", CommandStatus::Implemented),
                ("BENCH", CommandStatus::Implemented),
                ("BETA", CommandStatus::Implemented),
                ("BI", CommandStatus::Implemented),
                ("BOND", CommandStatus::Implemented),
                ("BRDTH", CommandStatus::Implemented),
                ("BRIEF", CommandStatus::Implemented),
                ("BRMFX", CommandStatus::Implemented),
                ("CALC", CommandStatus::Implemented),
                ("CDSW", CommandStatus::Implemented),
                ("CENB", CommandStatus::Implemented),
                ("CF", CommandStatus::Implemented),
                ("CFVL", CommandStatus::Implemented),
                ("CHANGE", CommandStatus::Implemented),
                ("CIX", CommandStatus::Implemented),
                ("CLOCK", CommandStatus::Implemented),
                ("CMD", CommandStatus::Implemented),
                ("CNPJ", CommandStatus::Implemented),
                ("CO2", CommandStatus::Implemented),
                ("COMM", CommandStatus::Implemented),
                ("COMP", CommandStatus::Implemented),
                ("CONNECT", CommandStatus::Implemented),
                ("CORM", CommandStatus::Implemented),
                ("CORR", CommandStatus::Implemented),
                ("COT", CommandStatus::Implemented),
                ("CRED", CommandStatus::Implemented),
                ("CROWD", CommandStatus::Implemented),
                ("CRPR", CommandStatus::Implemented),
                ("CRYP", CommandStatus::Implemented),
                ("CT", CommandStatus::Implemented),
                ("CYCL", CommandStatus::Implemented),
                ("DCF", CommandStatus::Implemented),
                ("DCFMC", CommandStatus::Implemented),
                ("DEB", CommandStatus::Implemented),
                ("DEFI", CommandStatus::Implemented),
                ("DES", CommandStatus::Implemented),
                ("DOM", CommandStatus::Implemented),
                ("DRAW", CommandStatus::Implemented),
                ("DSET", CommandStatus::Implemented),
                ("DVD", CommandStatus::Implemented),
                ("ECAL", CommandStatus::Implemented),
                ("ECFC", CommandStatus::Implemented),
                ("EE", CommandStatus::Implemented),
                ("EEG", CommandStatus::Implemented),
                ("EM", CommandStatus::Implemented),
                ("EQS", CommandStatus::Implemented),
                ("ERN", CommandStatus::Implemented),
                ("ERNM", CommandStatus::Implemented),
                ("EST", CommandStatus::Implemented),
                ("EVT", CommandStatus::Implemented),
                ("EVTS", CommandStatus::Implemented),
                ("FA", CommandStatus::Implemented),
                ("FAMA", CommandStatus::Implemented),
                ("FAV", CommandStatus::Implemented),
                ("FCOMP", CommandStatus::Implemented),
                ("FCST", CommandStatus::Implemented),
                ("FCTR", CommandStatus::Implemented),
                ("FDMT", CommandStatus::Implemented),
                ("FEDM", CommandStatus::Implemented),
                ("FEDS", CommandStatus::Implemented),
                ("FFLD", CommandStatus::Implemented),
                ("FFLOW", CommandStatus::Implemented),
                ("FG", CommandStatus::Implemented),
                ("FHLD", CommandStatus::Implemented),
                ("FII", CommandStatus::Implemented),
                ("FIIM", CommandStatus::Implemented),
                ("FIIS", CommandStatus::Implemented),
                ("FLDS", CommandStatus::Implemented),
                ("FLOW", CommandStatus::Implemented),
                ("FOCUS", CommandStatus::Implemented),
                ("FORM", CommandStatus::Implemented),
                ("FRD", CommandStatus::Implemented),
                ("FSCR", CommandStatus::Implemented),
                ("FUND", CommandStatus::Implemented),
                ("FUNDS", CommandStatus::Implemented),
                ("FUTOPT", CommandStatus::Implemented),
                ("FX", CommandStatus::Implemented),
                ("FXFC", CommandStatus::Implemented),
                ("FXFM", CommandStatus::Implemented),
                ("G", CommandStatus::Implemented),
                ("GC", CommandStatus::Implemented),
                ("GEO", CommandStatus::Implemented),
                ("GG", CommandStatus::Implemented),
                ("GICS", CommandStatus::Implemented),
                ("GIP", CommandStatus::Implemented),
                ("GLCO", CommandStatus::Implemented),
                ("GLIB", CommandStatus::Implemented),
                ("GMM", CommandStatus::Implemented),
                ("GN", CommandStatus::Implemented),
                ("GOVC", CommandStatus::Implemented),
                ("GR", CommandStatus::Implemented),
                ("GRID", CommandStatus::Implemented),
                ("GV", CommandStatus::Implemented),
                ("HALT", CommandStatus::Implemented),
                ("HDS", CommandStatus::Implemented),
                ("HELP", CommandStatus::Implemented),
                ("HMS", CommandStatus::Implemented),
                ("HOME", CommandStatus::Implemented),
                ("HP", CommandStatus::Implemented),
                ("HRH", CommandStatus::Implemented),
                ("HYPE", CommandStatus::Implemented),
                ("HYPO", CommandStatus::Implemented),
                ("IB", CommandStatus::Implemented),
                ("ICOMP", CommandStatus::Implemented),
                ("IDS", CommandStatus::Implemented),
                ("IMAP", CommandStatus::Implemented),
                ("IMPORT", CommandStatus::Implemented),
                ("INS", CommandStatus::Implemented),
                ("IPO", CommandStatus::Implemented),
                ("JRNL", CommandStatus::Implemented),
                ("KALSHI", CommandStatus::Implemented),
                ("KEYS", CommandStatus::Implemented),
                ("KPI", CommandStatus::Implemented),
                ("LIQ", CommandStatus::Implemented),
                ("LOOK", CommandStatus::Implemented),
                ("MAP", CommandStatus::Implemented),
                ("MCP", CommandStatus::Implemented),
                ("MECO", CommandStatus::Implemented),
                ("MEMB", CommandStatus::Implemented),
                ("MGMT", CommandStatus::Implemented),
                ("MKT", CommandStatus::Implemented),
                ("MNA", CommandStatus::Implemented),
                ("MODL", CommandStatus::Implemented),
                ("MOST", CommandStatus::Implemented),
                ("N", CommandStatus::Implemented),
                ("NASK", CommandStatus::Implemented),
                ("NEFIN", CommandStatus::Implemented),
                ("NOTE", CommandStatus::Implemented),
                ("NOWC", CommandStatus::Implemented),
                ("NSIG", CommandStatus::Implemented),
                ("OBT", CommandStatus::Implemented),
                ("OMON", CommandStatus::Implemented),
                ("OPOS", CommandStatus::Implemented),
                ("OPTA", CommandStatus::Implemented),
                ("OVD", CommandStatus::Implemented),
                ("OVME", CommandStatus::Implemented),
                ("OWNN", CommandStatus::Implemented),
                ("PAIR", CommandStatus::Implemented),
                ("PLAN", CommandStatus::Implemented),
                ("POLY", CommandStatus::Implemented),
                ("PORT", CommandStatus::Implemented),
                ("PRED", CommandStatus::Implemented),
                ("QM", CommandStatus::Implemented),
                ("RA", CommandStatus::Implemented),
                ("RATG", CommandStatus::Implemented),
                ("REG", CommandStatus::Implemented),
                ("REGM", CommandStatus::Implemented),
                ("RELS", CommandStatus::Implemented),
                ("RMAP", CommandStatus::Implemented),
                ("RMSI", CommandStatus::Implemented),
                ("RMST", CommandStatus::Implemented),
                ("RPT", CommandStatus::Implemented),
                ("RRG", CommandStatus::Implemented),
                ("RTN", CommandStatus::Implemented),
                ("SCORE", CommandStatus::Implemented),
                ("SDIAG", CommandStatus::Implemented),
                ("SDRV", CommandStatus::Implemented),
                ("SEAS", CommandStatus::Implemented),
                ("SECF", CommandStatus::Implemented),
                ("SEGM", CommandStatus::Implemented),
                ("SET", CommandStatus::Implemented),
                ("SETOR", CommandStatus::Implemented),
                ("SI", CommandStatus::Implemented),
                ("SNAP", CommandStatus::Implemented),
                ("STAT", CommandStatus::Implemented),
                ("SWAP", CommandStatus::Implemented),
                ("SWPM", CommandStatus::Implemented),
                ("TAS", CommandStatus::Implemented),
                ("TD", CommandStatus::Implemented),
                ("TERMP", CommandStatus::Implemented),
                ("TOP", CommandStatus::Implemented),
                ("TRACE", CommandStatus::Implemented),
                ("TRAN", CommandStatus::Implemented),
                ("TREND", CommandStatus::Implemented),
                ("TSCR", CommandStatus::Implemented),
                ("TV", CommandStatus::Implemented),
                ("UDF", CommandStatus::Implemented),
                ("USD", CommandStatus::Implemented),
                ("VOLS", CommandStatus::Implemented),
                ("VTGT", CommandStatus::Implemented),
                ("VXC", CommandStatus::Implemented),
                ("WACC", CommandStatus::Implemented),
                ("WATCH", CommandStatus::Implemented),
                ("WEI", CommandStatus::Implemented),
                ("WEIF", CommandStatus::Implemented),
                ("WIRP", CommandStatus::Implemented),
                ("WL", CommandStatus::Implemented),
                ("WMA", CommandStatus::Implemented),
                ("WS", CommandStatus::Implemented),
                ("XL", CommandStatus::Implemented),
                ("YASQ", CommandStatus::Implemented),
            ]
        );
        assert_eq!(status_of("ENT"), CommandStatus::Planned);
    }

    #[test]
    fn registry_attributes_agree_with_the_table() {
        assert_eq!(REGISTERED.len(), 219);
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
        assert_eq!(lookup(TABLE, "MT5"), CommandStatus::Planned);
        assert_eq!(lookup(TABLE, ""), CommandStatus::Planned);
        assert_eq!(status_of("DES"), CommandStatus::Implemented);
        assert_eq!(status_of("MT5"), CommandStatus::Planned);
    }
}
