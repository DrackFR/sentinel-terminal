# PersonalBB → Sentinel function parity

Read-only audit, 2026-12-09. PersonalBB: `apps/desktop/src/shell/fncats.ts` FN_CATS (284 codes) and the `register({...})` calls in `apps/desktop/src/functions/*.ts` (help text + render code), sources from `sidecar/src/personalbb_worker` (modules and `sources/*.py`). Sentinel: `crates/sentinel-core/src/commands.rs` (85 codes), `apps/desktop/src/command-bar/catalog.ts` titles/keywords, the widget headers, and SPEC-0021/0023/0024. Implemented codes were read from `feat/equities-batch-h` (PR #145, batches F/G/H on top of `main`): 85 codes, 60 Implemented and 25 Planned (`crates/sentinel-core/src/command_status.rs`).

## Summary counts

| Metric | Count |
|---|---|
| PersonalBB codes (FN_CATS) | 284 |
| Redundant (same function as another code) | 12 |
| Distinct functions | 272 |
| Not applicable to Sentinel | 7 |
| **Distinct applicable** | **265** |
| Covered by an Implemented Sentinel code | 46 |
| Covered by a planned (unbuilt) Sentinel code | 30 |
| Partial (core not there) | 46 (30 on implemented codes, 16 on planned codes) |
| Missing (no Sentinel code) | 143 |

Check: 46 + 30 + 46 + 143 = 265 = distinct applicable.

## 1. Redundancy groups (counted: canonical ← redundant)

Strict rule: counted only when the code path or the computation is the same (redirect, same renderer, same endpoint with a fixed parameter, a sub-view of another function's output).

- **IMAP** ← MMAP: MMAP: same renderMap(); only the home index differs (IBOV vs SPX)
- **CHART** ← GPC, GPO, HS, GPTR, SERIES: GPC: v.run(CHART + candles/MA/volume/events preset); GPO: v.run(CHART + OHLC bars preset); HS: v.run("A CHART VS B … SPREAD SHOWRATIO"); functionally Sentinel GR (planned); GPTR: v.run(CHART + total-return preset); SERIES: same renderDaily() as CHART with a macro series id instead of a ticker
- **FCTR** ← FACT: FACT: FCTR is built on FACT's point-in-time panel and shows the same long–short factor returns plus more factors
- **HYPO** ← REIA: REIA: same /api/hypo spec+run; HYPO already has the AI text→spec step
- **ATTR** ← ATTD: ATTD: "the same computation as ATTR" (/api/attr), dashboard layout
- **NEWS** ← CN: CN: NEWS feed with the ticker as a fixed parameter (/api/news?ticker=) + DOCS rows; both carry alias N
- **DS** ← NSE: NSE: DS searches the same local FTS index (plus EDGAR/central banks)
- **ASK** ← ASKV: ASKV: panel of one ASK answer

Near-duplicates **not counted** (same topic and overlapping output, but a different source, engine or analysis; each group is a candidate to merge into one Sentinel function):

- BT ~ RBT (rule back-test on one security; RBT's rules are a subset of BT's, separate engines `rulebt.py` / `bt_engine.py`)
- CFTC ~ COTR (same weekly CFTC report; disaggregated ranking vs legacy-report layout)
- COMP ~ FDMT (COMP's metrics over typed tickers or the portfolio; different brapi endpoint)
- MEMB ~ ICOMP (official B3 portfolio of the day vs composition approximated from the tracking ETF)
- FSCR ~ FIIS ~ FUNDS ~ FIIM list (listed-fund screens: brapi v2 screener vs brapi Pro lists vs CVM monthly reports)
- BQNT ~ NB (both open a notebook environment on the local store)
- ECON ~ MACRO (MACRO is a 7-tile BR/US board of ECON's series)
- DESC ~ TEAR ~ GD (one-security overview: description, printable one-pager, tile dashboard)
- GEQS/XSCR ~ DELPHI (DELPHI is an AI text→screen front-end for them)
- NTRD ~ ATTN (NTRD's reader-activity tab ranks the same Wikipedia views ATTN charts per ticker)
- OPT ~ OPTUS (OPT on a .US security renders OPTUS; kept separate because they are different markets/sources)

## 2. Not applicable to Sentinel (7)

- **FONTS**: font picker (PBB UI chrome)
- **STATUS**: PBB worker diagnostics (dirs, cache cap, row counts)
- **PTIM**: PBB render-timing dev tool
- **USERS**: Supabase accounts, licences, activation keys
- **TSDB**: PBB collector store budget/retention
- **BFLD**: brapi API field dictionary (developer reference)
- **APIDOC**: reference of PBB's own worker HTTP API

Everything else is applicable, including PersonalBB-flavoured tools that have a local-first meaning (LP, SNAP, XL, QL, IMPORT, FLDS, TV, IB).

## 3. Source legend

OFF = official or free API/file (central banks, statistics agencies, CVM/SEC/B3 files, FRED/Finnhub/Tiingo free keys, exchange public APIs such as Hyperliquid/Kalshi/Polymarket/Deribit/CoinGecko/DefiLlama, public RSS) · BRAPI = brapi (Pro available) · PU = personal-use scraped source (Yahoo, TradingView scanner/calendar, Cboe delayed, Nasdaq, FXStreet, ForexFactory, Wikipedia lists, StockTwits, Google Trends) · MT5 = local MetaTrader 5 terminal · LLM = AI model · COMP = pure computation over data other functions already hold (prices from brapi/COTAHIST and Tiingo/Yahoo, CVM/SEC statements) · LOCAL = the user's own data or app-local state · OTHER = third-party licence or user-supplied streams (FactSet, TV links). Mixed sources are joined with +, primary first.

## 4. Full table (284 codes)

| Code | Category | Canonical / redundant-of | Applicable | Source | Sentinel status | Note |
|---|---|---|---|---|---|---|
| W | Markets | canonical | yes | BRAPI+PU | Implemented: QM | security monitor with named lists (list management itself = planned WL) |
| WLIB | Markets | canonical | yes | LOCAL | Planned: WL | worksheet (W list) library |
| WSL | Markets | canonical | yes | PU | Planned: WL | sample worksheets; tiles from TradingView |
| MKT | Markets | canonical | yes | PU+OFF | Planned: MKT | big-tile overview (Yahoo/Tiingo/Finnhub quotes, Treasury yields) |
| GICS | Markets | canonical | yes | PU | Partial (impl.): GICS | PBB ranks the 11 SPDR sector ETFs and B3 sectors by return; Sentinel GICS is a TradingView taxonomy tree (sector performance only via IMAP) |
| MOST | Markets | canonical | yes | BRAPI+PU+OFF | Implemented: MOST | brapi ranking, TradingView scanner, CoinGecko |
| WEI | Markets | canonical | yes | PU+OFF | Implemented: WEI | Yahoo/Tiingo indices |
| MMAP | Markets | = IMAP | yes | — | — | same renderMap(); only the home index differs (IBOV vs SPX) |
| IMAP | Markets | canonical | yes | BRAPI+PU | Implemented: IMAP | B3 via brapi, US via TradingView scanner |
| GMM | Markets | canonical | yes | BRAPI+OFF | **Missing** | cross-asset movers by period (could live in planned MKT) |
| BRDTH | Markets | canonical | yes | COMP | **Missing** | B3 breadth (A/D, McClellan) on brapi/COTAHIST bars |
| CRYPTO | Markets | canonical | yes | OFF | Implemented: CRYP | CoinGecko |
| PERP | Markets | canonical | yes | OFF | Partial (impl.): HYPE | PBB lists every Hyperliquid/HIP-3/Polymarket perp; Sentinel HYPE is one contract's detail |
| DOM | Markets | canonical | yes | OFF | Implemented: DOM | Hyperliquid book |
| TAS | Markets | canonical | yes | OFF | Implemented: TAS | Hyperliquid tape |
| MT5 | Markets | canonical | yes | MT5 | **Missing** | broker MetaTrader 5 as a read-only B3 real-time feed |
| PRED | Markets | canonical | yes | OFF | Implemented: POLY+KALSHI | Kalshi/Polymarket public APIs |
| DEFI | Markets | canonical | yes | OFF | **Missing** | DefiLlama TVL/protocols/stablecoins; only its Fear & Greed tile maps to planned FG |
| GLCO | Markets | canonical | yes | PU+BRAPI | Implemented: GLCO | Yahoo futures + brapi B3 futures |
| COMM | Markets | canonical | yes | PU+OFF | **Missing** | commodity product catalogue (Yahoo, ICE, CFTC) |
| CT | Markets | canonical | yes | PU | **Missing** | all listed maturities of a non-B3 future (B3 roots redirect to FUT) |
| CCRV | Markets | canonical | yes | PU+BRAPI | Partial (planned): GC | GC's catalog scope includes Cmd/Fut curves, but built GC serves rates curves only |
| CFVL | Markets | canonical | yes | PU+COMP | **Missing** | futures-implied swap/strip matrix |
| LINE | Markets | canonical | yes | OFF | Partial (planned): GTM | physical commodity flows (ENTSOG, EIA, Comex Stat, Comtrade, PortWatch) |
| DSET | Markets | canonical | yes | OFF | **Missing** | dataset library and pivot (EIA, JODI, Eurostat, USDA…) |
| CFTC | Markets | canonical | yes | OFF | Planned: COT | CFTC COT positioning screen (PBB code COT is something else: quote table) |
| COTR | Markets | canonical | yes | OFF | Planned: COT | near-duplicate of CFTC (legacy-report layout of the same weekly COT) |
| FUT | Markets | canonical | yes | BRAPI | Partial (impl.): GC | DI1 curve covered by GC; other B3 futures roots not |
| FUTOPT | Markets | canonical | yes | BRAPI | **Missing** | B3 options on futures |
| OPT | Markets | canonical | yes | BRAPI+PU | Partial (impl.): OMON | US chains covered; the B3 chain (brapi Pro) is not — Sentinel OMON says B3 has no source |
| OPTA | Markets | canonical | yes | BRAPI | **Missing** | B3 OI/GEX aggregates; SPEC-0036 proposes OPOS (not in the 85) |
| OPTUS | Markets | canonical | yes | PU | Implemented: OMON | Cboe delayed / Yahoo / Nasdaq chain |
| OSTR | Markets | canonical | yes | BRAPI+PU | Partial (impl.): OVME | multi-leg strategy payoff; OVME prices single options |
| VXC | Markets | canonical | yes | OFF | **Missing** | VIX futures curve from CFE settlements |
| FII | Markets | canonical | yes | BRAPI | **Missing** | FII sheet (brapi Pro) |
| FIIS | Markets | canonical | yes | BRAPI | **Missing** | FII list/screen (near-dup of FSCR type=FII) |
| FIIM | Markets | canonical | yes | OFF | **Missing** | CVM FII monthly reports |
| FUND | Markets | canonical | yes | BRAPI | **Missing** | listed non-FII fund sheet |
| FUNDS | Markets | canonical | yes | BRAPI | **Missing** | FI-Infra/FIAGRO/FIDC/FIP list (near-dup of FSCR) |
| FFLOW | Markets | canonical | yes | OFF | **Missing** | CVM daily fund flows |
| MEMB | Markets | canonical | yes | OFF | **Missing** | B3 index portfolio of the day |
| HP | Markets | canonical | yes | BRAPI+PU | Implemented: HP |  |
| COT | Markets | canonical | yes | BRAPI+PU | Implemented: QM | fixed-section quote table; NB PBB COT ≠ Sentinel COT (CFTC) |
| CIX | Markets | canonical | yes | COMP | **Missing** | custom basket index builder |
| HOME | Markets | canonical | yes | COMP | **Missing** | start-of-day "needs attention" list |
| CHART | Charts | canonical | yes | BRAPI+PU | Implemented: G | intraday ranges also = GIP |
| G | Charts | canonical | yes | LOCAL | **Missing** | saved charts library (Sentinel G is the chart itself) |
| GPC | Charts | = CHART | yes | — | — | v.run(CHART + candles/MA/volume/events preset) |
| GPO | Charts | = CHART | yes | — | — | v.run(CHART + OHLC bars preset) |
| HS | Charts | = CHART | yes | — | — | v.run("A CHART VS B … SPREAD SHOWRATIO"); functionally Sentinel GR (planned) |
| GPTR | Charts | = CHART | yes | — | — | v.run(CHART + total-return preset) |
| SERIES | Charts | = CHART | yes | — | — | same renderDaily() as CHART with a macro series id instead of a ticker |
| CGRID | Charts | canonical | yes | BRAPI+PU | Implemented: GRID |  |
| GD | Charts | canonical | yes | BRAPI+PU | Partial (impl.): DES | one-security tile dashboard (vol, IV, peers, filings) |
| SEAS | Charts | canonical | yes | COMP | **Missing** | seasonality chart |
| TRA | Charts | canonical | yes | BRAPI+PU | Planned: HMS | total-return comparison of up to 8 securities |
| FQ | Charts | canonical | yes | BRAPI+PU | Partial (impl.): QM | one ticker as a giant number |
| DESC | Company | canonical | yes | BRAPI+OFF+PU | Implemented: DES |  |
| FIN | Company | canonical | yes | OFF | Implemented: FA | CVM/SEC as filed |
| DIV | Company | canonical | yes | BRAPI+OFF | Implemented: DVD | brapi/Tiingo (Sentinel uses Yahoo; JCP not split out) |
| DOCS | Company | canonical | yes | OFF | Implemented: CF | CVM IPE filings |
| COMP | Company | canonical | yes | BRAPI+PU | **Missing** | comparables (brapi Pro / TradingView / filings) |
| EST | Company | canonical | yes | LOCAL | **Missing** | user's own estimates and surprise |
| EE | Company | canonical | yes | PU | Implemented: EE | Yahoo |
| EEG | Company | canonical | yes | PU+BRAPI | Implemented: EEG |  |
| EM | Company | canonical | yes | OFF | Implemented: EM |  |
| ANR | Company | canonical | yes | PU | Implemented: ANR | Yahoo |
| MODL | Company | canonical | yes | LOCAL | **Missing** | consensus model of own/named estimates |
| ERN | Company | canonical | yes | OFF | Implemented: ERN | PBB: official CVM calendar/Finnhub/SEC; Sentinel: Yahoo |
| ERNM | Company | canonical | yes | COMP | **Missing** | earnings implied move (options) vs history |
| INS | Company | canonical | yes | BRAPI+OFF | **Missing** | insiders (CVM, SEC Form 4) |
| HDS | Company | canonical | yes | BRAPI+OFF | Partial (impl.): HDS | Sentinel = Yahoo top holders; no B3 FRE controllers/5% holders |
| HDSI | Company | canonical | yes | OFF | Partial (impl.): HDS | full SEC 13F with quarter changes |
| FHLD | Company | canonical | yes | BRAPI+OFF | **Missing** | funds holding the stock (CVM CDA) |
| FHLDU | Company | canonical | yes | OFF | **Missing** | US N-PORT holders |
| WACC | Company | canonical | yes | COMP | **Missing** |  |
| DCF | Company | canonical | yes | COMP | **Missing** |  |
| DCFMC | Company | canonical | yes | COMP | **Missing** |  |
| FFLD | Company | canonical | yes | COMP | **Missing** | valuation football field |
| SCORE | Company | canonical | yes | COMP | **Missing** | Piotroski/Altman/Beneish; SPEC-0035 (no catalog code) |
| RELS | Company | canonical | yes | BRAPI+OFF | **Missing** | related securities / capital structure |
| SI | Company | canonical | yes | OFF | Partial (impl.): SI | Sentinel SI is US-only (Yahoo); PBB core is B3 BTC lending + FINRA |
| SCREEN | Company | canonical | yes | OFF | Implemented: EQS | CVM-DFP expression screen; EQS screens B3 fundamentals via TradingView |
| GEQS | Company | canonical | yes | PU | Implemented: EQS | TradingView scanner |
| XSCR | Company | canonical | yes | OFF | Implemented: EQS | SEC XBRL frames screen (EQS covers US fundamentals screening) |
| DVDCAL | Company | canonical | yes | BRAPI | Partial (impl.): DVD | cross-list dividend calendar; DVD is per security |
| RATG | Company | canonical | yes | OFF+LLM | **Missing** | rating-agency reports on CVM IPE |
| MNA | Company | canonical | yes | OFF | **Missing** | M&A deal scanner (SEC/CVM) |
| TEAR | Company | canonical | yes | BRAPI+OFF | Partial (impl.): DES | printable one-pager (SPEC-0023's TEAR is an RMS tearsheet, not in the 85) |
| CACS | Company | canonical | yes | OFF+BRAPI | Implemented: EVT |  |
| MGMT | Company | canonical | yes | OFF | **Missing** | management, board, pay (CVM FRE) |
| FH | Company | canonical | yes | OTHER | **Missing** | FactSet (own licence) |
| SETOR | Company | canonical | yes | OFF+BRAPI | **Missing** | B3 sector panel with multiples |
| TRNS | Company | canonical | yes | OFF | Planned: TRAN |  |
| THEMIS | Company | canonical | yes | COMP+LLM | **Missing** | accounting forensics |
| SKPI | Company | canonical | yes | OFF | **Missing** | regulator sector KPIs (ANAC, ANS, ANATEL, ANP, SUSEP, CONAB) |
| ALTD | Company | canonical | yes | OFF+PU | **Missing** | company alt data (8-K KPIs, Google Trends, Wikipedia) |
| IDS | Company | canonical | yes | OFF | **Missing** | identifier crosswalk; SPEC-0025 entity resolution has no code |
| CNPJ | Company | canonical | yes | OFF | **Missing** | Receita Federal CNPJ registry |
| GOVC | Company | canonical | yes | OFF | **Missing** | government contracts (PNCP, CGU) |
| CO2 | Company | canonical | yes | OFF | **Missing** | Climate TRACE emissions |
| SPLC | Company | canonical | yes | OFF+PU+LLM | Planned: SPLC |  |
| SEGM | Company | canonical | yes | BRAPI | **Missing** | revenue by segment (brapi v2) |
| OWNN | Company | canonical | yes | BRAPI | **Missing** | ownership network (brapi v2) |
| FDMT | Company | canonical | yes | BRAPI | **Missing** | near-dup of COMP (same metrics over typed tickers/portfolio) |
| BETA | Quant | canonical | yes | COMP | Implemented: BETA |  |
| CORR | Quant | canonical | yes | COMP | **Missing** |  |
| REG | Quant | canonical | yes | COMP | **Missing** |  |
| STAT | Quant | canonical | yes | COMP | Implemented: STAT |  |
| SDIAG | Quant | canonical | yes | COMP | **Missing** |  |
| HRH | Quant | canonical | yes | COMP | Planned: HRH |  |
| FACT | Quant | = FCTR | yes | — | — | FCTR is built on FACT's point-in-time panel and shows the same long–short factor returns plus more factors |
| BENCH | Quant | canonical | yes | COMP | **Missing** | factor-test bench |
| NEFIN | Quant | canonical | yes | OFF | **Missing** | NEFIN-USP factors |
| BTST | Quant | canonical | yes | COMP | Partial (planned): PORT | portfolio back-test ≈ PORT Optimize › Backtest tab |
| BT | Quant | canonical | yes | COMP | Partial (planned): QNT | GUI rule back-tester/optimiser; SPEC-0022 proposes a BT code (not in the 85) |
| PORTOPT | Quant | canonical | yes | COMP | Planned: PORT | PORT Optimize |
| EVTS | Quant | canonical | yes | COMP | **Missing** | event study |
| OBT | Quant | canonical | yes | BRAPI | **Missing** | option back-test; PBB alias OVME clashes with Sentinel OVME |
| HIVG | Quant | canonical | yes | OFF+BRAPI | Planned: GV | implied vs realised vol |
| NB | Quant | canonical | yes | LOCAL | Planned: QNT | near-dup of BQNT (both launch notebooks) |
| BQNT | Quant | canonical | yes | LOCAL | Planned: QNT |  |
| BQAP | Quant | canonical | yes | LOCAL | Planned: WIDGETS |  |
| ALGO | Quant | canonical | yes | COMP | Partial (planned): QNT | LEAN algorithms |
| FCST | Quant | canonical | yes | COMP | **Missing** |  |
| TSCR | Quant | canonical | yes | COMP | **Missing** | technical screen |
| GARCH | Quant | canonical | yes | COMP | Partial (planned): GV |  |
| VOLS | Quant | canonical | yes | COMP | **Missing** |  |
| REGM | Quant | canonical | yes | COMP | **Missing** |  |
| VCON | Quant | canonical | yes | COMP | Partial (planned): GV |  |
| RMAP | Quant | canonical | yes | COMP | **Missing** |  |
| RRG | Quant | canonical | yes | COMP | **Missing** | SPEC-0022 proposes RRG (not in the 85) |
| CORM | Quant | canonical | yes | COMP | **Missing** |  |
| ANOM | Quant | canonical | yes | COMP | **Missing** |  |
| DRAW | Quant | canonical | yes | COMP+OFF | **Missing** |  |
| PAIR | Quant | canonical | yes | COMP | **Missing** | cointegration (planned GR shows only the ratio) |
| HYPO | Quant | canonical | yes | COMP+LLM | **Missing** |  |
| RBT | Quant | canonical | yes | COMP | Partial (planned): QNT | near-dup of BT (subset of its rules, separate engine) |
| IVS | Quant | canonical | yes | BRAPI+OFF | Partial (impl.): OVD | OVD has smile/term for Yahoo chains; no B3 surface, no 3D |
| DVOL | Quant | canonical | yes | OFF | **Missing** | Deribit crypto vol |
| FCTR | Quant | canonical | yes | COMP | **Missing** | Brazil factors + loadings |
| FAMA | Quant | canonical | yes | OFF | **Missing** | Kenneth French library |
| REIA | Quant | = HYPO | yes | — | — | same /api/hypo spec+run; HYPO already has the AI text→spec step |
| PLUTO | Quant | canonical | yes | COMP+PU+LLM | **Missing** |  |
| PORT | Risk & Portfolio | canonical | yes | LOCAL | Planned: PORT |  |
| ALOC | Risk & Portfolio | canonical | yes | LOCAL | **Missing** | target allocation / drift |
| LEDGER | Risk & Portfolio | canonical | yes | LOCAL | Planned: PORT | PRTU holdings manager |
| PERF | Risk & Portfolio | canonical | yes | COMP | Planned: PORT |  |
| RISK | Risk & Portfolio | canonical | yes | COMP | Planned: PORT |  |
| ATTR | Risk & Portfolio | canonical | yes | COMP | Planned: PORT |  |
| EXPO | Risk & Portfolio | canonical | yes | COMP | Planned: PORT |  |
| FRSK | Risk & Portfolio | canonical | yes | COMP+OFF | Planned: PORT |  |
| SCEN | Risk & Portfolio | canonical | yes | COMP | Planned: PORT |  |
| TEV | Risk & Portfolio | canonical | yes | COMP | Planned: PORT |  |
| POPT | Risk & Portfolio | canonical | yes | COMP | Planned: PORT |  |
| ATTD | Risk & Portfolio | = ATTR | yes | — | — | "the same computation as ATTR" (/api/attr), dashboard layout |
| VTGT | Risk & Portfolio | canonical | yes | COMP | **Missing** | vol targeting |
| TESE | Risk & Portfolio | canonical | yes | LOCAL | Planned: JRNL |  |
| DECI | Risk & Portfolio | canonical | yes | LOCAL | Planned: JRNL |  |
| RMS | Company | canonical | yes | LOCAL | Partial (planned): JRNL | RMS hub is spec'd in SPEC-0023 but not in the 85 |
| RMSI | Company | canonical | yes | LOCAL | **Missing** | idea pipeline; SPEC-0023 IDEA (not in the 85) |
| RMST | Company | canonical | yes | LOCAL | **Missing** | research tearsheet; SPEC-0023 TEAR (not in the 85) |
| NOTE | Company | canonical | yes | LOCAL | Implemented: NOTE | Sentinel NOTE is simpler (no templates/versions/export) |
| UDF | Company | canonical | yes | LOCAL | **Missing** | custom data fields |
| PLAN | Risk & Portfolio | canonical | yes | COMP | **Missing** |  |
| ERA | Risk & Portfolio | canonical | yes | COMP+OFF+LLM | **Missing** |  |
| ARGOS | Risk & Portfolio | canonical | yes | COMP+LLM | **Missing** |  |
| MACRO | Rates, FX & Macro | canonical | yes | OFF | Implemented: MECO |  |
| CURVE | Rates, FX & Macro | canonical | yes | BRAPI+OFF | Implemented: GC |  |
| YIELDS | Rates, FX & Macro | canonical | yes | OFF | Partial (impl.): GC | 2y/10y by country (GC has US + BR only) |
| FOCUS | Rates, FX & Macro | canonical | yes | OFF | Implemented: FOCUS |  |
| ECON | Rates, FX & Macro | canonical | yes | OFF | Implemented: MECO | BR/US core covered; IMF WEO other countries not |
| CAL | Rates, FX & Macro | canonical | yes | OFF+PU | Implemented: ECAL |  |
| CALC | Rates, FX & Macro | canonical | yes | COMP | **Missing** | series-formula workbench; Sentinel CALC is a plain calculator |
| WIRP | Rates, FX & Macro | canonical | yes | BRAPI+OFF | Implemented: WIRP |  |
| SWAP | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| CENB | Rates, FX & Macro | canonical | yes | OFF | Implemented: CENB |  |
| VINT | Rates, FX & Macro | canonical | yes | OFF | Partial (impl.): MECO | MECO marks revisions/vintage; no vintage chart |
| BOND | Rates, FX & Macro | canonical | yes | COMP | **Missing** |  |
| TD | Rates, FX & Macro | canonical | yes | BRAPI | **Missing** |  |
| DEB | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| AUCT | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| CYCL | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| INFL | Rates, FX & Macro | canonical | yes | OFF | Partial (impl.): MECO | headline only; no groups/cores |
| SURP | Rates, FX & Macro | canonical | yes | OFF+PU | Partial (impl.): ECAL | survey vs actual only; no surprise history/reaction |
| NOWC | Rates, FX & Macro | canonical | yes | COMP | **Missing** |  |
| TERMP | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| CRED | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| CRPR | Rates, FX & Macro | canonical | yes | PU | **Missing** | sovereign ratings (Wikipedia, countryeconomy) |
| USD | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| LIQ | Rates, FX & Macro | canonical | yes | COMP | **Missing** |  |
| FLOW | Rates, FX & Macro | canonical | yes | OFF | **Missing** | investor-type flow (planned BAS is broker-level, different) |
| CROSS | Rates, FX & Macro | canonical | yes | OFF | Partial (impl.): FX | official-fixing cross matrix |
| FXIP | Rates, FX & Macro | canonical | yes | PU+OFF | Implemented: FX |  |
| FXFC | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| FXFM | Rates, FX & Macro | canonical | yes | OFF+COMP | **Missing** |  |
| FRD | Rates, FX & Macro | canonical | yes | PU+OFF | **Missing** | FX forwards |
| BRMFX | Rates, FX & Macro | canonical | yes | BRAPI | **Missing** |  |
| WMA | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| ECFC | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| ECTR | Rates, FX & Macro | canonical | yes | OFF | Planned: GTM |  |
| ECST | Rates, FX & Macro | canonical | yes | OFF | Partial (impl.): MECO | country concept tree, many countries |
| BECO | Rates, FX & Macro | canonical | yes | COMP+OFF | **Missing** |  |
| FEDS | Rates, FX & Macro | canonical | yes | OFF+COMP | **Missing** |  |
| ALLQ | Rates, FX & Macro | canonical | yes | PU+OFF | Partial (impl.): ALLQ | PBB = FX pair across contributors/fixings; Sentinel ALLQ = crypto venues and ADR/BDR lines |
| FXCA | Rates, FX & Macro | canonical | yes | PU+OFF | Partial (impl.): FX | amount converter |
| WCR | Rates, FX & Macro | canonical | yes | PU | Implemented: FX |  |
| DMMV | Rates, FX & Macro | canonical | yes | PU | Partial (impl.): FX | multi-period moves vs a base |
| OVML | Rates, FX & Macro | canonical | yes | COMP+OFF | Partial (impl.): OVME | OVME is single-leg equity BSM; no FX Garman-Kohlhagen/multi-leg |
| SDRV | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| BNEF | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| ALT | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| SMF | Rates, FX & Macro | canonical | yes | OFF+LOCAL | **Missing** |  |
| ATLAS | Rates, FX & Macro | canonical | yes | COMP+LLM | **Missing** |  |
| MAPS | Rates, FX & Macro | canonical | yes | OFF | Planned: MAP |  |
| NEWS | News & AI | canonical | yes | OFF | Implemented: N | public RSS feeds |
| TOP | News & AI | canonical | yes | OFF | Implemented: TOP |  |
| FIRS | News & AI | canonical | yes | OFF+PU | Partial (impl.): N | desk-segmented wire with 8-K filings |
| CN | News & AI | = NEWS | yes | — | — | NEWS feed with the ticker as a fixed parameter (/api/news?ticker=) + DOCS rows; both carry alias N |
| BI | News & AI | canonical | yes | OFF | **Missing** |  |
| DS | News & AI | canonical | yes | OFF+LOCAL | Partial (impl.): CF | EDGAR FTS + CVM + local corpus search |
| DOCV | News & AI | canonical | yes | OFF | Partial (impl.): CF | in-app document reader/annotations |
| NSE | News & AI | = DS | yes | — | — | DS searches the same local FTS index (plus EDGAR/central banks) |
| SEAR | News & AI | canonical | yes | LOCAL+LLM | Partial (impl.): SECF | search page + AI page |
| NSIG | News & AI | canonical | yes | COMP+OFF | **Missing** |  |
| NTRD | News & AI | canonical | yes | OFF+PU | Partial (impl.): TREND | TREND = Yahoo trending tickers |
| BRIEF | News & AI | canonical | yes | COMP+LLM | **Missing** |  |
| AIOD | News & AI | canonical | yes | COMP | **Missing** |  |
| ATTN | News & AI | canonical | yes | OFF | **Missing** |  |
| TV | News & AI | canonical | yes | OTHER | **Missing** | user-supplied HLS/YouTube streams |
| ALRT | News & AI | canonical | yes | OFF | **Missing** | filing alerts (AL is price/day-change only) |
| SALT | News & AI | canonical | yes | COMP | Implemented: AL | price/day-change rules covered; news/volume/52w rules not |
| WATCH | News & AI | canonical | yes | LLM | **Missing** |  |
| IB | News & AI | canonical | yes | LOCAL+LLM | **Missing** |  |
| ASK | News & AI | canonical | yes | LLM | Planned: NASK |  |
| ASKV | News & AI | = ASK | yes | — | — | panel of one ASK answer |
| AIP | News & AI | canonical | yes | LLM | Partial (planned): NASK |  |
| RPT | News & AI | canonical | yes | LLM | **Missing** |  |
| HERMES | News & AI | canonical | yes | COMP | **Missing** |  |
| CLIO | News & AI | canonical | yes | COMP+LLM | **Missing** |  |
| GAIA | News & AI | canonical | yes | COMP+LLM | **Missing** |  |
| PHEME | News & AI | canonical | yes | COMP | **Missing** |  |
| MNEME | News & AI | canonical | yes | COMP | **Missing** |  |
| ATHENA | News & AI | canonical | yes | LLM | **Missing** |  |
| DELPHI | News & AI | canonical | yes | LLM+PU | **Missing** |  |
| AIR | News & AI | canonical | yes | OFF | Partial (planned): MAP |  |
| SHIP | News & AI | canonical | yes | OFF | Partial (planned): MAP |  |
| KRNS | News & AI | canonical | yes | OFF+LLM | Partial (planned): GEO |  |
| REGS | News & AI | canonical | yes | OFF | **Missing** |  |
| HELP | Tools | canonical | yes | LOCAL | Implemented: HELP |  |
| LAST | Tools | canonical | yes | LOCAL | Implemented: CMD | CMD keeps the recent-command history |
| FAV | Tools | canonical | yes | LOCAL | **Missing** |  |
| RTN | Tools | canonical | yes | LOCAL | **Missing** |  |
| LP | Tools | canonical | yes | LOCAL | Implemented: WS |  |
| IMPORT | Tools | canonical | yes | OFF | **Missing** | manual B3 COTAHIST import |
| FONTS | Tools | canonical | no | — | n/a | font picker (PBB UI chrome) |
| STATUS | Tools | canonical | no | — | n/a | PBB worker diagnostics (dirs, cache cap, row counts) |
| PTIM | Tools | canonical | no | — | n/a | PBB render-timing dev tool |
| SOURCES | Tools | canonical | yes | LOCAL | Implemented: KEYS+CONNECT |  |
| USERS | Tools | canonical | no | — | n/a | Supabase accounts, licences, activation keys |
| TSDB | Tools | canonical | no | — | n/a | PBB collector store budget/retention |
| FLDS | Tools | canonical | yes | LOCAL | **Missing** | field dictionary |
| BFLD | Tools | canonical | no | — | n/a | brapi API field dictionary (developer reference) |
| TKRS | Company | canonical | yes | BRAPI | Partial (impl.): SECF | ticker renames/resolution |
| XL | Tools | canonical | yes | LOCAL | **Missing** | Excel formula builder |
| QL | Tools | canonical | yes | LOCAL | Partial (planned): QNT | SQL over local store |
| SNAP | Tools | canonical | yes | LOCAL | **Missing** | reproducible panel snapshots |
| APIDOC | Tools | canonical | no | — | n/a | reference of PBB's own worker HTTP API |
| MCP | Tools | canonical | yes | LOCAL | Planned: MCP |  |
| CLOCK | Tools | canonical | yes | OFF | **Missing** |  |
| BANKS | Company | canonical | yes | OFF | **Missing** |  |
| FEDM | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| TRACE | Rates, FX & Macro | canonical | yes | OFF | **Missing** |  |
| YASQ | Rates, FX & Macro | canonical | yes | COMP | **Missing** |  |
| CDSW | Rates, FX & Macro | canonical | yes | COMP | **Missing** |  |
| SWPM | Rates, FX & Macro | canonical | yes | COMP | **Missing** |  |
| OVMX | Rates, FX & Macro | canonical | yes | COMP | Partial (impl.): OVME | exotic/American; OVME is European BSM only |
| DDIS | Company | canonical | yes | OFF+COMP | Partial (planned): MATRIX |  |
| TBLX | Tools | canonical | yes | COMP | Partial (planned): MATRIX |  |
| LOOK | Risk & Portfolio | canonical | yes | BRAPI | **Missing** |  |
| FCOMP | Markets | canonical | yes | BRAPI | **Missing** |  |
| CROWD | Markets | canonical | yes | BRAPI | **Missing** |  |
| ICOMP | Markets | canonical | yes | BRAPI | **Missing** | near-dup of MEMB (ETF-approximated composition) |
| FSCR | Markets | canonical | yes | BRAPI | **Missing** |  |

## 5. Missing functions by category (143)

- **Markets (24)**: GMM, BRDTH, MT5, DEFI, COMM, CT, CFVL, DSET, FUTOPT, OPTA, VXC, FII, FIIS, FIIM, FUND, FUNDS, FFLOW, MEMB, CIX, HOME, FCOMP, CROWD, ICOMP, FSCR
- **Charts (2)**: G, SEAS
- **Company (32)**: COMP, EST, MODL, ERNM, INS, FHLD, FHLDU, WACC, DCF, DCFMC, FFLD, SCORE, RELS, RATG, MNA, MGMT, FH, SETOR, THEMIS, SKPI, ALTD, IDS, CNPJ, GOVC, CO2, SEGM, OWNN, FDMT, RMSI, RMST, UDF, BANKS
- **Quant (22)**: CORR, REG, SDIAG, BENCH, NEFIN, EVTS, OBT, FCST, TSCR, VOLS, REGM, RMAP, RRG, CORM, ANOM, DRAW, PAIR, HYPO, DVOL, FCTR, FAMA, PLUTO
- **Risk & Portfolio (6)**: ALOC, VTGT, PLAN, ERA, ARGOS, LOOK
- **Rates, FX & Macro (32)**: CALC, SWAP, BOND, TD, DEB, AUCT, CYCL, NOWC, TERMP, CRED, CRPR, USD, LIQ, FLOW, FXFC, FXFM, FRD, BRMFX, WMA, ECFC, BECO, FEDS, SDRV, BNEF, ALT, SMF, ATLAS, FEDM, TRACE, YASQ, CDSW, SWPM
- **News & AI (18)**: BI, NSIG, BRIEF, AIOD, ATTN, TV, ALRT, WATCH, IB, RPT, HERMES, CLIO, GAIA, PHEME, MNEME, ATHENA, DELPHI, REGS
- **Tools (7)**: FAV, RTN, IMPORT, FLDS, XL, SNAP, CLOCK

## 6. Partial coverage by category (46)

- **Markets (7)**: GICS→GICS, PERP→HYPE, CCRV→GC, LINE→GTM, FUT→GC, OPT→OMON, OSTR→OVME
- **Charts (2)**: GD→DES, FQ→QM
- **Company (8)**: HDS→HDS, HDSI→HDS, SI→SI, DVDCAL→DVD, TEAR→DES, RMS→JRNL, TKRS→SECF, DDIS→MATRIX
- **Quant (7)**: BTST→PORT, BT→QNT, ALGO→QNT, GARCH→GV, VCON→GV, RBT→QNT, IVS→OVD
- **Rates, FX & Macro (11)**: YIELDS→GC, VINT→MECO, INFL→MECO, SURP→ECAL, CROSS→FX, ECST→MECO, ALLQ→ALLQ, FXCA→FX, DMMV→FX, OVML→OVME, OVMX→OVME
- **News & AI (9)**: FIRS→N, DS→CF, DOCV→CF, SEAR→SECF, NTRD→TREND, AIP→NASK, AIR→MAP, SHIP→MAP, KRNS→GEO
- **Tools (2)**: QL→QNT, TBLX→MATRIX

## 7. Notes for the port

- Code collisions: PBB **COT** is a quote table (Sentinel COT = CFTC, which is PBB CFTC/COTR); PBB **OVME** is an alias of OBT (option back-test) while Sentinel OVME is option valuation; PBB **CALC** is a series-formula workbench while Sentinel CALC is a calculator; PBB **G** is a saved-chart library while Sentinel G is the chart; PBB **FOCUS** and Sentinel FOCUS agree (BCB Focus).
- Planned Sentinel codes with no PersonalBB counterpart: WEIF, GN, GG, FG (only DEFI's Fear & Greed tile), BAS, ENT, KPI_EXT. GR's PBB counterpart is HS, which is counted redundant of CHART.
- Codes spec'd but outside the 85: RMS/IDEA/DOCS/TEAR (SPEC-0023), RRG/BT/RATIO (SPEC-0022), OPOS (SPEC-0036); PBB RMS, RMSI, RMST, RRG, BT, OPTA would land there.
- Implemented-code caveats that keep PBB functions at "partial": OMON/OVD/OVME have no B3 options; SI is US-only; HDS is Yahoo top holders (no CVM FRE controllers); GC has US Treasuries and DI1 only; MECO is a ~20-series BR/US closed catalog; ALLQ covers crypto venues and ADR/BDR lines, not FX contributors.
