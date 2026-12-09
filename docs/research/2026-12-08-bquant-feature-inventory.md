# Bloomberg BQuant — Feature Inventory & SQuant Replication Map

- **Date:** 2026-12-08
- **Note (2026-12-09):** the Specs (SPEC-0009/0015/0016/0018) and ADR-0002 are authoritative. The query language is named **SQQ** (owner decision); "SSQL" below is the rejected draft name. The notebook engine is embedded Jupyter; Marimo, including any Marimo import path or "keep Marimo optional" option below, is dropped (ADR-0002 §2).
- **Type:** Research artifact (non-normative). It does not amend any Spec. Every Spec change it suggests must go through the normal Spec/errata process.
- **Purpose:** Inventory BQuant's public feature surface (platform, query language, libraries, AI assistant, app patterns). Map each capability to an SQuant equivalent built only on permissive OSS, and list what the SSQL draft (`specs/SPEC-0015-squant-sdk-and-query.md` §4.5–§4.8) is missing.
- **Naming rule:** Bloomberg product and API names appear only where we describe *their* product. Every "our equivalent" uses Sentinel names: **SQuant**, **SSQL** (the SPEC-0015 "SQuant Query"), `import squant as sq`, **Studio** (`QNT`), `.NAME` dot-apps, `WIDGETS`.

## 0. Confidence legend and source index

| Tag | Meaning |
|---|---|
| **[V]** | Verified in an official Bloomberg document, or in verbatim code from a public source listed below |
| **[P]** | Only in third-party material: blogs, gists, community notes. Plausible, and syntax is quoted from that material |
| **[U]** | Unverified. Came from the brief or owner screenshots, or was inferred. No public source found |

| # | Source | Notes |
|---|---|---|
| S1 | BQuant overview brochure (2019): https://data.bloomberglp.com/professional/sites/10/489937_BBGT_BQUANT_Overview_MINI-1.pdf | Official. Includes IDE screenshots, `bqfactor` and `bqviz` code, Launchpad publishing |
| S2 | BQuant Enterprise: Equity Base (Jan 2024): https://assets.bbhub.io/professional/sites/41/BQuant-Enterprise-Equity-Quant-Jan-24-2.pdf | Official feature and dataset list, add-ons |
| S3 | BQuant Enterprise: Fixed Income Base (Jan 2024): https://assets.bbhub.io/professional/sites/41/BQuant-Enterprise-Fixed-Income-Quant-Jan-24-2.pdf | Official |
| S4 | BQuant product page: https://professional.bloomberg.com/products/bloomberg-terminal/research/bquant/ | Official. Desktop vs Enterprise, Plotly, ipydatagrid, Launchpad |
| S5 | BQuant Assistant press release (PR Newswire, 2026-10-28): https://www.prnewswire.com/news-releases/bloomberg-introduces-bquant-assistant-to-help-financial-professionals-accelerate-data-analysis-and-coding-workflows-302921533.html | Official |
| S6 | Unite.AI coverage of S5: https://www.unite.ai/bloomberg-adds-domain-grounded-ai-coding-assistant-to-bquant/ | Secondary |
| S7 | iqmo "BQL Notes": https://blog.iqmo.com/blog/bqnt/writing_bql/ | [P]. Detailed universe catalogue and limits |
| S8 | iqmo "BQuant [1] First Steps": https://blog.iqmo.com/blog/bqnt/bquant_e_1_basics/ | [P]. Desktop vs Enterprise |
| S9 | iqmo "BQuant [4] Building Apps": https://blog.iqmo.com/blog/bqnt/bquant_e_4_apps/ | [P]. Voila publishing, custom environments |
| S10 | iqmo "BQuant [6] App Example 2": https://blog.iqmo.com/blog/bqnt/bquant_e_6_fundapp/ | [P]. `holdings()` app |
| S11 | Mingze Gao "Bloomberg BQuant (BQNT)": https://mingze-gao.com/posts/bloomberg-bquant/ | [P]. Williams %R app, bqviz components |
| S12 | Kurry gist (BQL example corpus): https://gist.github.com/Kurry/594f3f221146e3f83e2a85f39fe342d5 | [P]. Large verbatim BQL function examples |
| S13 | polars-bloomberg BQL docs: https://marekozana.github.io/polars-bloomberg/usage/bql/ | [P]. `let`, `group(by=[..])`, `fpr`, technicals |
| S14 | michael-mao BQL notes: https://michael-mao.gitbook.io/bloomberg/bql/bloomberg-query-language-bql | [P]. Fiscal params, `AS_OF_DATE`, Excel |
| S15 | Medium "Introduction to BQL" (Excel): https://medium.com/specialist-library-support/introduction-to-bloomberg-query-language-bql-182e45f03cd1 | [P]. Seen only via search snippet |
| S16 | Bloomberg Network Connectivity Guide (Q3 2026): https://assets.bbhub.io/professional/sites/10/BBG_Network_Connectivity_Guide.pdf | Official. Names "BQuant Help Center" and "Management Center". Seen via search snippet |
| S17 | Bloomberg "Economic nowcasting" article: https://www.bloomberg.com/professional/insights/data/economic-nowcasting-managing-multiple-complex-datasets-for-better-investment-decisions/ | Official. Seen via search snippet |
| S18 | BigDATAwire on Enterprise launch (2021): https://www.hpcwire.com/bigdatawire/2021/09/30/bloomberg-releases-its-inner-quant-as-enterprise-cloud-service/ | Secondary |
| S19 | Equity Signal Lab PDF: https://assets.bbhub.io/professional/sites/41/BQuant-Enterprise-Equity-Signal-Lab-Jan-24-2.pdf | Official. Seen via search snippet |
| S20 | Webinar "Publish BQuant Desktop Applications to Launchpad" (2025-07-17): https://www.bloomberg.com/professional/insights/webinar/publish-bquant-desktop-applications-to-launchpad/ | Official. Seen via search snippet |
| S21 | Public notebooks importing BQuant libs: https://github.com/egemen-candir/Financial-Quant-Works ; http://madman099.blogspot.com/2020/09/random-c.html | [P]. Import lines only, seen via search snippet |
| S22 | Medium Russia–Ukraine BQL case study: https://medium.com/@annievelcu/visualising-the-effects-of-the-russo-ukrainian-war-in-the-markets-case-study-with-bql-and-bquant-bc908e782206 | [P]. Options universe, `with_params`. Seen via search snippet |
| S23 | Bloomberg credit factor/backtesting article: https://www.bloomberg.com/professional/insights/markets/factor-data-backtesting-rise-as-ai-transforms-credit-investing/ | Official. Seen via search snippet |
| S24 | A-Team Insight, BQuant award 2026 (BQuant Desktop browser relaunch in 2025): https://a-teaminsight.com/blog/bloombergs-bquant-wins-best-data-management-solution-for-unstructured-data-at-data-management-insight-europe-awards-2026/ | Secondary. Seen via search snippet |

Fetch limits: Bloomberg's own Help Center (`help.bquant.blpprofessional.com`, S16) requires a login, and so do the in-product BQL reference (`BQLX <GO>`) and the BQuant Medium blog (403). No official function reference was publicly readable. Every BQL function listed below comes from verbatim public examples, not from a spec.

---

## 1. BQuant platform surface

### 1.1 Product tiers

