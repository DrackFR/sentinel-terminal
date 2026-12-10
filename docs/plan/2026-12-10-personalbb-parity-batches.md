# PersonalBB parity: catalog growth and batch plan (2026-12-10)

Source audit: `docs/research/2026-12-10-personalbb-parity.md` (284 PersonalBB codes → 12 redundant, 7 not applicable, 265 distinct; 143 had no Sentinel code).

Owner decision (2026-12-10): add every missing PersonalBB function to the Sentinel catalog **except the KRNS AI agents** (ARGOS, ATHENA, ATLAS, CLIO, DELPHI, ERA, GAIA, HERMES, MNEME, PHEME, PLUTO, THEMIS). That adds **131 codes** (85 → 216). The owner has a **brapi Pro** key, so brapi Pro data (B3 options, funds, FIIs, company v2) is in scope.

Renamed on the way in (the PersonalBB name is taken by a different Sentinel function):
- PersonalBB `G` (saved-chart library) → **GLIB**
- PersonalBB `CALC` (formula workbench over macro series) → **FORM**

## Order

The order follows the way the app is used and what each step needs from the one before: the shell and tools first, then the market, the company, its valuation, quant work on top of prices and fundamentals, the portfolio that uses all of it, then rates and macro, news and alternative data, and AI last.

Each batch also builds the unbuilt Sentinel codes that belong to it (marked *) and closes the partial coverage listed for it.

| # | Batch | New codes | Also |
|---|---|---|---|
| I | Shell and tools | FAV, RTN, SNAP, CLOCK, IMPORT, XL, FLDS, GLIB | WL*, MKT* |
| J | Charts and breadth | SEAS, CIX, BRDTH, GMM, HOME | GV*, GR*, GN*, GG*, HRH*, HMS* |
| K | B3 derivatives and commodities (brapi Pro) | COMM, CT, CFVL, FUTOPT, OPTA, VXC, DSET, DEFI | COT*, FG*; B3 options in OMON, OVD, OVME |
| L | Funds and FIIs (brapi Pro) | FII, FIIS, FIIM, FUND, FUNDS, FFLOW, FSCR, FCOMP, ICOMP, MEMB, CROWD | |
| M | Company profile and ownership | COMP, SEGM, OWNN, FDMT, MGMT, FH, INS, FHLD, FHLDU, RELS, IDS, CNPJ | CVM controlling and 5% holders in HDS |
| N | Company events, credit and alternative data | SETOR, MNA, RATG, BANKS, GOVC, CO2, SKPI, ALTD, ATTN, REGS | SPLC* |
| O | Estimates and valuation | EST, MODL, ERNM, WACC, DCF, DCFMC, FFLD, SCORE | KPI_EXT* |
| P | Quant I: statistics | CORR, CORM, REG, SDIAG, DRAW, VOLS, DVOL, ANOM, EVTS, FCST | |
| Q | Quant II: factors, screens, back-tests | BENCH, NEFIN, FAMA, FCTR, TSCR, RRG, RMAP, REGM, PAIR, HYPO, OBT | |
| R | Portfolio and research | ALOC, VTGT, PLAN, LOOK, RMSI, RMST, UDF | PORT*, JRNL* |
| S | Brazil rates and credit | SWAP, BOND, TD, DEB, AUCT, CRED, CRPR, TERMP, TRACE | BR curves in GC |
| T | FX and global flows | USD, LIQ, FLOW, FXFC, FXFM, FRD, BRMFX, SDRV, BNEF, FEDS | FX contributors in ALLQ |
| U | Macro economy | CYCL, NOWC, WMA, ECFC, BECO, FEDM, ALT, SMF, FORM | WEIF*, GTM*, wider MECO list |
| V | Maps, trade and pricers | YASQ, CDSW, SWPM, TV | MAP*, GEO*, TRAN* |
| W | News signals and AI tools (not agents) | BI, NSIG, ALRT, AIOD, BRIEF, WATCH, RPT, IB | NASK*, WIDGETS* |
| X | SQuant cockpit | | QNT*, MATRIX*, MCP* (old SQuant PRs #82, #83, #88, #111, #113, #116) |
| — | Blocked | MT5 (needs a local MetaTrader terminal) | ENT (licensing model), BAS (licensed data) |

Totals: 131 new codes (130 in batches I–W, plus MT5), on top of the Sentinel codes still unbuilt.