| Aspect | BQuant Desktop (`BQNT <GO>`) | BQuant Enterprise | Source |
|---|---|---|---|
| Hosting | Originally ran locally next to the Terminal. Relaunched in 2025 as a browser app with no install | Firm-dedicated cluster on public cloud, managed by Bloomberg. Kubernetes-hosted Jupyter | S4, S8, S18, S24 |
| Licence | Included with Bloomberg Anywhere | Separate. Base packages include "5 quants and app deployments to 50 users" | S2, S3, S4 |
| Kernel | "Python 3 (sandboxed)" (label visible in S1 screenshot) | Kernel per project, with a **Custom Environment** and an optional **node type** chosen at project start | S1 [V], S8 |
| Packages | Fixed curated set. `%install` needs explicit versions, does not install dependencies, and does not register Jupyter extensions | Custom Environments: name → add packages → **solve** → save → launch the project with that environment. Rebuilt whenever packages change. Runtime `%package install x` (conda) or `%pip install x` | S8, S9 |
| Data limits | Inherited from Terminal limits | "Broad, unlimited access … based on entitlements" | S2, S8 |
| Compute | "Advanced compute power" (unspecified) | Provision compute per model. Distributed compute and GPUs. **Advanced Compute** add-on (Spark) | S2, S4, S18 |
| Storage | ~250 MB per user, synced across Terminals (2020 figure) | Centralised AWS S3 storage. Large datasets and models can be cached and shared across analysts | S8, S11 |
| Git | None | Version control and git integration. Projects can be cloned from git | S2, S8, S9 |
| Scheduling | Not documented for Desktop | "Automate and manage workflows with Scheduling". Off-hours runs | S2, S4, S8 |
| Publishing | Publish to **Launchpad** for permissioned colleagues, with version control (2025 feature) | Publish models as apps to Terminal users in the firm. Recipients get a Bloomberg message with a link. Opens in **Voila** | S4, S9, S20 |
| BYO data | No | Ingest firm and third-party data into the secured sandbox. **Derived Results** add-on exports model outputs to firm systems | S2, S4 |
| Admin | n/a | **Management Center** at `*.bquant.blpprofessional.com`, described as "your central UI for BQuant Enterprise". Admins manage environments, repos, users and roles | S16, search summary [P] |
| AI | BQuant Assistant, limited beta (end Oct 2026) | BQuant Assistant, GA (end Oct 2026) | S5 |

### 1.2 IDE (JupyterLab-based)

Confirmed from S1 screenshots [V] unless tagged otherwise:

- **Top-level tabs:** `Project Library` and the open project, for example `bquant factor research`.
- **Menu bar:** `Project File Edit View Run Kernel Tabs Settings Help`. An older classic-notebook skin shows `Project File Edit View Insert Cell Kernel Widgets Help`.
- **Project menu:** `New Project`, `Save Project`, `Save Project As...`, `Copy Project`, `Save and Send Project...`, `Publish`.
- **Left command palette sections:**
  - BLOOMBERG: `BQL Editor`, `BQL Help`
  - CONSOLE: Change Kernel, Clear Console Cells, New Console, …
  - FILE OPERATIONS: Autosave Documents, Save As…
  - HELP: `BQL Basics`, `BQL Search`, `bqplot Reference`, `BQuant Help`, `BQuant Packages`, `bqviz Reference`
- **Notebook toolbar:** has a **"BQL Editor"** button next to the cell-type dropdown. The kernel indicator reads "Python 3 (sandboxed)".
- **BQL Editor:** a guided query builder. Quoting the in-product help shown in S1: "Just start typing in the get() or for() field in plain English. As you type, a drop-down menu appears and offers you suggestions… click its ? icon… click the Run button. The output appears directly below the BQL Editor fields."
- **BQL Help panel:** docked on the right side of the IDE. Sections: Introduction · BQL Editor · Current Data · Historical Data · Data Analysis · Multi-ID Universes · Universe Filtering · Grouping by Sector, Region, Etc. · Advanced Query Notation.
- **App or consumer view:** output cells can be maximised and code hidden, so a notebook reads as a single-page app. Published apps open in Voila, which strips the notebook UI and keeps the kernel. (S9, S11)
- **Share vs Publish semantics:** *Share* sends a full editable copy, and the recipient does not see later edits. *Publish* gives read-only run access. (S8)
- **Help Center:** a separate site at `help.bquant.blpprofessional.com`. Contains tutorials, API references and example notebooks (S5, S16). The internal layout claimed in the brief is **[U]**: tabs *Examples / User Guide / Research / Learn*, an Examples catalogue with *Title / Asset Class / Workflow* columns, and an "Add to My Projects" action. No public source confirms it.
- **Management Console workload timeouts:** **[U]**. S16 names a "Management Center", but no public document describes timeouts. S7 documents server-side BQL limits instead: `BQL_SYSTEM_ERROR: Request exceeded processing time limit.` and `Response for px_last is too large. Apply filter() / group() to reduce the size.`
- **Featured Workflows gallery** names from the brief: Earnings Season Factor Monitor, Credit Peer Curve Analysis, Fund Holdings Analyzer, ESG Scoring Dashboard, Economics Dashboard, Technical Analysis. **[U]**: no public page uses these names. The closest public evidence:
  - Webinars "Earnings Season and Data Visualization Toolkit" and "Automate Your FI Relative Value & Liquidity Analysis"
  - S10's `holdings()` fund app
  - S2's listed workflows: "idea generation, equity relative valuation analysis, ESG modelling, equity scoring"
  - S3's listed workflows: "credit relative valuation, custom ratings analysis, issue-level custom ESG score creation"
- **Sample-code and template gallery:** the official copy says "Pre-existing sample code … pre-built templates" (S4). In 2020 there was an in-Terminal demo gallery with a portfolio performance report, security filtering and strategy backtests (S11).

### 1.3 Enterprise data and add-ons (S2, S3) [V]

**Base data:**
- Equity pricing and technicals
- Corporate actions
- Point-in-time BICS classification
- PIT actuals, guidance and consensus
- Segments
- Analyst-level estimates (target price, recommendations)
- Event dates
- ESG
- Ownership (institutional, insider, by geography)
- Macro actuals and estimates
- Index futures and FX
- Fund pricing and flows
- Index-level actuals, estimates and dividend forecasts
- PIT index membership
- PORT constituents and weights
- Screenable PIT universes
- Research notes
- Peer groups
- News sentiment
- DRSK default-risk model
- Supply chain

**Fixed income base data:**
- BVAL/BGN pricing
- PIT corporate structure and mappings
- Issue- and issuer-level ratings
- PIT BCLASS
- Sustainable debt
- Debt distribution
- LQA liquidity
- Curve membership
- Saved SRCH bond screens

**Add-ons:**
- **Equity Signal Lab**: a 100+ signal library with methodology papers, an extensible Python quant library, MAC3 risk model, PORT optimizer and TCA (S19)
- **Intraday Analytics**: 10+ years of intraday data
- **Textual Analytics**: news headlines, body and metadata, plus language models for NLP
- **Credit Signal Research**
- **Advanced Compute**
- **Derived Results**
- Also a "Risk Base" package (title only seen)

**PIT services:** "point-in-time corporate structure navigation and identifier mapping service".

### 1.4 Enterprise compute and ML

- **Spark:** native Spark service. The typical flow is BQL → pandas → Spark DataFrame. The nowcasting example ran a Granger-causality calculation per ticker pair in parallel on Spark, then trained SVM, LogReg and Naive Bayes classifiers on GDP regimes (binary and 3-class), with network-graph visualisation (S17).
- **Stack:** a job posting lists pandas, PySpark, scikit-learn and PyTorch (search summary [P]).
- **Not public [U]:** S3 bucket APIs, CI pipelines, API deployment of models ("serve as REST"), and GPU node names.

---

## 2. BQL in depth

### 2.1 String syntax [V via S1/S7/S13/S14]

```
let(#var1 = <expr>; #var2 = <expr>;)        -- optional; variables prefixed '#', ';'-terminated
get(<expr> [as #alias], ...)                -- required
for(<universe>)                              -- required
with(<param>=<value>, ...)                   -- optional; defaults applied to every data item
preferences(<pref>=<value>, ...)             -- optional; output shaping
```

- **Literals:**
  - Tickers in single quotes, e.g. `'IBM US Equity'`
  - Lists `['A','B']`
  - Relative dates `-1Y`, `-3M`, `-30d`, `0D`, `-2FY`
  - Absolute dates `2018-01-01`
  - Fiscal labels `2023Q3`, `2015`
  - Magnitude suffixes `100B`, `1M`
  - Constants `nan`, `NA`, `today`
- **Operators:** `+ - * / ^`, unary `-`, `== != > <`, `and`/`or`, plus the function form `and(a,b)` and `x in ['USD','EUR']` (S13).
- **Field calls:** a field is used bare (`px_last`) or called with params (`px_last(dates=range(-30d,0d), fill=prev, currency=USD)`).
- **Attributes:** `id().weights`, `id().positions`, `id().reported_mkt_val`. In Python, `bq.data.expire_dt()["value"]` (S12, S10, S22).
- **Aliasing:** `as #name` (S7, S10).

### 2.2 Python object model

```python
import bql
bq = bql.Service()                                     # [V] S1
univ = bq.univ.members('RAY Index')                    # [V] S1
dates = bq.func.range('2018-01-01', '2018-12-31', frq='m')   # [V] S1
eps = bq.data.is_eps(dates=bq.func.range('-12m','0d'), fill='prev').pct_chg()   # [V] S1 (method chaining)
req = bql.Request(univ, {'Sector': bq.data.industry_sector()},
                  with_params={'mode': 'cached'})      # [P] S22
resp = bq.execute(req)            # also bq.execute("<BQL string>")  [P] S7
df = bql.combined_df(resp)        # [P] S7/S11 — merges per-item frames on ID
from bql.util import get_time_series   # get_time_series(univ, ['PX_LAST',...], start, end)  [P] S11
```

- **Universe filters in Python:**
  - `bq.univ.filter(u, bq.data.gics_sub_industry_name() == '...')` (S22)
  - `bq.func.and_(a, b)`, chained as `.and_(...)`, plus the `bql.NA` sentinel (S22)
- **Preferences:** passed as an object, e.g. `preferences=bql.Preferences(currencycheck='ignore')` (search summary [P]).
- **Per-item results:** `response[0].df()` is widely cited but **[U]** here; no fetched source showed it. S7's author calls `combined_df` "lacking".
- **Portfolios:** `bq.univ.members('<portfolioid>', type='PORT')` (S7 [P]).

### 2.3 Universe functions

| BQL function | Example | Conf. |
|---|---|---|
| literal / list | `for('IBM US Equity')`, `for(['IBM US Equity','SEBA SS Equity'])` | V |
| `members(idx[, type=PORT])` | `members('SPX Index')`; portfolios via `type=PORT` | V |
| `filter(u, cond)` | `filter(members('SPX Index'), cur_mkt_cap > 10B)` | V |
| `equitiesUniv([...])` | `filter(equitiesUniv(['active','primary']), cur_mkt_cap(currency=usd)>100B)` | P (S12) |
| `bondsUniv`, `fundsUniv`, `loansUniv`, `debtuniv`, `municipalsuniv` | `filter(bondsUniv('active'), amt_outstanding(currency=usd)>100B)` | P |
| `bonds(x)`, `loans(x)`, `debt(x)`, `municipals(x)` | `bonds(members('INDU Index'))`, `loans('MSFT US Equity')` | P |
| `options(x)`, `futures(x)` | `options('SPX Index')` (can be too large without `group()`) | P |
| `holdings(fund[, dates=..])` | `holdings('QQQ US Equity', dates=-2Y)` | P (S10) |
| `peers(x, type=...)` | `peers('IBM US Equity', type='BLOOMBERG_BEST_FIT')`; `type='CUSTOM'` is user-dependent | P (S7) |
| `segments(x, type=, hierarchy=, level=)` | `segments('GTN US Equity', type=reported, hierarchy=PRODUCT, level=1)` | P (S13) |
| `curveMembers(curve)` | `curveMembers('YCGT0001 Index')` | P (S7) |
| `countries(region=)` | `countries(region='ASIA')` | P (S7) |
| `screenresults(type=SRCH, screen_name=)` | saved Terminal screen as a universe | P (S7, S13) |
| `translateSymbols(u, targetidtype=)` | `targetidtype='fundamentalticker'` | P |
| `relativeIndex([...])`, `equitypricingticker` | resolve each security's relative index / pricing ticker | P |
| set ops `union`, `intersect`, `setdiff` | `union(members('SPX Index'), holdings('QQQ US Equity'))` | P |
| `list(...)` as a function | — | U |

### 2.4 Data-item parameters

| Param | Meaning / values | Conf. |
|---|---|---|
| `dates=range(start,end[,frq=])`; `start=`, `end=` | relative or absolute window. `iterationdates=range(..)` inside `rolling` | V |
| `frq` / `per` | `frq=d/w/m/q/y`. `per=W` on `return_series`, `per='m'` on returns | P |
| `fill=prev` | carry forward to fill gaps | V |
| `currency=USD` | per-item FX conversion. Preference `currencycheck` | V / P |
| `fpt` (`fa_period_type`) | `A`, `Q`, `S`, `LTM` (default), `BA` blended annual, `BT` blended trailing | P (S14) |
| `fpo` (`fa_period_offset`) | `0` = latest actual, `1` = next. Ranges such as `range(-9Q,0Q)`, `range(-10Y,-2FY)` | V (S1 `fpo=1`) |
| `fpr` (`fa_period_reference`) | absolute period, e.g. `2016Q4`, `range(2023Q3, 2024Q3)`, `range(2012,2016)` | P (S13, S14) |
| `fa_period_year_end` | `C1231` calendarise to December, `F` fiscal | P |
| `ae` (`fa_act_est_data`) | `A`, `E`, `AE` | P |
| `est_source` | `BST` (standard consensus), `CGD` (company guidance) | P |
| `as_of_date` / `AOD` | point-in-time vintage, scalar or `range(..)` | P (S14) |
| `fa_adjusted=Y` | adjusted fundamentals | P |
| `mode=cached` | use the cached path (under-documented) | P |
| broker-level estimates | "Analyst level estimates" exist in the data (S2). Parameter syntax **[U]** | U |

**Technical-indicator fields** take params, e.g. `emavg(period=20)`, `rsi(close=px_last())`, `return_series(calc_interval=#rng, per=W)` (S13). **FI fields** take params too: `duration(duration_type=MODIFIED)`, `spread(spread_type=Z)`, `axes()` (S13).

**Preferences:**
- `addcols=all` [V]
- `showQuery=True` (Excel) [P]
- `currencycheck='ignore'` [P]
- Named but undocumented in S7: `applypreferences`, `aligndatesby`, `toscalar`, `toscalarlist`

### 2.5 Function catalogue (verbatim names from public examples)

| Family | Functions | Conf. |
|---|---|---|
| Aggregation / statistics (over time for a single ID, or over the universe inside `group`) | `sum count avg wAvg min max median product corr covar rsq std skew kurt zScore compoundGrowthRate beta alpha` (`beta(day_to_day_total_return,'INDU Index')`) | P (S12) |
| Quantile / bucketing | `cut(x, 10)` (decile labels), `rank` | P |
| Boolean select | `matches(x, cond)` (keep series points where cond holds), `if(cond, a, b)`, `dropna` / `dropNA` | P |
| Series endpoints | `first(...)` (S1 screenshot `FIRST(PX_LAST(start=-3M, fill=prev))`), `last(...)` | V / P |
| Time series | `diff net_chg pct_chg pct_diff cumAvg cumMax cumMin cumProd cumSum rolling(expr, iterationdates=range(..))`; method form `.pct_chg()` | P / V |
| Group (cross-section) | `group(x[, by])`, `group(x, by=[year(maturity()), industry_sector()])`, `groupAvg groupCount groupMax groupMedian groupMin groupRank groupSort groupStd groupSum groupWAvg groupZscore` | P |
| Math | `abs ceil exp floor ln log round(x,n) sign sqrt square mod`, `^` | P |
| Date | `year(maturity())`, `range(...)`, `today` | P |
| Not found publicly | `quantile`, `ungroup`, `bins`, `ntile`, `top`, `bottom`, `between`, `sort`, `value()` cross-universe lookup, `znav`, `avail`, `cumProd` variants beyond the above, string functions (`contains`, `upper`, …) | **U** |

### 2.6 Idioms worth replicating

- **Cross-sectional screen with a reusable variable** (S14):
  `let(#z=LAST(ZSCORE(DROPNA(PX_LAST(dates=range(-30d,0d)))));) get(#z) for(filter(members('SPX Index'), #z>2))`
- **Sector average and dispersion:** `groupavg(abs(pe_ratio-groupavg(pe_ratio)))` (S12).
- **Group by multiple keys:** a maturity wall via `sum(group(amt_outstanding(currency=USD), by=[year(maturity()), industry_sector()]))` (S13).
- **Fund holdings by sector over time:** `sum(group(id().reported_mkt_val/1M, BICS_LEVEL_1_SECTOR_NAME))` for `holdings(x, dates=-NY)` (S10).
- **Fundamental history in one call:** `get(sales_rev_turn) for(members('SPX Index')) with(fpo=range(-9Q,0Q), fpt=Q, fill=prev)` (S7).
- **Estimate revision breadth:** the distribution of `pct_chg(is_eps(dates=range(-3m,0d), fpo=1))` over `RAY Index`, shown as a histogram plus a stats table (Count / Average / StDev / Min / Max) (S1).

### 2.7 BQL in Excel [P S14/S15]

- `=BQL(universe, expression[, params...])`, e.g. `=BQL("IBM US Equity","PX_LAST","CURRENCY=USD")`
- `=BQL.Query("full query" | cellref)`
- `showQuery=True` converts the simple form to full-query text
- `BQL.Date()` normalises Excel dates to BQL format
- "BQL Builder" is the Excel-side query builder
- The same query string runs unchanged in BQuant (S7)

---

## 3. Python libraries in BQuant

| Library | Status | What is known | Conf. |
|---|---|---|---|
| `bql` | proprietary | §2.2 | V |
| `bqplot` | **OSS, Apache-2.0** (Bloomberg-authored) | Grammar-of-graphics widget charts. Traitlet-driven updates. Brush and lasso selectors (`bqplot.interacts.BrushSelector`). `GridHeatMap`, `Lines`, `Bars`, `Scatter` | V |
| `bqviz` | proprietary, built on bqplot | `bqv.QSpreadPlot(df, title=, tick_format='.2%', num_ticks=12, colors=[...]).show()` (S1). `BarPlot`, `HistPlot` imports (S21). Components named in S11: `InteractiveLinePlot`, `LinePlot`, `KDEPlot` | V (QSpreadPlot) / P |
| `bqwidgets` | proprietary | `TickerAutoComplete(description='Index:', yellow_keys=['Index'], max_results=5, value=...)` (S1). Mingze lists `DataGrid`, date pickers and status/progress bars | V / P |
| `bqfactor` | proprietary | `Factor(expr).analyze(universe, start=, end=, freq='m', n_quantiles=5)`. `bqfactor.create_analysis_context(universe, dates, bq)`; `context.explore(factor)`, `context.plot(factor)`. Outputs "Quantile Return Over Time" and "IC History – 1D offset" (S1) | V |
| `bqcde` | proprietary | Write and update Custom Data Editor fields (e.g. publish a scheduled signal). Read back as `UD_MYFIELD(fill=prev)` (S7) | P |
| `bqlmetadata` | proprietary | Import seen in S21. Probably field/metadata search | U (purpose) |
| `ipywidgets`, `ipydatagrid`, Plotly | OSS | ipydatagrid and Plotly named officially (S4). Assistant output uses "Plotly and Jupyter Widgets" (S5) | V |
| Voila | OSS BSD-3 | Published-app renderer (S9) | P |
| PySpark, scikit-learn, PyTorch, pandas, NumPy | OSS | Enterprise stack (S17, S18) | P |
| Equity Signal Lab "Extensible Quant Library", "backtest library" | proprietary | Names only. No public API (S19, S23) | U (API) |
| `bqport`, `bq.strategies`, `bqalt`, MARS pricing libs | — | **No public evidence for any of these names.** PORT data is reached through BQL `members(type=PORT)`. Alt data is reached through BQL fields such as `bloomberg.transactions.observed_sales` (S7) | **U — do not assume** |
| `nbappinator` | third-party OSS (iqmo) | Opinionated app framework for BQuant (`TabbedUiModel`, `add_button`, `add_df`, `add_plotly_fig`). Shows the demand for a first-party app framework | P |

---

## 4. BQuant Assistant (AI)

**Date:** announced **2026-10-28**. GA in BQuant Enterprise and limited beta in BQuant Desktop, both "at the end of October 2026" (S5) [V].

**Capabilities (S5):**
1. Generate BQL and "PyBQL" queries across equities, funds, FI, FX, commodities, indices and derivatives, covering "more than 22,000 fields".
2. Generate code for screens and universes.
3. "Insert, run, debug and iterate on PyBQL or Python code in an active notebook, subject to user approval."
4. Answer questions about Bloomberg libraries, BQuant workflows and product documentation.
5. Discuss financial concepts and generate code that implements them.
6. Recommend visualisations and generate Plotly and Jupyter Widgets code.
7. Explain selected code.

**Grounding:** searches the BQuant Help Center and draws on example notebooks, libraries and how-to guides. It is "context-aware" about the user's projects and code.

**Safety model:** it "identifies the action it proposes and requests approval before reading from or writing to a notebook". Execution happens inside the BQuant sandbox.

**Not public [U]:**
- UI placement (side panel vs inline)
- Underlying model
- Diff or preview UX
- Whether it reads kernel state or DataFrames
- Rate limits
- Context: ASKB on the Terminal and Enterprise MCP for DL+ are separate Bloomberg AI products (S6)

---

## 5. Signature app patterns

| Pattern | Public evidence | Components to replicate |
|---|---|---|
| **Factor scoring app** (S1 screenshot) | Index `TickerAutoComplete` and Run button. Hidden text inputs hold the value, growth and momentum BQL expressions. Sector bar chart (`StatsBar`) and grid (`Grid().populate_data`). Callback `ctrl_button.on_click(Calc_Scoring)` | Security picker, run button, factor expression params, grouped bar chart, data grid |
| **Estimate-revision distribution** (S1) | Universe box, BQL Expression box, histogram, summary stats table | Ad-hoc "expression × universe → distribution" explorer |
| **Factor research** (S1) | `bqfactor` produces quantile return over time, IC history by horizon (1M/2M/3M) and a Q-spread plot (line plus per-period bars) | Factor tear sheet |
| **Williams %R backtester** (S11) | Inputs: benchmark, security or index, dates, %R params, trailing stop %. Single-name view: equity curve with linked subplot, price with entry/exit markers, %R pane. Index view: KDE of total/max/min returns with All/Positive/Negative toggles, sector returns vs benchmark bars, per-security and per-sector metric grids, qualitative summary, export to spreadsheet. Progress and status bars | Parameter form, progress, KDE, linked charts, tabbed results, export |
| **ESG app** (owner screenshot) | **[U]** publicly. Flow: universe selector → factor-settings accordion → Refresh → tabbed DataGrid of scores → single-security detail with peer radar and score histogram. Consistent with "ESG modelling / issue-level custom ESG score" in S2/S3 | Accordion, tabbed grids, radar, histogram, peer universe |
| **Bond relative value** (owner screenshot) | **[U]**. A z-score heatmap whose cell click updates line charts. bqplot `GridHeatMap` supports click and selection events natively | Linked heatmap → timeseries |
| **Equity relative value sample** | **[U]** name. RV workflows are listed in S2 | Peer universe, z-scores vs peer group |
| **Fund holdings analyzer** (S10) | `holdings()` → sector sums over time → stacked histograms. Fund reference fields. Returns → cumulative line | Holdings universe, group by sector, time-sliced holdings |
| **Economic nowcasting** (S17) | BQL → pandas → Spark. Pairwise Granger causality builds a network graph. SVM, LogReg and NB regime classifiers | Parallel pairwise stats, network viz, sklearn pipeline |
| **Heatmaps, world maps** | Product page names heatmaps, scatterplots and box plots (S4). World maps **[U]** | Choropleth |
| **Community apps** (S25 list: https://github.com/arthurjeannerot/bqnt_apps) | Equity tearsheet, dividend futures vs estimates, commodity futures-options OI by strike across the curve, fund/ETF comparison | Templates for the gallery |

---

## 6. Replication map (BQuant capability → SQuant)

**Tiers:**
- **F0** foundation, must exist first
- **F1** parity core
- **F2** advanced
- **F3** enterprise or later

**Licence rule:** MIT, BSD or Apache-2.0 (or similarly permissive, such as NCSA/PSF) only. No GPL, AGPL or LGPL. No source-available "Commons Clause" packages (for example `vectorbt`, already excluded by SPEC-0017).

**Design note — notebook engine.** SPEC-0016 currently specifies an embedded **Marimo** editor with `.ipynb` import/export. The owner now asks for embedded **Jupyter** notebooks. Both are permissive: Marimo is Apache-2.0; JupyterLab, jupyter_server and ipykernel are BSD-3. BQuant parity strongly favours a **JupyterLab-compatible kernel and widget protocol**, because:

- bqplot, ipywidgets, ipydatagrid and anywidget all target the Jupyter widget protocol
- assistant-generated code and the Voila-style app mode assume it

Recommendation:
- Run `jupyter_server` plus `ipykernel` inside the SPEC-0009 worker sandbox.
- Embed JupyterLab, or a trimmed JupyterLab build, in the sandboxed iframe already designed in SPEC-0016 §4.3.
- Use **Voila (BSD-3)** for notebook-app mode.
- Keep Marimo optional.

This needs a SPEC-0016 errata decision. It is flagged here, not decided.

### 6.1 Platform and IDE

| # | BQuant capability | SQuant equivalent | OSS building blocks (licence) | Tier | Local-first change |
|---|---|---|---|---|---|
| 1 | `BQNT <GO>` workspace | `QNT` opens Studio: project tree, notebook editor, run console, env, history (SPEC-0016) | JupyterLab, jupyter_server, ipykernel (BSD-3) | F0 | Kernel runs in the SPEC-0009 sandboxed worker. No cloud |
| 2 | Sandboxed Python 3 kernel | Kernel "SQuant Python (sandboxed)" with network policy `denied` by default and `sq` preloaded | ipykernel (BSD-3), uv (MIT/Apache) | F0 | Sandbox protects the user's own machine and data rather than Bloomberg's |
| 3 | Project Library, New/Save/Copy project | Studio project browser. Every project is a local git repo (SPEC-0016 §4.1–4.2) | gitoxide or git2 (MIT/Apache) | F0 | — |
| 4 | Custom Environments (solve, save, launch) | Env manager: base layers + per-project overlay lock, solved by `uv`, fingerprinted. Licence allowlist enforced (S6 rule) | uv | F1 | Offline wheel cache. No conda channel |
| 5 | `%package install` / `%pip install` | `%sq install pkg==x` magic. Adds to the project overlay through uv and is gated by the licence allowlist | IPython magics (BSD-3) | F1 | Network egress prompts for consent |
| 6 | BQL Editor toolbar button (guided builder) | **SSQL Builder** panel: stage-by-stage form with field and universe autocomplete from the catalog. Emits SSQL text or `sq.Q` code into the cell. "Run preview" renders the result below | JupyterLab extension (TS); field catalog via `sq.fields.search` | F1 | — |
| 7 | BQL Help panel, BQL Search | Docked **SSQL Reference** panel. Searchable function/field docs generated from `fields.toml` and the function registry. Each entry has a runnable example | Static docs bundle; minisearch (MIT) | F1 | Fully offline |
| 8 | `bqplot Reference` / `bqviz Reference` help items | Bundled offline docs for bqplot, Plotly and `sq.viz` | — | F2 | — |
| 9 | Help Center: Examples catalogue, "Add to My Projects" | **Examples gallery** in Studio (Title / Asset class / Workflow / Data required). "Copy to my projects" clones a template project at a pinned `as_of` | — | F1 | Ships in-app. Each example declares its required datasets and shows "data unavailable" when they are missing |
| 10 | Featured Workflows (earnings monitor, credit curves, fund holdings, ESG, economics, TA) | Template apps: `.EARNMON`, `.CRVPEER`, `.FUNDHOLD`, `.ESGSCORE`, `.ECODASH`, `.TECHA` (names illustrative) | §6.4 libs | F2 | Each is limited by the datasets we actually ingest |
| 11 | App mode / hide code / consumer view | "Present" toggle: hides inputs and shows outputs only. Voila-style run view for notebook apps | Voila (BSD-3) or JupyterLab presentation mode | F1 | — |
| 12 | Publish to Launchpad (permissioned colleagues, versioned) | `sq.app.publish(...)` creates a versioned `.NAME` app listed in `WIDGETS`, rendered in a tiling panel (SPEC-0016 §4.4–4.5) | Perspective (Apache-2.0) | F1 | "Colleagues" become export bundles (next row) |
| 13 | Share project copy / Save and Send | `.sqproj` / `.sqapp` signed, hash-verified bundles (SPEC-0016 §4.7) | ed25519-dalek (BSD-3), zip (MIT) | F1 | File or USB transfer. No server |
| 14 | Launchpad component integration | Dot-apps are first-class panels: ticker-group sync, `as_of` sync, freshness badge | SPEC-0005 contracts | F1 | — |
| 15 | Scheduling | Cron schedules for apps, notebooks and queries, with catch-up policy (SPEC-0016 §4.6) | croner (MIT), jiff (MIT/Unlicense) | F1 | Runs only while Sentinel is running. Document this clearly |
| 16 | Git integration / CI | Built-in local git. Optional remote push. Pre-publish lint and dry run act as local "CI" | gitoxide; ruff (MIT) for lint | F2 | Remote is user-configured and optional |
| 17 | Workload timeouts / Management Console | Per-project limits (RAM, timeout, CPU) shown in the Env tab. A Jobs monitor lists running kernels and jobs and can kill them | SPEC-0009 `JobHandle` | F0 | Single-user, so no roles or admin |
| 18 | Cached datasets shared across analysts | Content-addressed result cache keyed by `query_hash` + `data_fingerprint` | DuckDB (MIT), Parquet | F1 | Shared only through bundles |
| 19 | BYO data into sandbox | `sq.data.register(name, path_or_arrow, schema, pit=...)` adds a user dataset to the catalog under a `user.*` namespace. It becomes queryable from SSQL | DuckDB, PyArrow (Apache-2.0) | F1 | Native fit for local-first |
| 20 | Derived Results export | `sq.export(table, fmt=parquet/csv/xlsx)` with provenance metadata | openpyxl (MIT), xlsxwriter (BSD-2) | F1 | — |
| 21 | CDE (custom data fields, `bqcde`) | `sq.fields.define_user(id="user.my_signal", ...)` plus `sq.fields.write(...)`. User fields are PIT-stamped with `known_at` and usable in SSQL and screens | DuckDB/Parquet | F2 | — |
| 22 | Spark / Advanced Compute | Local DuckDB + Polars + process-pool parallelism across SPEC-0009 workers. Optional Ray or Dask later | Polars (MIT), Dask (BSD-3), Ray (Apache-2.0) | F3 | Laptop-scale. Out-of-core via DuckDB |
| 23 | GPU nodes | Optional local CUDA via PyTorch wheels in the overlay | PyTorch (BSD-3) | F3 | Depends on hardware |
| 24 | API deployment of models | `sq.app.serve(name)` on loopback only. Opt-in | FastAPI (MIT), uvicorn (BSD-3) | F3 | Loopback by default |
| 25 | Real-time collaboration | Not planned. Optional later | jupyter-collaboration (BSD-3) | F3 | Single user |

### 6.2 Query layer (BQL → SSQL)

| # | BQL capability | SSQL / `sq` equivalent | Tier |
|---|---|---|---|
| 26 | String queries + Python object model | SSQL text and the `sq.Q` fluent builder share one AST (SPEC-0015 §4.6) | F0 |
| 27 | `bq.execute`, `combined_df` | `sq.query(...)` returns Arrow. Add `.to_pandas()` / `.to_polars()` and a `sq.combine([...], on=...)` helper | F0 |
| 28 | Universes: members, list, filter, set ops | `members`, `ids`, `screen`, `+ & -` (already present) | F0 |
| 29 | `with()` global params, `fill`, `currency`, `dates` | `dates … fill`, `as_of … currency` stages (present). Per-item overrides are missing (§7) | F0 |
| 30 | PIT `as_of_date` | Mandatory `as_of` with `pit rolling/fixed` (present, and stronger than BQL) | F0 |
| 31 | Fiscal `fpt/fpo` | `period=FY|FQ|LTM`, `offset` (present). Absolute reference, ranges, blended and calendarisation are missing | F1 |
| 32 | Estimates `ae`, `est_source`, broker level | Missing. Needs an estimates dataset (§7) | F2 (data-bound) |
| 33 | Group functions | Present as `by=` on cross-sectional and aggregate functions. One-row-per-group output and multi-key grouping are missing | F1 |
| 34 | Time-axis reductions (`avg(px(dates=..))`, `first/last`, `cum*`, `product`, `corr`, `beta`) | Partly present (rolling_*, cumret). Explicit time-reduce functions are missing | F1 |
| 35 | peers, holdings, segments, bonds/loans of issuer, options/futures chains, curves, countries | Missing (§7) | F1–F3 by data availability |
| 36 | Saved screens as universes | `saved("name")` (present) | F0 |
| 37 | Identifier translation (`translateSymbols`) | `listing(u, prefer=primary|composite)` over `entity_map` (D1) | F1 |
| 38 | Technical indicator fields (`emavg`, `rsi`) | `ta.*` derived-field namespace with params | F1 |
| 39 | `mode=cached` | Result cache (row 18). Transparent | F1 |
| 40 | `preferences(addcols=all)` | `options` stage (§7.2) | F1 |
| 41 | Excel `=BQL()` | Out of scope (no spreadsheet). Equivalent: SSQL cell magic `%%ssql`, plus the command-bar `SSQL <query>` that opens a result grid | F1 |

### 6.3 Python library parity

| # | BQuant lib | SQuant equivalent | OSS (licence) | Tier |
|---|---|---|---|---|
| 42 | `bqplot` | Ship **bqplot itself**. It is Apache-2.0 and the protocol-compatible choice | bqplot (Apache-2.0) | F1 |
| 43 | `bqviz` (QSpreadPlot, KDEPlot, LinePlot, BarPlot, HistPlot, InteractiveLinePlot) | `sq.viz.*` with one-call charts: `line`, `linked_lines`, `bar`, `hist`, `kde`, `qspread`, `heatmap`, `scatter`, `box`, `radar`, `choropleth`. Plotly and bqplot backends, plus a Sentinel theme | Plotly (MIT), bqplot, SciPy KDE (BSD-3) | F1 |
| 44 | `bqwidgets` (TickerAutoComplete, DataGrid, pickers, progress/status) | `sq.ui.*`: `SecurityPicker` (catalog-backed autocomplete with D1 FIGI resolution), `UniversePicker`, `FieldPicker`, `AsOfPicker`, `DateRange`, `Grid` (ipydatagrid), `StatusBar`, `Progress`, `Accordion`, `Tabs`. Built as anywidget components | anywidget (MIT), ipywidgets (BSD-3), ipydatagrid (BSD-3) | F1 |
| 45 | High-performance grid | Native dot-app tables use the desktop's shared Perspective engine (SPEC-0020 §4.15, SPEC-0016 §4.5); notebook grids use `ipydatagrid` (`sq.ui.Grid`). *(Correction, 2026-12-09, issue #102: `perspective-python` was dropped from the notebook layers by owner decision, SPEC-0009 §4.12.1, SPEC-0015 §4.12.)* | Perspective JS (Apache-2.0, desktop only), ipydatagrid (BSD-3) | F1 |
| 46 | App framework (what nbappinator fills on BQuant) | `@sq.widget` / `ParamSpec`. The auto-generated control bar (SPEC-0016) becomes the first-party framework | — | F1 |
| 47 | `bqfactor` (`Factor`, `analysis_context`, `explore`, `plot`, quantiles, IC) | `sq.factors.Factor(expr).analyze(universe, start, end, freq, n_quantiles)` producing a tear sheet: quantile returns, Q-spread, IC by horizon, decay, turnover (SPEC-0017 §4.3) | NumPy, Polars, SciPy | F1 |
| 48 | Backtest library / Equity Signal Lab | SPEC-0017 Rust event-driven engine plus `sq.backtest`. Signal library seeded with ~30 documented signals (value, quality, momentum, revisions, low-vol) | — | F2 |
| 49 | PORT optimizer, MAC3 risk | `sq.portfolio`, `sq.risk`. User-built fundamental factor model. Optimisation via skfolio and clarabel | skfolio (BSD-3), clarabel (Apache-2.0), cvxpy (Apache-2.0) optional | F2 |
| 50 | TCA model | Simple cost and impact models in the backtest engine (spread + sqrt impact) | — | F2 |
| 51 | Textual Analytics (news + LMs) | `sq.text`: news store with PIT timestamps, sentiment via a local model | sentence-transformers (Apache-2.0), ONNX Runtime (MIT) | F3 |
| 52 | Intraday Analytics | Defer. SPEC-0015 excludes QuestDB intraday queries | — | F3 |
| 53 | Spark ML nowcasting | scikit-learn + statsmodels (Granger tests) + joblib parallelism; network viz | scikit-learn (BSD-3), statsmodels (BSD-3), networkx (BSD-3), joblib (BSD-3) | F2 |
| 54 | Econometrics / vol models | statsmodels, `arch` (NCSA), linearmodels (NCSA) | — | F2 |
| 55 | Fixed-income pricing (curve, duration, Z-spread) | QuantLib-Python (BSD-style "QuantLib license") or a small in-house Rust module | QuantLib (permissive BSD-like) | F3 |
| 56 | Maps | Plotly choropleth (MIT). ipyleaflet (MIT) optional | — | F2 |

### 6.4 AI assistant (BQuant Assistant → SQuant Assistant, SPEC-0018)

| # | BQuant Assistant capability | SQuant equivalent | Tier |
|---|---|---|---|
| 57 | NL → BQL / PyBQL | NL → SSQL text **and** `sq.Q` code, validated by `query.compile` before display. Compiler error codes (E1xx–E4xx) feed a self-repair loop | F1 |
| 58 | Screens and universes | NL → `universe screen(...)` plus a preview row count | F1 |
| 59 | Insert / run / debug with approval before reading or writing the notebook | `NotebookEditProposal` (SPEC-0016 §4.8). Every read of cells or outputs and every write or run is an explicit approval card with a diff. Runs go to the sandboxed kernel | F1 |
| 60 | Explain selected code | Context-menu "Explain" on a cell or selection | F1 |
| 61 | Docs Q&A grounded in Help Center, examples and libraries | Local retrieval over the SSQL reference, field catalog, examples gallery and `sq` docstrings (SPEC-0018 §4.3) | F1 |
| 62 | Visualisation recommendations (Plotly, widgets) | Generates `sq.viz` / `sq.ui` code | F1 |
| 63 | Field discovery across 22k fields | Tool `fields.search` over our catalog. The assistant must never invent field IDs (compile check) | F1 |
| 64 | Data-egress control | SPEC-0018 consent and redaction for cloud LLMs. A local-model option | F1 |

---

## 7. SSQL gap analysis vs SPEC-0015 draft (§4.5–§4.8)

**What the draft already has:**
- Stages: `universe`, `let`, `where`, `select`, `dates … freq … fill`, `as_of … pit … adjust … currency`, `order`, `limit`, `shape`
- Universes: `ids`, `members`, `watchlist`, `saved`, `screen`, set ops
- Functions: time-series `lag/diff/pct_change/ret/cumret/rolling_*/ewm`; cross-sectional `rank/pct_rank/zscore/demean/winsorize/bucket/neutralize` with `by=`; aggregates `avg/sum/median/count/min/max/wavg` with `by=`; scalar `abs/log/exp/sqrt/sign/coalesce/if_else/is_null`
- Fields: fundamentals with `period/offset/calendarize`, macro, fx, kpi
- PIT semantics stricter than BQL

**Naming guidance:** generic English words (`members`, `filter`, `rank`, `avg`) are fine. Do **not** reuse BQL's distinctive tokens or structure:
- the `get/for/with/preferences` clause names
- the `#var` sigil
- camelCase forms such as `groupZscore`, `translateSymbols`, `equitiesUniv`, `curveMembers`, `screenresults`
- the abbreviations `fpt/fpo/fpr/ae`
- the `'TICKER Yellowkey'` identifier format

### 7.1 Gaps, ranked by research impact

| # | Gap (BQL capability absent in draft) | Proposed SSQL addition (our names) | Tier |
|---|---|---|---|
| G1 | **Explicit axis for reductions.** BQL's `avg(px(dates=..))` reduces over time while `groupAvg` reduces over the universe. Ambiguity is a known BQL pain point. The draft only has cross-sectional aggregates and fixed-n rolling | Namespaces: `ts.*` (per instrument along time) and `xs.*` (per date across the universe). For example `ts.mean(px.close, 30d)`, `ts.last(x)`, `ts.first(x)`, `ts.std`, `ts.min/max`, `ts.sum`, `ts.count`, `ts.product`, `ts.cagr(x)`, `ts.cumsum/cumprod/cummax/cummin/cummean`, `ts.net_change`, `ts.pct_diff`; `xs.rank/zscore/...`. Keep un-prefixed aliases for the existing functions | F1 |
| G2 | **Window-to-scalar vs window-to-series.** BQL `rolling(expr, iterationdates=range)` evaluates any expression on a moving window | `roll(expr, window=63d, step=freq)`: generic rolling evaluation of any `ts.*` reducer. Windows in calendar (`30d`, `3m`) or observation (`20obs`) units | F1 |
| G3 | **Per-item parameter overrides** (`px_last(dates=range(-30d,0d), fill=prev, currency=USD)`) | Field-call parameters on any field: `px.close(window=-30d..0d, fill=prev(5), currency="USD")`. Stage-level `dates/fill/currency` become defaults (our analogue of `with`) | F1 |
| G4 | **Statistical pair functions** (`corr`, `covar`, `beta(x, bench)`, `alpha`, `rsq`, `skew`, `kurt`, `quantile`) | `ts.corr(x, y, n)`, `ts.cov`, `ts.beta(ret, bench=ids("IDX:IBOV"), n=252)`, `ts.alpha`, `ts.r2`, `ts.skew`, `ts.kurt`, `ts.quantile(x, q, n)`; `xs.quantile(x, q, by=)` | F1 |
| G5 | **Benchmark / cross-universe value lookup** (BQL `beta(ret,'INDU Index')`; a `value()` lookup is claimed but [U]) | `ref(expr, of=ids("…"))` broadcasts another instrument's series onto each row (aligned by date). `of=parent(index)` gives the security's own benchmark | F1 |
| G6 | **Grouped output shape.** `group(x, by)` returns one row per group, and multi-key `by=[year(maturity()), sector]` is supported | `select … by sector, year(fa.period_end)` or a `group by k1, k2` stage that collapses to one row per group per date. Aggregates without a group stage keep broadcast semantics | F1 |
| G7 | **`let` reuse with filtering on variables** (`filter(members(..), #z>2)`) | Allow `let` names inside `screen(...)` and `where`. Document evaluation order: `let` resolves before `universe screen`. Today `let` follows `universe` | F1 |
| G8 | **Absolute fiscal reference, period ranges and multi-period output** (`fpr=2016Q4`, `fpo=range(-9Q,0Q)`) | Field params `fiscal=2023Q3` or `fiscal=2022Q1..2024Q4`, and `offset=-8..0`. Output gains `fiscal_period`, `period_end` and `known_at` columns (one row per period) | F1 |
| G9 | **Blended / calendarised periods** (`BA`, `BT`, `fa_period_year_end=C1231`) | `period=NTM|BF12M-like "fwd12m"|LTM|FY|FQ|FH`, `year_end="12-31"|fiscal`. Generalises the existing `calendarize` | F2 |
| G10 | **Estimates** (`ae=E`, `est_source=BST/CGD`, broker level, revisions) | Namespace `est.*` (`est.eps`, `est.revenue`, `est.target_price`, `est.rating`) with params `stat=mean|median|high|low|count|std`, `source=consensus|guidance|broker("…")`, `basis=actual|estimate|both`, `window=-3m..0d` (revision series). PIT through estimate vintages. **Dataset-gated** (`DatasetUnavailable` when missing) | F2 |
| G11 | **Universe expanders** | `holdings(fund_or_portfolio, at=…)` with carried columns `weight`, `position`, `market_value`; `peers(id, method="sector"|"user:<list>"|"correlation")`; `segments(id, by=product|geography, level=)`; `issuer_debt(id, kind=bonds|loans)`; `chain(id, kind=options|futures, expiry=…, moneyness=…)`; `curve(id)`; `all(asset_class=equity, status=active, primary=true, country=…)` (screenable universe); `countries(region=…)`; `portfolio("name")` (our PORT store) | F1 (holdings, peers, portfolio, all) / F3 (chain, curve) |
| G12 | **Universe-carried attributes** (`id().weights`, `id().positions`) | `member.weight`, `member.position`, `member.since` exposed by expanders | F1 |
| G13 | **Identifier translation** (`translateSymbols`, `relativeIndex`, `equitypricingticker`) | `listing(u, prefer=primary|composite|fundamental)`; field `ref.benchmark` | F1 |
| G14 | **Set membership and ranges in predicates** (`x in [..]`) | `x in ("USD","EUR")`, `x between a and b`, `not` | F0 |
| G15 | **Time-series masks** (`matches(x, cond)`, `dropna`, `if` with `nan`) | `ts.keep(x, cond)`, `drop_null(x)`, `null` literal, `if_else` accepting null | F1 |
| G16 | **Bucketing variants** (`cut(x,10)`, `groupRank`, `groupSort`) | `xs.ntile(x, n, by=)` (alias of `bucket`), `xs.top(x, n, by=)`, `xs.bottom(x, n, by=)` (boolean masks for screens), `xs.sort` via the `order` stage per group | F1 |
| G17 | **Math and date breadth** | `ceil floor round(x,n) mod pow/^ ln square clip`; `year() quarter() month() weekday() days_between(a,b)`; date arithmetic `d - 30d` | F0 |
| G18 | **String functions** (needed for screening on names and descriptions) | `contains(s, "…")`, `starts_with`, `lower`, `upper`, `len`; regex excluded (keeps the compiler simple and DoS-safe) | F1 |
| G19 | **Magnitude literals and relative dates** (`10B`, `-1Y`, `0D`, `today`) | Numeric suffixes `k m bn tn` and relative dates `-1y..0d` resolved against `as_of` (never wall-clock), so they stay deterministic under D3 | F0 |
| G20 | **Technical indicators as parameterised fields** (`emavg(period=20)`, `rsi`) | `ta.ema(px.close, 20)`, `ta.rsi(px.close, 14)`, `ta.macd`, `ta.bbands`, `ta.atr`, `ta.williams_r(14)` as macro-expanded `ts.*` derivations in `fields.toml` | F1 |
| G21 | **Output preferences** (`addcols=all`, column naming, alignment `aligndatesby`) | `options` stage: `options addcols(all|none), align(calendar|instrument), names(short|full), drop_null_rows(true)` | F1 |
| G22 | **Value metadata accessors** (`.value`, `.period_end_date`, currency, date) | `x.date`, `x.known_at`, `x.period_end`, `x.currency` as metadata projections for any field | F1 |
| G23 | **Per-item currency and unit control** | Per-field `currency=` (G3), plus `unit=` (`mn`, `bn`) display scaling (no data change) | F1 |
| G24 | **User data and user fields** (CDE, BYO data) | `user.<name>` fields registered by `sq.fields.define_user` and `sq.data.register` (rows 19 and 21), with PIT `known_at` mandatory | F2 |
| G25 | **Ownership, ESG, ratings, supply chain, segment data** | Field namespaces `own.*`, `esg.*`, `rating.*`, `chain.*`, `seg.*` reserved now. Dataset-gated | F2–F3 |
| G26 | **Guided builder metadata** (BQL Editor autocomplete) | The function registry exposes signature, axis, arg types and docs (machine-readable `squant.functions.v1`). It is shared by the builder, docs and assistant | F1 |
| G27 | **Large-result guidance** (BQL "too large; apply filter/group") | Keep the compile-time `QueryTooLarge`, and add a suggested rewrite in the error (`E4xx` hint: add `group by` or `limit`) | F1 |
| G28 | **Saved queries as named functions** | `saved_query("name")` reusable in `let`. The `.sqq` files already exist for universes, so generalise them to expressions | F2 |

### 7.2 Proposed grammar delta (illustrative EBNF additions to SPEC-0015 §4.6)

```
stage     += "group" "by" expr ("," expr)*
           | "options" opt ("," opt)*
           | "params" param ("," param)*                    # stage-level defaults for field params
uterm     += "holdings" "(" STRING ["," "at" "=" DATE] ")"
           | "peers" "(" STRING ["," "method" "=" STRING] ")"
           | "segments" "(" STRING "," kwargs ")"
           | "issuer_debt" "(" STRING ["," kwargs] ")"
           | "chain" "(" STRING "," kwargs ")"
           | "all" "(" kwargs ")" | "portfolio" "(" STRING ")" | "countries" "(" kwargs ")"
           | "listing" "(" uexpr ["," kwargs] ")"
fieldcall := FIELD_ID ["(" kwargs ")"]                      # per-item overrides (window, fill, currency, period, offset, fiscal, stat, source, basis)
expr      += expr "in" "(" literal ("," literal)* ")" | expr "between" expr "and" expr
           | expr "." META                                   # date | known_at | period_end | currency
literal   += NUMBER SUFFIX | RELDATE | "null"               # SUFFIX := k|m|bn|tn ; RELDATE := [+-]INT (d|w|m|q|y|obs)
range     := (DATE|RELDATE|FISCAL) ".." (DATE|RELDATE|FISCAL)  # FISCAL := YYYY[Q1-4|H1-2]
```

**Example parity queries.** Each is written in our syntax, not a BQL transliteration.

1. Sector-relative z-score screen:
   `universe screen(members("IDX:IBOV"), xs.zscore(ts.last(px.close), by=ref.sector) > 2) | select z = xs.zscore(val.pe, by=ref.sector) | as_of 2026-12-05T21:00:00Z`
2. EPS history:
   `universe members("IDX:SPX") | select eps = fa.eps_diluted(period=FQ, offset=-8..0) | as_of … | shape long`
3. Revision breadth:
   `universe members("IDX:R3K") | select rev = ts.pct_diff(est.eps(offset=1, window=-3m..0d)) | as_of …`
4. Fund exposure by sector:
   `universe holdings("FUND:XYZ", at=-1y..0d freq Q) | group by ref.sector | select mv = sum(member.market_value / 1m) | as_of …`
5. Beta to a benchmark:
   `universe members("IDX:IBOV") | select b = ts.beta(px.return, bench = ref(px.return, of=ids("IDX:IBOV")), n = 252) | as_of … adjust total_return`

### 7.3 Things SSQL should deliberately do *better* than BQL

- Mandatory `as_of` and adjustment (D3), with `explain()` provenance (D5). BQL relies on implicit "now".
- Deterministic relative dates, anchored to `as_of` rather than the wall clock.
- One AST shared by text, Python builder, visual builder and assistant, with stable error codes.
- An explicit axis (`ts.` / `xs.`), which removes BQL's most common ambiguity.
- Local result caching keyed by `query_hash` + `data_fingerprint`. No server-side processing-time limits.

---

## 8. Priority summary — top 15 for parity (ordered)

1. **F0:** Embedded Jupyter-protocol notebook (JupyterLab + ipykernel in the SPEC-0009 sandbox) with `sq` preloaded. Resolve the Marimo vs Jupyter question in SPEC-0016.
2. **F0:** SSQL core per SPEC-0015 plus G14/G17/G19: predicates, math and date breadth, relative dates and magnitude literals.
3. **F0/F1:** Field catalog with per-item parameters (G3), fiscal reference and ranges (G8), and metadata accessors (G22).
4. **F1:** Explicit `ts.*` / `xs.*` reducers, generic rolling (G1, G2) and statistical pair functions (G4, G5 benchmark `ref`).
5. **F1:** `group by` with one-row-per-group output (G6) and `let` usable in screens (G7).
6. **F1:** Universe expanders: `holdings`, `peers`, `portfolio`, `all(...)` screenable universe, `listing` translation (G11–G13).
7. **F1:** SSQL Builder panel and SSQL Reference panel, driven by a machine-readable function registry (G26).
8. **F1:** `sq.ui` widget kit (SecurityPicker autocomplete, pickers, Grid, Progress, Accordion, Tabs) on anywidget, ipywidgets and ipydatagrid.
9. **F1:** `sq.viz` one-call charts (line, linked lines, bar, hist, KDE, heatmap with click events, scatter, box, radar, Q-spread) on Plotly and bqplot.
10. **F1:** Notebook → app publishing with a Present/app mode (Voila-style), `.NAME` dot-apps and the `WIDGETS` gallery.
11. **F1:** `sq.factors` tear sheet (quantile returns, Q-spread, IC by horizon, turnover) as the `bqfactor` analogue.
12. **F1:** SQuant Assistant: NL→SSQL validated by the compiler, approval-gated insert/run/explain, docs- and catalog-grounded retrieval.
13. **F1:** Examples gallery with "copy to my projects" templates mirroring the featured workflows (factor monitor, fund holdings, RV, ESG scoring, economics, TA, %R backtest).
14. **F1:** Scheduling plus signed export bundles (the local replacement for Launchpad sharing).
15. **F2:** Estimates (`est.*`), the backtest engine and signal library, portfolio optimisation and risk (skfolio), and BYO data and user fields (`user.*`).

## 9. Unverified or unresolved items

- **Help Center internals [U]:** the tabs *Examples / User Guide / Research / Learn*, the *Title / Asset Class / Workflow* columns and the "Add to My Projects" action. Only the Help Center's existence and its example notebooks are confirmed (S5, S16).
- **Featured Workflow names [U]:** Earnings Season Factor Monitor, Credit Peer Curve Analysis, Fund Holdings Analyzer, ESG Scoring Dashboard, Economics Dashboard, Technical Analysis. Not found publicly.
- **ESG app, bond RV heatmap app, Equity Relative Value sample [U]:** described only from owner screenshots.
- **Management Console workload timeouts [U]:** only a "Management Center" is confirmed.
- **BQL functions not found in any public example [U]:** `ungroup`, `bins`, `ntile`, `top`, `bottom`, `between`, `sort`, `quantile`, `value()`, `znav`, `avail`, string functions, and `list()` as a function. Python `response[0].df()` is also unconfirmed.
- **Short parameter forms [P]:** `fpr` and `ae` are confirmed only in third-party examples. Their exact long-form mapping is inferred.
- **Library names with no public evidence [U]:** `bqport`, `bq.strategies`, `bqalt`, MARS pricing libraries. Their purpose and API are also unknown. `bqlmetadata` has only an import line.
- **Equity Signal Lab and backtest library [U]:** Python API surface unknown.
- **BQuant Assistant [U]:** UI placement (panel vs inline), model, and diff/preview UX are not disclosed.
- **Enterprise S3 API, CI and API-deployment [U]:** no public detail.
