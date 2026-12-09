# SPEC-0036: Options Positioning Analytics (Dealer Gamma Exposure, Gamma Flip, Max Pain) and the Prediction-Markets Board (Kalshi + Polymarket, Read-Only)

- **Spec ID:** `SPEC-0036`
- **Status:** `Approved`
- **Execution Wave:** `Wave 6 (proposal)`. M1 runs after SPEC-0022 M1 and SPEC-0028 M1 are merged; M2 runs after M1, SPEC-0028 M2 and SPEC-0020 are merged.
- **Model Routing:** Implementer: Claude Opus 5.5 (high) or Antigravity Gemini 4 Neon; Reviewer: Claude Opus 5.5 (high)
- **Depends On:**
  - **Hard:**
    - `SPEC-0022` M1: `sentinel_core::analytics` (`vol::{OptionRight, implied_vol}`, `AnalyticsError`), the `option_chain_snapshots` schema, the `fetch_analytics_arrow` door, `SXA1`, `AnalyticsHostContext` and the live-vs-demo rule.
    - `SPEC-0028` M1: the `providers.toml` policy rows, the opt-in gate (`FetchMode`, `OptInGrant`) and HTTP resilience.
    - `SPEC-0028` M2: `sentinel_core::calendar::Anbima`.
    - `SPEC-0028` Amendment A4 carving `src/prediction/**` out of its boundary (pre-flight P7; one joint amendment with SPEC-0033 PF-3 and SPEC-0034 P5).
    - `SPEC-0011` consolidated catalog amendment (pre-flight P5).
    - `SPEC-0020`: UI kit, Panel Host and the demo workspace.
  - **Soft (demo data is served until they land):**
    - `SPEC-0007`: the live topics `prediction:book|trade:<venue>:<symbol>`.
    - `SPEC-0026` and the `SPEC-0006` desktop host-bridge follow-up: the `PredictionSource` transport (X-3, X-4).
    - The `option_chain_snapshots` writers: SPEC-0022 XS-6, XS-7 and XS-8.
    - `SPEC-0031`: official central-bank meeting dates.
- **Target Subsystem(s):** `crates/sentinel-core` (new `analytics/positioning`, `analytics/prediction`), `crates/sentinel-providers` (new `src/prediction`), `apps/desktop/src-tauri` (new host-op sub-modules), `apps/desktop/src/widgets` (two new packs)
- **Branch / Worktree Convention:** `feat/spec-0036-m1-positioning-prediction-core`, then `feat/spec-0036-m2-host-ops-widgets`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (§6 prediction markets), `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-providers/AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/research/2026-12-07-fincept-functional-inventory.md` §18–§21 (leads only)

> **Clean-room provenance (binding).** This Spec was written by an untainted author. Its only inputs were:
> - the facts-only functional inventory `docs/research/2026-12-07-fincept-functional-inventory.md` §18–§21;
> - official API documentation and terms, fetched on 2026-12-07 and listed in Appendix A;
> - the original academic papers and public methodologies;
> - this repository's own specs.
>
> No FinceptTerminal source, clone or fork, and no Fincept-derived PersonalBB path, was opened. Every `[obs]` item in the inventory was either confirmed in an official source (Appendix A) or turned into an explicit Sentinel decision (Appendix B). Implementers of this Spec MUST also be untainted, and MUST NOT open those sources, even "to check a detail".
>
> **Legal finding that shapes this Spec (Kalshi).** The Kalshi Developer Agreement v1.1 was read in full on 2026-12-07. It says:
> - §1: "Accessing or using Kalshi's API shall be considered a binding acceptance of this Agreement."
> - §3: "Use of Kalshi APIs is expressly limited to facilitating a members own trading on the Exchange; all other usages are disallowed."
> - §3.1 prohibits "Collecting, caching, aggregating, or storing data or content accessed via the API except for purposes of facilitating your own trading on Kalshi", and adds "You may not share such data or content with third parties in any manner without prior written authorization."
> - §3.5 prohibits access "for any other benchmarking or competitive purposes".
> - §4.1.1 requires the user to be a Kalshi Member.
>
> These terms apply to keyless public market data too. Therefore:
> - **Kalshi is off by default** and sits behind the SPEC-0028 opt-in gate (pre-flight P6).
> - Kalshi data is **never persisted, never exported and never sent to AI**. *(Amendment A1: it is fetched on demand and held in memory only for the life of the view or session; rules R1–R5.)*
> - The Kalshi code path is built and tested only on synthetic fixtures.
>
> Enabling Kalshi is owner decision Q1.

> **Amendment A1 (2026-12-09, Architect — owner decision "Kalshi is on demand only"; issue #45):** the body is corrected in place; this block lists every change and why.
> - **Owner decision (2026-12-09):** "don't store Kalshi's data; load it on demand." Basis: the Kalshi Developer Agreement v1.1 §3 limits API use to facilitating the member's own trading, and §3.1 forbids "Collecting, caching, aggregating, or storing" the data outside that purpose and sharing it "with third parties in any manner". The `kalshi` policy row stays `export_class = "forbidden"`, `fetch_mode = "opt_in_download"`, `default_enabled = false` (P6, landed by PR #53). A1 does not grant Kalshi: the opt-in gate and Q1 still decide whether Kalshi is fetched at all.
> - **Rules (binding on M1 and M2; "Kalshi data" means every value received from a Kalshi REST or stream endpoint and everything derived from it: tickers, event and series keys, labels, rules text, prices, sizes, volumes, candles, board rows, ladder, decision and compare results):**
>   - **R1 — On demand, memory only.** Kalshi REST and stream data are fetched on demand and held in memory only for the life of the view (the mounted panel) or the session (the running provider host or desktop process). Nothing outlives the process. Revoking the grant clears every Kalshi entry before the next call returns (§4.5.5, unchanged).
>   - **R2 — No storage sink.** No disk cache, no spill or memory-mapped cache file, no Parquet or DuckDB write, no SQLite or C4 `userState` write, no `localStorage`, `sessionStorage` or IndexedDB write, no recorder segment, no log or telemetry field carrying a Kalshi value, and no handoff, fixture or screenshot holding live Kalshi data.
>   - **R3 — No export or sharing.** No export or download, no clipboard copy, no drag-out, no inclusion in any shared or exported workspace or layout, and no AI exposure (X-6, unchanged).
>   - **R4 — Live display only.** The UI shows Kalshi data live, with its freshness badge (D5), and nothing else.
>   - **R5 — Polymarket is unaffected.** Every Polymarket rule of this Spec stays as written, including persisted Polymarket–Polymarket compare links.
> - **Places corrected in place** (each carries an "Amendment A1" note):
>   - header legal finding (the "never persisted" bullet points to R1–R5);
>   - §2 M2 paths: screenshots come from demo or synthetic data only;
>   - §3: the realtime-connectors bullet (the SPEC-0007 recorder must refuse `kalshi`) and the persistence bullet (memory for the life of the view or session);
>   - §4.1: the Kalshi row's redistribution class;
>   - §4.3.6: a compare link with a Kalshi side is held for the session only and never written to `pred.links`;
>   - §4.5.2: the `/series` catalogue lives in memory for at most 24 h and never beyond the session;
>   - §4.5.4: the seed check records a status token per Kalshi seed, never a response value;
>   - §4.5.5: the memory-only rule now covers process lifetime and sinks;
>   - §4.6: the host ops never write Kalshi rows to the analytical or state store and keep no result cache;
>   - §4.7.2: what C4 may persist, the session-only Kalshi links in the Compare tab, and disabled export actions on Kalshi panels;
>   - §4.8: the S6 row;
>   - §4.9: X-1 (recorder refusal, follow-up in issue #45);
>   - §6: the providers persistence scan also rejects storage and recorder handles; a new host scan `SPEC0036_PRED_HOST_NO_STORAGE_OK`; the pack scan also rejects `sessionStorage`;
>   - §7: two new criteria, "Kalshi never reaches a storage or recorder sink" and "Kalshi export actions are disabled";
>   - §8 Q1: the storage part of Q1 is settled by A1;
>   - Appendix C: one row.
> - **Cross-Spec note (not executed here).** SPEC-0007's recorder (`stream/recorder`) is venue-generic and would write Kalshi segments if a host enabled it. It must refuse venue `kalshi`: write nothing, with a test that proves it. This is the X-1 recorder item, tracked as a follow-up in issue #45, and lands as a SPEC-0007 amendment on its own branch. **This amendment does not edit SPEC-0007**, which another branch is amending now. Until that refusal is on `main`, no composition may enable the recorder for a `prediction:*:kalshi:*` topic. The SHP1 transport of X-3 and X-4 carries Kalshi payloads in memory only: neither the host nor the desktop bridge journals, traces or records SHP1 payload bodies that hold Kalshi data.
> - **Scope.** No contract, schema, vector, op, argument or milestone order changes. The §2 boundary is unchanged. §6 and §7 only gain checks.

---

## 1. Goal

This Spec delivers two read-only analytics surfaces, built on pure, deterministic Rust kernels.

**(a) `OPOS`, options positioning, per underlying.** From one stored option-chain snapshot it computes:
- dealer gamma exposure per strike and in aggregate, both net and gross, under an explicitly chosen sign hypothesis;
- the gamma-flip level;
- the call and put gamma walls;
- max pain per expiry;
- the put/call ratios and open-interest concentration;
- a coverage ledger that records every excluded series and its reason.

Gamma is computed with Black–Scholes–Merton. The aggregation follows the public practitioner convention, and the UI never uses a third-party trademark.

**(b) `PRED` (with the `POLY` and `KALSHI` venue presets), a unified prediction-market board.** It reads Kalshi Trade API v2 and Polymarket Gamma and CLOB public REST metadata, read-only and keyless. It shows one displayed probability per outcome, using a documented rule that never invents 50 %. It also provides:
- event-structure classification (mutually exclusive, cumulative ladder, independent);
- an implied distribution for each ladder, with isotonic repair that is flagged when applied;
- central-bank decision odds;
- user-linked cross-venue comparison.

The realtime books stay with SPEC-0007, and this Spec only consumes their topics.

When the Spec is complete:
- every formula has golden vectors;
- both widgets run in demo mode on synthetic data and switch to live data automatically once their sources are wired;
- no Kalshi or Polymarket datum can be exported, persisted or reach an LLM.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **only** the paths below, in an isolated Git worktree. Everything else is a blocking violation. These are all **new** directories or files. SPEC-0022 globs (`crates/sentinel-core/src/analytics/**`, `crates/sentinel-core/tests/analytics_*.rs`, `crates/sentinel-core/tests/fixtures/analytics/**`, `apps/desktop/src-tauri/src/analytics/**`) cover some of them by pattern. They stay disjoint because SPEC-0022 M1 must be merged before this Spec starts (it is a hard dependency), and SPEC-0022 never creates these sub-paths.

**Disjointness with SPEC-0028.** SPEC-0028 §2 claims `crates/sentinel-providers/src/**` in every milestone, with a closed list of read-only exceptions: `src/stream/**`, `src/global/**`, `src/rosetta/**`, `src/news/**` (Amendment A1), `src/fundamentals_br/**`, `src/rates/**` and `src/official/econ_calendar/**` (Amendment A3), `src/brapi/**` and `src/official/b3_cotahist/**`. `src/prediction/**` is not in that list, so it falls inside the SPEC-0028 glob. This matters because SPEC-0036 M1 depends only on SPEC-0028 M1 (and M2 on SPEC-0028 M2), while SPEC-0028 M3 may still be open in parallel and still holds the `src/**` claim. Pre-flight **P7** removes the overlap: SPEC-0028 **Amendment A4**, worded like A3, excludes `src/prediction/**` from SPEC-0028 in every milestone. Without P7 on `main` the two Specs overlap, and M1 stops with `BLOCKED: pre-flight P7`. Reading is not owning: SPEC-0028's `policy_gate` may still glob `src/**/provider.toml` read-only, and this module ships no `provider.toml` (§4.5). The `crates/sentinel-core` paths of this Spec do not touch SPEC-0028's core paths (`src/calendar/**`, `src/lib.rs`, `tests/calendar.rs`).

### Authorized Paths — Milestone M1 (Closed List)
- `crates/sentinel-core/src/analytics/positioning/**` *(pure kernels, §4.2; the `mod.rs` stub is pre-created by P3)*
- `crates/sentinel-core/src/analytics/prediction/**` *(model, kernels, port, schemas, §4.3–§4.4; the `mod.rs` stub is pre-created by P3)*
- `crates/sentinel-core/tests/analytics_positioning.rs`, `crates/sentinel-core/tests/analytics_prediction.rs`, `crates/sentinel-core/tests/analytics_spec0036_perf.rs` *(`#[ignore]` release-mode gate, §5)*
- `crates/sentinel-core/tests/fixtures/analytics/positioning/**`, `crates/sentinel-core/tests/fixtures/analytics/prediction/**` *(synthetic only, including `prediction_vectors.json`, which the TS tests also use)*
- `crates/sentinel-providers/src/prediction/**` *(keyless REST metadata clients, §4.5; compiled through the `sentinel_has_prediction` hook, P1–P2; in-module `#[cfg(test)]` tests; synthetic fixtures under `src/prediction/fixtures/**`)*

### Authorized Paths — Milestone M2 (Closed List)
- `apps/desktop/src-tauri/src/analytics/positioning/**`, `apps/desktop/src-tauri/src/analytics/prediction/**` *(op handlers, §4.6; in-module tests; the stubs and dispatch lines are pre-created by P4)*
- `apps/desktop/src/widgets/positioning/**` *(the `OPOS` pack, §4.7.1)*
- `apps/desktop/src/widgets/predictions/**` *(the `PRED`/`POLY`/`KALSHI` pack, §4.7.2)*
- `docs/screenshots/ui-2.0/spec-0036/**` *(PNG captures only, taken from demo or synthetic data; a capture never shows live Kalshi data, Amendment A1 R2)*

### Architect Pre-Flight (outside this boundary; must be on `main` before the named milestone)

| Id | Before | File | Exact change |
|---|---|---|---|
| **P1** | M1 | `crates/sentinel-providers/build.rs` | Inside `main()`, add after the existing `global` lines:<br>`let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_prediction)");`<br>`let _ = writeln!(out, "cargo::rerun-if-changed=src/prediction/mod.rs");`<br>`if Path::new("src/prediction/mod.rs").exists() { let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_prediction"); }` |
| **P2** | M1 | `crates/sentinel-providers/src/lib.rs` | Add `#[cfg(sentinel_has_prediction)]` / `pub mod prediction;` next to the other `cfg` modules (alphabetical), and a module-doc bullet "`prediction` (SPEC-0036): keyless Kalshi/Polymarket REST metadata". The Cargo.toml is unchanged: `reqwest`, `sonic-rs`, `jiff`, `tracing` and `thiserror` are already declared. |
| **P3** | M1 | `crates/sentinel-core/src/analytics/mod.rs` (SPEC-0022-owned) | Add `pub mod positioning;` and `pub mod prediction;` (alphabetical). Create `crates/sentinel-core/src/analytics/positioning/mod.rs` and `.../prediction/mod.rs`, each containing only a `//!` module doc, so `main` compiles. Core `Cargo.toml` is unchanged: the kernels use only dependencies core already declares (`arrow-array`, `arrow-schema`, `jiff` with `std`, `serde`, `thiserror`) plus `std`. There is no regex or Unicode-normalization crate; text folding is the closed std-only table of §4.3.7. |
| **P4** | M2 | (a) `apps/desktop/src-tauri/src/analytics/mod.rs` (SPEC-0022-owned).<br>(b) Every construction site of `AnalyticsHostContext` outside `analytics/mod.rs` (SPEC-0006 XS-3 code; expected to be the single `fetch_analytics_arrow` handler in `apps/desktop/src-tauri/src/commands/datahub.rs`). The Architect locates them with `grep -rn "AnalyticsHostContext {" apps/desktop/src-tauri/src` and edits every hit that is not the struct definition. | 1. In (a), add `mod positioning;` and `mod prediction;`, with stubs `positioning/mod.rs` and `prediction/mod.rs` that each contain a `//!` doc and `pub(crate) async fn dispatch(_ctx: &AnalyticsHostContext, op: &str, _args_json: &str, _as_of: jiff::Timestamp) -> Result<Vec<u8>, crate::ipc_error::IpcError> { Err(crate::ipc_error::IpcError::UnknownOp { op: op.to_owned() }) }`.<br>2. In (a), in the op match, add two prefix arms before the unknown-op fallback: `op if op.starts_with("xa.opos.") => positioning::dispatch(ctx, op, args_json, as_of).await,` and `op if op.starts_with("xa.pred.") => prediction::dispatch(ctx, op, args_json, as_of).await,`.<br>3. In (a), add the field `pub prediction: Option<std::sync::Arc<dyn sentinel_core::analytics::prediction::PredictionSource>>` to `AnalyticsHostContext`, and an inherent constructor taking the pre-existing fields in declaration order: `pub(crate) fn new(analytical: sentinel_storage::AnalyticalStore, state: sentinel_storage::StateStore /* , any other field present on main, in order */) -> Self { Self { analytical, state, /* … */ prediction: None } }`, plus `pub(crate) fn with_prediction(mut self, p: std::sync::Arc<dyn sentinel_core::analytics::prediction::PredictionSource>) -> Self { self.prediction = Some(p); self }`.<br>4. In (b), replace each struct literal `AnalyticsHostContext { … }` with `AnalyticsHostContext::new(…)` carrying the same field values. X-4 later chains `.with_prediction(bridge)` at that site.<br>Done when `grep -rn "AnalyticsHostContext {" apps/desktop/src-tauri/src` returns only the struct definition, and `cargo check -p sentinel-desktop --all-targets` passes. |
| **P5** | M2 | Consolidated catalog amendment (`commands.rs`, `registry.rs`, `command_status.rs`, `catalog.ts`, parity test, dashboard tables, CI `CATALOG_OK` count) | Add two codes:<br>• `OPOS` "Options positioning", domain *Derivatives, FX & Crypto/Perps*, scope `Security`, asset classes `EQ`, `ETF`, `IDX`, `CC`.<br>• `PRED` "Prediction markets board", domain *News, Events & Predictions*, scope `Global`, no classes.<br>`POLY` and `KALSHI` already exist and are not changed. Status stays `Planned`. Both codes are subject to Q3.<br>Resulting counts: the `CATALOG_OK` total rises by exactly 2 over its value on `main` at pre-flight. The domain *Derivatives, FX & Crypto/Perps* gains exactly 1 code, the domain *News, Events & Predictions* gains exactly 1, and every other domain count is unchanged. The Architect records the before and after numbers in the P5 PR.<br>*Superseded by SPEC-0011 A2: `OPOS`/`PRED` move to a later catalog amendment (§4.8.8 item 2).* |
| **P6** | M1 | `crates/sentinel-providers/src/policy/providers.toml` (SPEC-0028-owned) | Both rows already exist on `main` from SPEC-0028 M1 §4.3.3 (`personal_use`, `personal_unverified`, `automatic`, `implemented = false`). P6 **overwrites only the fields listed here** and adds no row; every other field keeps its SPEC-0028 value.<br>`[providers.kalshi]`: `tos_class = "free_api_terms"`, `export_class = "forbidden"`, `licence = "LicenseRef-Kalshi-Developer-Agreement-1.1"`, `ai_exposure = "never"`, `fetch_mode = "opt_in_download"`, `default_enabled = false`, `terms_url = "https://kalshi-public-docs.s3.amazonaws.com/Kalshi-Developer-Agreement.pdf"`, `verified_at = 2026-12-07`.<br>`[providers.polymarket]`: `export_class = "personal_use"`, `licence = "LicenseRef-Polymarket-ToS"`, `ai_exposure = "never"`, `terms_url = "https://polymarket.com/tos"`, `unverified = ["ai_exposure"]`.<br>Policy-gate rule 3 then also requires X-1. |
| **P7** | M1 | `specs/SPEC-0028-providers-hardening.md` (SPEC-0028-owned), as an Architect amendment | **One joint amendment, A4.** A1 is SPEC-0032 (`news`), A2 is SPEC-0030 X-30-04 and A3 is the SPEC-0029/0030/0031 carve-outs (merged PR #24). P7, SPEC-0033 PF-3 (`src/macro_intl/**`) and SPEC-0034 P5 (`src/macro_us/**`) land together as **Amendment A4**, placed after A3 and shaped like A3. The SPEC-0036 items of A4 are:<br>1. **Carve-out.** `src/prediction/**`, including `src/prediction/fixtures/**`, is excluded from SPEC-0028's `crates/sentinel-providers` boundary in every milestone. The `src/**` glob of §2 does not reach it. SPEC-0036 writes nothing under `tests/` or `benches/`, so the `tests/**` glob needs no carve-out. In `sentinel-core`, SPEC-0036's paths (`src/analytics/{positioning,prediction}/**`, `tests/analytics_*.rs`, `tests/fixtures/analytics/**`) are disjoint from SPEC-0028's core paths and need no carve-out.<br>2. **§2 wording.** Under "`crates/sentinel-providers/src/**`, **except** these trees", add the bullet `src/prediction/**` (SPEC-0036, Amendment A4). In the Protected list, extend `crates/sentinel-providers/src/{stream,global,rosetta,news,fundamentals_br,rates}/**` to `{stream,global,rosetta,news,fundamentals_br,rates,macro_intl,macro_us,prediction}/**`.<br>3. **Shared hunks** (the §2 shared-hunk protocol; the second branch to merge rebases and re-applies only its own hunk): `src/lib.rs` gets `#[cfg(sentinel_has_prediction)] pub mod prediction;` (P2, alphabetical); `build.rs` gets the `sentinel_has_prediction` hook (P1); `src/policy/providers.toml` gets the P6 field overwrites on the existing `kalshi` and `polymarket` rows (no new row).<br>4. **Fixture gates.** `src/prediction/fixtures/**` is outside `tests/fixtures/`, so M3's `FIXTURES.toml` inventory, `fixtures_provenance` and `fixture_families` discovery never read it, like `src/fundamentals_br/fixtures/**` under A3 item 3. SPEC-0036 §6 (`FIXTURES.md` check) and §7 enforce synthetic-only provenance there.<br>5. **Policy gate.** `policy_gate` keeps globbing `src/**/provider.toml` read-only. `src/prediction/**` ships no `provider.toml` (§4.5), so it needs no rule-9 pending tolerance (unlike `macro_intl` and `macro_us`).<br>If SPEC-0028 M3 is open when A4 lands, its branch rebases and re-applies only its own hunks. If a different letter is free when A4 lands, the Architect uses it and SPEC-0036 cites it unchanged in meaning. |

Pre-flight gate: before writing code, the implementer verifies that P1–P3, P6 and P7 (M1), or P4–P5 (M2), are on `main`, together with the hard dependencies in the header. If any is missing, stop and report `BLOCKED: pre-flight <id>` (for example `BLOCKED: pre-flight P7` when the SPEC-0028 carve-out of `src/prediction/**` is absent).

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, every crate `Cargo.toml`, `crates/sentinel-providers/build.rs`, `apps/desktop/src-tauri/build.rs`
- Every other file under `crates/sentinel-core/**`, including `src/lib.rs`, `src/analytics/{mod.rs,vol.rs,schema.rs,…}` (SPEC-0022), `src/calendar/**` (SPEC-0028), `commands.rs`, `registry.rs`, `command_status.rs` and `datahub.rs`
- Every other file under `crates/sentinel-providers/**`, including `src/lib.rs`, `src/stream/**` (SPEC-0007), `src/policy/**`, `src/http/**`, `src/rate_limit/**` (SPEC-0028), `src/global/**`, `src/rosetta/**`, `tests/**` and `benches/**`
- `crates/sentinel-storage/**`, `crates/sentinel-host/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-mcp/**`, `crates/sentinel-extract/**`, `python/**`
- `apps/desktop/src-tauri/src/**` outside the two M2 sub-modules, including `analytics/mod.rs` (SPEC-0022) and `lib.rs`; `apps/desktop/src/{ipc,registry,shell,command-bar,styles,telemetry,ui,main.ts}/**`; every other `apps/desktop/src/widgets/<pack>/**`; `apps/desktop/{package.json,package-lock.json,tsconfig.json,index.html,vite.config.*,playwright.config.*}`
- `docs/**` (except `docs/screenshots/ui-2.0/spec-0036/**`), `tools/**`, `specs/**`, `.sentinel/**`, `.github/**`

---

## 3. Out of Scope

- **Realtime connectors.** The Kalshi and Polymarket WebSocket clients, the REST book resync (`/markets/{t}/orderbook`, CLOB `/book`), signed handshakes and the recorder all belong to SPEC-0007. This Spec only subscribes to `prediction:book:<venue>:<symbol>` and `prediction:trade:<venue>:<symbol>`. *(Amendment A1: the SPEC-0007 recorder must refuse venue `kalshi` and write nothing for it; that refusal is a SPEC-0007 follow-up tracked in issue #45, not part of this Spec.)*
- **Order entry, signed REST or any write.** Ingestion is keyless and read-only. There are no Kalshi write tokens.
- **Persistence of prediction-market data.** Nothing from Kalshi or Polymarket is written to Parquet, DuckDB or SQLite by this Spec. The host keeps snapshots in memory only (§4.5.5). Bitemporal replay of past boards is not offered (§4.8). *(Amendment A1: Kalshi data is loaded on demand and held in memory only for the life of the view or session. It reaches no disk cache, no storage of any kind, no recorder segment, no export and no shared or exported workspace, whichever Spec owns the sink.)*
- **Persisting derived positioning results.** "What-if" parameter sets are computed on read and never stored.
- **Option-chain writers.** B3, US and Deribit chain ingestion stays with SPEC-0022 XS-6, XS-7 and XS-8. This Spec only reads `option_chain_snapshots`.
- **The DI1 curve and per-expiry rate interpolation** (SPEC-0030, BR rates and fixed income). v1 uses a flat rate (§4.2.2).
- **Official economic and central-bank calendars** (SPEC-0031), **news providers** (SPEC-0032), **fundamentals and CVM** (SPEC-0029) and **BR fixed income** (SPEC-0030).
- **`WIRP`** (rate probabilities from futures), **`OMON`, `OVME`, `OVD`** and the Greeks grid.
- **The `CENB` Kalshi block** (SPEC-0021). It may adopt `xa.pred.event.v1` decision odds later, through an X-5 amendment.
- **Automatic cross-venue market matching.** Comparison runs only on user-created links (§4.3.6).
- **MCP or AI tools over either surface** (X-6).
- **Local volatility, dividend schedules, American early-exercise pricing, and intraday chain streaming.**

---

## 4. Contracts & Types

Rules S1–S6 and D1–D5 apply throughout. These rules bind every milestone:

- No `.unwrap()`, `.expect()`, `println!`, `dbg!`, `todo!()` or `unimplemented!()` in production code. No lock is held across `.await`.
- Core kernels are pure: no I/O, no clock, no `std::time::SystemTime`, no randomness. Identical inputs on the same binary give bit-identical outputs. Across OSes, outputs agree within `1e-12` relative.
- Times are `i64` UTC nanoseconds in core and `jiff::Timestamp` at the edges. `jiff` is the only date-time crate.
- No `console.log`, hex colour literals, `fetch(`, `XMLHttpRequest`, `WebSocket` or `EventSource` in the widget packs. Widgets get data only through `ctx.dataHub.queryArrowBatch` and `ctx.dataHub.subscribeTopic`.

### 4.0 Placement and Rule S1

| Piece | Location | Why |
|---|---|---|
| Positioning and prediction kernels, prediction model types, the `PredictionSource` port, Arrow schemas | `sentinel_core::analytics::{positioning, prediction}` | Core has zero internal edges. The desktop host, `sentinel-providers` and `sentinel-squant` may all depend on core, so the formulas exist once. This is the same decision as SPEC-0022 §4.0. |
| Keyless REST clients and the in-memory snapshot service | `sentinel_providers::prediction` (cfg `sentinel_has_prediction`) | All outbound HTTP goes through `HttpGateway` and `RateLimiter` (providers `AGENTS.md` §3). Desktop never links providers (S1). |
| Op handlers | `apps/desktop/src-tauri/src/analytics/{positioning,prediction}` | They reuse the SPEC-0022 door (`fetch_analytics_arrow`, `SXA1`, the live-vs-demo rule), so no new IPC command is needed. |
| Widgets | `apps/desktop/src/widgets/{positioning,predictions}` | Each pack is discovered through the SPEC-0011 glob `../widgets/*/index.ts`. |

The data path for PRED: providers `PredictionService` runs in `sentinel-host` (SPEC-0026) and implements the core `PredictionSource` trait. The host exposes it over SHP1 (X-3). The desktop bridge implements the same trait over SHP1 (X-4) and injects it into `AnalyticsHostContext.prediction` (P4). The `xa.pred.*` ops then call it.

While `prediction` is `None`, every `xa.pred.*` op whose arguments and `asOfUtc` are valid returns `IpcError::DatasetUnavailable { dataset: "prediction_source" }` (check order of §4.6), so the widget switches to demo (SPEC-0022 §4.1 rule). No secret and no vendor HTTP client ever reaches `apps/desktop`.

### 4.1 Sources, Licences and Redistribution Classes (S6)

| Source | Used for | Auth | Licence / terms (read 2026-12-07) | Redistribution class | Flags for the future nonprofit OSS release |
|---|---|---|---|---|---|
| Kalshi Trade API v2 (`external-api.kalshi.com/trade-api/v2`) | board, event detail, candles | none for market data | Kalshi Developer Agreement v1.1 (proprietary): §3 member's-own-trading only; §3.1 no collecting, caching, aggregating or storing; no third-party sharing; §3.5 no benchmarking or competitive use; §3.7 no sublicensing; §6.4 public statements need approval | **forbidden**: display-only, no export, no persistence, no AI, opt-in only (P6). Fetched on demand and held in memory only for the life of the view or session; live display with freshness only (Amendment A1) | Shipping the client code is not data redistribution, but §6.4 requires written approval for public statements about the Kalshi API. Decide before any public release (Q1, Q7). |
| Polymarket Gamma API (`gamma-api.polymarket.com`) and CLOB API (`clob.polymarket.com`) | board, event detail, search, history | none | Polymarket Terms of Use (proprietary), checked 2026-12-07: §5.1 grants "a personal, limited, revocable, non-exclusive, non-sublicensable, non-transferable license", and "This license is solely intended to allow you to access, use or otherwise interact with" the Site, Interfaces and Features. §4.2 bars using "data mining tools, robots, crawlers, or similar data gathering and extraction tools" to "scrape or otherwise remove data", and bars "Use any manual process to monitor or copy any of the material". §4.2 defines "Data" as information on the Site, any Interface or Features reached "directly or through an API, or any other means, including on-chain, whether in raw, derived, aggregated, or anonymized form", restricts its access by a "Capital Market Client" or "market data distributor", and bars the user to "Sell, resell, sublicense, redistribute, or otherwise commercially exploit the Data to any Capital Market Client or market data distributor, unless otherwise agreed to in writing by us". That resale clause is **conditional on the recipient**; it is not a general redistribution ban. No attribution requirement. | **personal_use**: display-only, no export, no persistence, no AI. The class rests on the §5.1 personal, non-sublicensable licence limited to interacting with the Site, and on the §4.2 scraping and copy bans; not on the recipient-conditional resale clause. | A nonprofit that operated a hosted service would risk being a "market data distributor". Release only client code that runs on the end user's machine (Q7). |
| Option chains (`option_chain_snapshots`) | `OPOS` inputs | per writer | Inherited from the writer: B3/COTAHIST (`personal_use`, opt-in), brapi (`personal_use`), Deribit (XS-8) | The most restrictive input class. Derived aggregates may be exported for personal use with a source footer (§4.7.1). | The B3 market-data policy and the brapi terms must be read before release (XS-7 owner). |
| BCB SGS (rate series) | `OPOS` risk-free rate | none | ODbL-1.0 (`bcb` row, SPEC-0028) | attribution_required, **share-alike** | ODbL share-alike applies to any released database derived from SGS. `OPOS` results are computed on read and never published as a database. |
| Black & Scholes (1973), Merton (1973), Hull | gamma | — | Published formulas, public domain as methods | n/a | — |
| SqueezeMetrics, "Gamma Exposure" white paper (2016, rev. 2017) | aggregation and sign convention | — | "may not be used, published, or redistributed without the prior written consent of Prior Analytics LLC" | **cite only**. Never embed text, figures or the trademarked name. | No product string contains `GEX` (Q2). |
| SpotGamma public explainer | units (per 1 % notional) | — | public web page | cite only | — |
| Option Alpha max-pain article | max-pain definition | — | public web page | cite only. Its calculation steps and its "How to calculate max pain?" FAQ say the strike with the highest value is the max pain point; its headline definition (the strike where the most options expire worthless) and its worked example ("the lowest total intrinsic value") imply the minimum. The **minimum** is used (the payout function of §4.2.8). The page calls max pain a "theory"; the "Not a forecast" caveat is a Sentinel decision. | — |
| Arrow (1964); Breeden & Litzenberger (1978) | ladder distribution | — | papers | n/a | — |
| Isotonic regression, PAVA (Ayer et al. 1955; Barlow et al. 1972) | monotone repair | — | papers | n/a | — |

**Trademarks and naming.** The venue names "Kalshi" and "Polymarket" appear only as plain text, for source attribution ("Source: Polymarket"). There are no logos, brand colours or venue-styled components. The aggregate is labelled "Dealer gamma exposure (assumed positioning)". There is no Bloomberg-style naming or branding anywhere.

### 4.2 Options Positioning Kernels (`sentinel_core::analytics::positioning`)

**Module layout:**

| File | Contents |
|---|---|
| `mod.rs` | re-exports, `MODEL_VERSION` |
| `error.rs` | errors (reuses `analytics::AnalyticsError`) |
| `greeks.rs` | `bsm_gamma` |
| `chain.rs` | `ChainRow`, `resolve_series`, day count, venue defaults |
| `exposure.rs` | per-series and per-strike exposure, totals, walls |
| `flip.rs` | gamma profile and flip |
| `maxpain.rs` | max pain |
| `neighbors.rs` | PCR, concentration, ΔOI |
| `schema.rs` | Arrow schemas of the op parts |

#### 4.2.1 Types

```rust
pub const MODEL_VERSION: &str = "opos-1";
pub use crate::analytics::vol::OptionRight;          // SPEC-0022, reused, never redeclared

pub enum DayCount { Act365F, Business252 }            // §4.2.2
pub enum SignHypothesis { PaperConvention, Inverse, Unknown } // §4.2.4
pub enum IvSource { ProvidedThenSolved, Solved }
pub enum StalePolicy { Exclude, Include }
pub enum MultiplierStatus { Verified, Inferred }
pub enum PriceBasis { Mid, Mark, Settle }             // reported per series
pub enum ExerciseStyle { European, American }         // SPEC-0022 `style` column: "E" | "A"

/// One row of `option_chain_snapshots` (SPEC-0022 §4.2.8) after the host's as-of read.
/// Optional X-2 columns are `None` until that amendment lands.
/// The row's `known_at` stays in the host (§4.6.1 warnings); the kernel never sees it.
pub struct ChainRow {
    pub expiry_ts_ns: i64, pub strike: f64, pub right: OptionRight, pub style: ExerciseStyle,
    pub bid: Option<f64>, pub ask: Option<f64>, pub mark: Option<f64>, pub settle: Option<f64>,
    pub volume: Option<f64>, pub open_interest: Option<f64>, pub provided_iv: Option<f64>,
    pub open_interest_as_of: Option<jiff::civil::Date>,   // X-2
    pub contract_multiplier: Option<f64>,                 // X-2
    pub multiplier_verified: Option<bool>,                // X-2 (multiplier_source ∈ {exchange_spec, instrument_master})
    pub last_trade_ts_ns: Option<i64>,                    // X-2
}
pub struct ResolveContext {
    pub spot: f64, pub rate_cc: f64, pub div_yield_cc: f64,
    pub day_count: DayCount,
    pub t_years: Vec<f64>,                 // one per row, computed by the host per §4.2.2 (core has no calendar I/O)
    pub default_multiplier: Option<(f64, MultiplierStatus)>, // venue default, §4.2.3
    pub iv_source: IvSource, pub provided_iv_convention_matches: bool,
    pub snapshot_ts_ns: i64,
    pub stale_cutoff_ns: i64,              // an instant computed by the host, §4.2.5; a trade before it is stale
}
pub enum ExclusionReason {
    MissingOpenInterest, NonPositiveTime, MultiplierUnknown, MissingPrice,
    IvFailed, StalePremium, NonFinite,
}
pub struct Series {                         // a resolved row
    pub row_index: u32, pub expiry_ts_ns: i64, pub strike: f64, pub right: OptionRight, pub style: ExerciseStyle,
    pub t_years: f64, pub open_interest: Option<f64>, pub multiplier: Option<(f64, MultiplierStatus)>,
    pub sigma: Option<f64>, pub price_basis: Option<PriceBasis>, pub stale: Option<bool>,
    pub gamma_exclusion: Option<ExclusionReason>,        // None = usable for gamma metrics
    pub volume: Option<f64>, pub premium: Option<f64>,
}
pub struct Params {
    pub sign: SignHypothesis,
    pub stale_policy: StalePolicy,
    pub flip_range: f64,   // fraction of spot, 0.05..=0.50, default 0.30
    pub flip_step: f64,    // fraction of spot, 0.0005..=0.01, default 0.0025
}
pub fn bsm_gamma(spot: f64, strike: f64, t: f64, rate_cc: f64, div_cc: f64, sigma: f64) -> Option<f64>;
pub fn resolve_series(rows: &[ChainRow], ctx: &ResolveContext) -> Result<Vec<Series>, AnalyticsError>;
pub fn analyze(series: &[Series], spot: f64, rate_cc: f64, div_cc: f64, params: &Params)
    -> Result<PositioningResult, AnalyticsError>;
```

`PositioningResult` holds:
- `per_strike: Vec<StrikeExposure>`;
- `totals: Totals`;
- `profile: Vec<ProfilePoint>`;
- `flip: FlipResult`;
- `walls: Walls`;
- `max_pain: Vec<MaxPainResult>` (one per expiry);
- `coverage: Vec<CoverageRow>`;
- `neighbors: Neighbors`.

The fields of each are fixed by the part schemas of §4.6.1.

#### 4.2.2 Time, rate and dividends

- **`Act365F`:** `T = (expiry_ts_ns − snapshot_ts_ns) / (365 · 86_400 · 10⁹)`. This matches SPEC-0022 `vol.rs`.
- **`Business252`** (B3 convention per the B3 *Manual de Apreçamento – Opções* v27, `T = DU/252`): `DU = Anbima::business_days(D + 1 day, E + 1 day)`. `D` is the snapshot's civil date in `America/Sao_Paulo` and `E` is the expiry date, so DU counts the business days in `(D, E]`.
  - This is a Sentinel decision: an end-of-day snapshot has no life left on D, and expiry day counts.
  - On expiry day DU = 0, which gives `NonPositiveTime` (inventory §18 edge case "DU = 0").
- **Source-provider table** (`SOURCE_PROVIDERS`, a const table in `chain.rs`, keyed by the chain row's `source_provider`). It is the only place that maps a writer to its conventions. Every writer of `option_chain_snapshots` has a row, and any other id falls to the last row:

  | `source_provider` | Day count | Venue zone (civil dates, D3) | Default multiplier (§4.2.3) | Currency fallback |
  |---|---|---|---|---|
  | `b3_cotahist`, `brapi` | `Business252` | `America/Sao_Paulo` | 1.0, `Inferred` | `BRL` |
  | `deribit` (XS-8) | `Act365F` | `UTC` | 1.0, `Inferred` | null |
  | any other id | `Act365F` | none: the D3 fallback applies (a date-only `D` is known at `D+1 12:00Z`, the end of `D` in UTC−12) | none (`MultiplierUnknown` unless X-2 supplies one) | null |

  No US options writer exists in v1 (SPEC-0022: US options are BYOK and not in v1). When one lands, its id is added to this table with `Act365F`, `America/New_York` and a default multiplier of 100, `Inferred` (Cboe: "Generally, 100 shares"), through an amendment of this Spec. Until then a US id takes the "any other id" row.
- **Day count.** The host computes `t_years` with `sentinel_core::calendar::Anbima` (SPEC-0028 M2) for `Business252`, and with the `Act365F` formula otherwise. The kernel never computes a calendar.
- **Venue zone.** The host uses the table's zone for every civil date of this Spec: `D` for `Business252`, `provenance.observation_date`, the stale cutoff (§4.2.5) and the OI-date checks (§4.6.1). With no zone, `observation_date` is the UTC civil date of `snapshot_ts`, and the date-only bound is the D3 fallback above.
- **Rate:**
  - `rate_cc` comes from op argument `rateCc`, or from a rate series read from `macro_pit`.
  - **Which observation.** The host takes the row with the latest `observation_date ≤ provenance.observation_date`, among rows with `known_at ≤ asOf` and `is_preliminary = false`. SPEC-0028 Amendment A2 marks forward-filled SGS 432 and 4389 rows as preliminary, so they are never used. The row's `known_at` enters `provenance.known_at_ns`.
  - A series quoted as an annual-effective percentage (`rateQuote = "annual_effective_pct"`) converts as `r = ln(1 + x/100)`. `rateQuote = "cc"` uses `x` as a continuous rate.
  - The default for `Business252` underlyings is `bcb.sgs.4389` with `annual_effective_pct`. SPEC-0028 Amendment A2 catalogues 4389 as "CDI annualized base 252, % a.a.", so no live check is needed.
  - An explicit `rateSeriesId` with no qualifying row returns `IpcError::InvalidArgument { field: "rateSeriesId", reason: "no_observation" }`. The default series with no qualifying row gives `r = 0` and the warning `rate_assumed_zero`.
  - When no rate argument is given and there is no default (`Act365F`), `r = 0` with the warning `rate_assumed_zero`.
  - DI1 curve interpolation is out of scope (§3).
- **Dividend yield:** `div_yield_cc` comes from op argument `divYieldCc`. When absent, `q = 0` with the warning `dividend_yield_assumed_zero`.

#### 4.2.3 Contract multiplier

The multiplier is the number of underlying units per contract. Its precedence:

1. `ChainRow.contract_multiplier` (X-2), with `Verified` status when `multiplier_verified == Some(true)`.
2. The venue default from the `SOURCE_PROVIDERS` table (§4.2.2), always **`Inferred`**:
   - `b3_cotahist`/`brapi`: **1.0**. The B3 options product page (Appendix A) states contract size as "Quantidade de Ativos-objeto da opção" and quotes the premium per unit or lot by the quotation factor. Sentinel assumes that B3 open interest counts options, each on one underlying unit. This must be verified (Q4).
   - `deribit`: **1.0** (one coin per contract; verify in XS-8).
   - A future US options writer: **100**, added to the table by amendment (§4.2.2).
3. Otherwise `None`, which gives `MultiplierUnknown`.

The `levels` and `meta` parts always carry the multiplier and its `verified`/`inferred` status (D5).

#### 4.2.4 Gamma and exposure (formulas)

**BSM gamma** (Black & Scholes 1973; Merton 1973), identical for calls and puts:

$$d_1=\frac{\ln(S/K)+(r-q+\tfrac12\sigma^2)T}{\sigma\sqrt T},\qquad \Gamma=\frac{e^{-qT}\,\varphi(d_1)}{S\,\sigma\sqrt T}.$$

`bsm_gamma` returns `None` when any input is non-finite, or when `S ≤ 0`, `K ≤ 0`, `T ≤ 0` or `σ ≤ 0`.

**Implied volatility per series** (`resolve_series`):
- **Provided IV.** `ProvidedThenSolved` uses `provided_iv` only when `provided_iv_convention_matches` is true. The host sets that flag only for `deribit`. Sentinel assumes Deribit IV is ACT/365 like `Act365F`; no Appendix A source confirms it, so it must be verified in XS-8, like the Deribit multiplier. The value must also be finite and in `[1e-4, 10]`.
- **Solved IV.** Otherwise the series is solved with `analytics::vol::implied_vol(price, F, K, T, DF, right)` (SPEC-0022). The inputs are `F = S·e^{(r−q)T}` and `DF = e^{−rT}`, so Black-76 on `F` equals BSM with continuous yield `q`.
- **Price used.** The order is:
  1. `Mid = (bid+ask)/2` when `0 < bid ≤ ask` and `(ask−bid)/mid ≤ 0.5` (the SPEC-0022 rule);
  2. else `mark`;
  3. else `settle`.
  
  If there is none, the series gets `MissingPrice`. If the solver returns `None`, the series gets `IvFailed`.
- **American exercise.** Series with `style == American` are inverted as European. The host raises the `meta` warning `american_as_european=<n>` (§4.6.1), where `n` counts the selected series with `style == American`. This is exact for calls without dividends and approximate for puts.

**Sign hypothesis.** A sign is always chosen by the user and never inferred. Each series gets a sign $s_i$:

| `SignHypothesis` | $s_i$ call | $s_i$ put | Net defined |
|---|---|---|---|
| `PaperConvention` *(default, Q2)*: the four assumptions of SqueezeMetrics, "Gamma Exposure" (March 2016, revised December 2017), confirmed in the PDF text and paraphrased here: (1) every option trade has a delta-hedging market-maker on one side; (2) investors sell calls and market-makers buy them; (3) investors buy puts and market-makers sell them; (4) market-makers hedge exactly to the option delta. The paper's per-contract forms are `Γ · OI · 100` for calls and `Γ · OI · (−100)` for puts. | +1 | −1 | yes |
| `Inverse` | −1 | +1 | yes |
| `Unknown` | — | — | **no**: only gross metrics; `net_*`, profile and flip are null |

**Per series $i$**, with $M_i$ the multiplier and $OI_i$ the open interest in contracts, evaluated at spot $S_0$:
- share exposure per 1-unit move: $E^{sh}_i = s_i\,\Gamma_i\,OI_i\,M_i$ (underlying units per one currency unit of spot move; the white paper's "Γ·OI·100" form);
- notional exposure per 1 % move: $E^{1\%}_i = s_i\,\Gamma_i\,OI_i\,M_i\,S_0^2\cdot 0.01$ (currency per 1 % move; the SpotGamma practitioner form).

The two units are **never interchangeable** and never mixed in one column. Every column name carries its unit (`_shares_per_point`, `_ccy_per_1pct`).

**Aggregates:**
- per strike: `call`, `put`, `net = Σ signed` and `gross = Σ |·|`;
- totals: net and gross in both units, plus the regime at spot: `positive` when net > 0, `negative` when net < 0, `zero` when net = 0, `undefined` under `Unknown`.

The white paper states that a positive figure implies hedging that dampens volatility (buying into lows, selling into highs) and a negative figure implies hedging that magnifies it. Under the paper convention the UI therefore describes a positive net as "assumed to dampen moves" and a negative net as "assumed to amplify moves". That text is attached to the hypothesis, never stated as fact. No sentence of the paper is reproduced (§4.1).

**Exclusions.** Only series with `gamma_exclusion == None` and `OI > 0` contribute. `OI = 0` contributes zero and counts as used.

#### 4.2.5 Edge cases (binding)

- **A missing value never becomes zero.** A series with missing OI is `MissingOpenInterest`: it is excluded from gamma metrics and from max pain, and its count is reported.
- **No valid series.** If no series is usable, every `totals` value is `null` (never 0), `profile` has 0 rows, and every gamma `levels` row has `value = null` with reason `no_usable_series`.
- **Stale premium.** A premium is stale when `last_trade_ts_ns` is present and `last_trade_ts_ns < stale_cutoff_ns`. The host computes the cutoff instant:
  - `Business252`: the start of `Anbima::add_business_days(D, −5)` in the venue zone (`D` as in §4.2.2);
  - `Act365F`: `snapshot_ts_ns − 7 · 86_400 · 10⁹`.
  
  `StalePolicy::Exclude` (the op default) marks the series `StalePremium`. `Include` keeps it, counts it in the `stale_included` coverage row and raises the warning `stale_included=<n>`. When `last_trade_ts_ns` is absent, the series is included, `stale = None` is recorded, and the warning `staleness_unknown=<n>` is raised.
- **Display filters do not change totals.** The strike-range display filter changes only rendering. Totals always cover every series of the selected expiries. Expiry selection (`expiries` argument) is an analysis choice, and it is part of `result_id`.
- **Coverage ledger.** Coverage is reported by reason (series count and OI sum). The used OI share is `used_oi / total_oi`. Providers list only recently quoted series (brapi: series quoted within 10 days), so the widget always shows "partial chain" when the source is brapi.
- **OI date and D3 check: host only.** These checks need each row's `known_at` and a time zone, so they run in the host op (M2), never in the kernel. The kernel has no `known_at` input. The host reads `known_at` beside each `ChainRow` and applies the rules below to the selected rows that have OI. The emitted tokens are listed in the §4.6.1 warnings table.
  - `oi_as_of` is the earliest `open_interest_as_of` among those rows (the most lagged), or null when every one is absent.
  - `oi_lag_days = D − oi_as_of`, counted in business days (`Anbima`) for `Business252` and in calendar days otherwise. The warning `oi_lagged` is raised when the lag is > 1 business day (`Business252`) or > 3 calendar days (`Act365F`, so a normal weekend is not flagged; a Sentinel decision).
  - A row with OI and no `open_interest_as_of` counts toward `oi_date_unknown=<n>`.
  - **D3 check.** A row is suspect when `known_at < bound(open_interest_as_of)`. The bound is the SPEC-0028 §4.4.7 `date_known_at` rule: the start of `open_interest_as_of + 1 day` in the venue zone of §4.2.2 (start of day, `.later()` on a gap), or the D3 fallback `D+1 12:00Z` when the table gives no zone. The host computes it with `jiff`, since the desktop never links `sentinel-providers` (S1). Suspect rows count toward `known_at_suspect=<n>`. A host test pins the bound to SPEC-0028's vectors `(2024-03-28, America/Sao_Paulo)` → `2024-03-29T03:00:00Z` and `(2018-02-10, America/Sao_Paulo)` → `2018-02-11T02:00:00Z`, and to the fallback `(2024-03-28, no zone)` → `2024-03-29T12:00:00Z`. The op never corrects the row; correcting it is the writer's duty.

#### 4.2.6 Gamma profile and flip (Sentinel definition; there is no official one)

- **Grid:** $S_j = S_0\,(1 - R + j\,h)$ for $j = 0..=\lfloor 2R/h \rfloor$, with `R = flip_range` and `h = flip_step`. The defaults give 241 points over ±30 %.
- **Profile:** $\text{Net}(S) = \sum_i s_i\,\Gamma_i(S)\,OI_i\,M_i\,S^2\cdot0.01$. It is re-evaluated at each $S$ with $\sigma_i$, $T_i$, $r$ and $q$ held fixed (sticky strike).
  - Because $S^2\cdot0.01 > 0$ is common to every term, the root is the same in either unit.
  - Under `Inverse` the level is identical and the regime flips.
- **Roots:**
  1. Every grid point where `Net = 0` exactly is a root.
  2. Every adjacent pair whose `Net` values have opposite signs holds a root, refined by bisection until the bracket is ≤ `1e-6·S₀` or 100 iterations have run.
- **Choice:** `flip` is the root nearest $S_0$, with ties going to the lower level. `flip_roots` reports every root.
- **No root:** `flip = null` with reason `no_crossing_in_range`. Under `Unknown` the reason is `sign_unknown`.
- **Arguments:** `analyze` validates `params` before any work. A non-finite value gives `AnalyticsError::InvalidParameter { name: "flip_range" | "flip_step", reason: "non_finite" }`. A finite value outside its range (`flip_range ∈ [0.05, 0.50]`, `flip_step ∈ [0.0005, 0.01]`, bounds inclusive) gives the same variant with `reason: "out_of_range"`. `flip_range` is checked first. The kernel has no `InvalidArgument` variant; that name exists only on the IPC side.
- **Host mapping (§4.6.1).** The host divides `flipRangePct`/`flipStepPct` by 100 and calls `analyze`. It maps `AnalyticsError::InvalidParameter { name, reason }` to `IpcError::InvalidArgument { field, reason }` (SPEC-0006 payload `{ field: String, reason: String }`). SPEC-0006 declares `IpcError` with `#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]`, so the wire shape is `{ "kind": "invalid_argument", "detail": { "field": …, "reason": … } }`. `reason` is copied unchanged, and `field` is the camelCase argument name from the closed table `flip_range → "flipRangePct"`, `flip_step → "flipStepPct"`. Any other `name` keeps its kernel spelling.

#### 4.2.7 Walls and OI peaks (Sentinel definition)

- **Call wall:** the strike that maximizes the unsigned call notional $\sum_{i\in\text{calls},K_i=K}\Gamma_i\,OI_i\,M_i\,S_0^2\cdot0.01$. The **put wall** is the same over puts.
- **Ties:** the strike nearest $S_0$ wins, then the lower strike.
- **Inputs:** only gamma-usable series count.
- **OI peaks:** `max_oi_call_strike` and `max_oi_put_strike` are reported separately, are never called "walls", and use every series with OI.

#### 4.2.8 Max pain (per expiry, never aggregated)

$$P^*=\arg\min_{P\in\mathcal K_e}\Big[\sum_{\text{calls}} OI_i M_i\max(0,P-K_i)+\sum_{\text{puts}} OI_j M_j\max(0,K_j-P)\Big]$$

- $\mathcal K_e$ is the set of distinct listed strikes of expiry $e$. The function is convex and piecewise linear, so its minimum lies on a strike.
- **Ties:** the strike nearest $S_0$ wins, then the lower strike.
- **One-sided OI:** if fewer than one call and one put have OI > 0, the result is `null` with reason `one_sided_oi`.
- **Inputs:** only OI and strike are needed, not IV, so max pain uses every series with OI, including gamma-excluded ones.
- **Output:** the full payout curve is returned (part `maxpain`).
- **Caveat:** the fixed statement "Assumes today's open interest is held to expiry. Not a forecast." is always shown.

#### 4.2.9 Neighbouring metrics

- **PCR by OI:** `Σput OI / Σcall OI`, `null` when call OI is 0.
- **PCR by volume:** the same with volume.
- **PCR by premium:** `Σput vol·premium·M / Σcall vol·premium·M`.
- **Concentration:** the share of total OI held by the 5 strikes with the largest combined OI.
- **ΔOI by strike:** the difference to the previous snapshot (the latest with `snapshot_ts < current` and `known_at ≤ asOf`). It is `null` when there is no previous snapshot, and never 0 in that case.

### 4.3 Prediction-Market Model and Kernels (`sentinel_core::analytics::prediction`)

**Module layout:**

| File | Contents |
|---|---|
| `mod.rs` | re-exports |
| `error.rs` | `PredError` |
| `model.rs` | records |
| `price.rs` | `Micros`, display probability |
| `classify.rs` | event structure |
| `board.rs` | rows, flags, ranking |
| `ladder.rs` | implied distribution |
| `text.rs` | the closed std-only fold table and word tokenizer (§4.3.7), shared by `decision.rs` and the providers local search |
| `decision.rs` | central-bank buckets |
| `compare.rs` | linked pairs |
| `port.rs` | `PredictionSource`, §4.4 |
| `schema.rs` | Arrow schemas |

#### 4.3.1 Model

```rust
pub enum Venue { Kalshi, Polymarket }                       // ProviderId "kalshi" | "polymarket"
/// Exact fixed-point probability/price in millionths of one dollar of payout (0..=1_000_000).
/// Kalshi `*_dollars` strings (≤ 6 decimals) parse exactly; Polymarket JSON numbers round half-even to 1e-6.
pub struct Micros(pub i64);
pub enum Qty { Contracts { centi: i64 } /* Kalshi *_fp, 0.01 granularity */, Usd { micros: i64, unit_verified: bool } }
pub enum MarketState { Upcoming, Open, Paused, Closed, Determined, Disputed, Amended, Finalized, Unknown(String) }
pub enum StrikeKind { Greater, GreaterOrEqual, Less, LessOrEqual, Between, Functional, Custom, Structured, Unknown(String) }
pub struct Strike { pub kind: StrikeKind, pub floor: Option<f64>, pub cap: Option<f64> }
pub enum BookSymbolSource { KalshiTicker, ClobTokenIdV1, PositionIdV2, Missing } // Polymarket: chosen by `version`, §4.5.3
pub struct Quote {
    pub bid: Option<Micros>, pub ask: Option<Micros>, pub last: Option<Micros>,
    pub prev_day_last: Option<Micros>,            // Kalshi previous_price_dollars
    pub one_day_change: Option<f64>,              // Polymarket oneDayPriceChange (scale: §4.3.3)
    pub traded: Option<bool>,                     // false when total volume == 0
    pub bid_size: Option<Qty>, pub ask_size: Option<Qty>,
}
pub struct Market {
    pub venue: Venue, pub market_key: String,      // Kalshi market ticker | Polymarket market id
    pub book_symbol: Option<String>, pub book_symbol_source: BookSymbolSource, // YES-side symbol for SPEC-0007 topics
    pub label: String,                             // Kalshi yes_sub_title | Polymarket groupItemTitle, else question
    pub quote: Quote, pub state: MarketState, pub strike: Option<Strike>,
    pub volume: Option<Qty>, pub volume_24h: Option<Qty>, pub open_interest: Option<Qty>, pub liquidity: Option<Qty>,
    pub close_time_ns: Option<i64>, pub rules_primary: Option<String>, pub rules_secondary: Option<String>,
    pub restricted: Option<bool>, pub flags: Vec<Flag>,
    pub condition_id: Option<String>,              // Polymarket Market `conditionId` (alias, D1); always None for Kalshi
}
pub enum ExclusivitySignal { KalshiMecnet, PolymarketNegRisk, None }
pub struct Event {
    pub venue: Venue, pub event_key: String, pub series_key: Option<String>,
    pub title: String, pub subtitle: Option<String>, pub category: Option<String>,
    pub exclusivity: ExclusivitySignal, pub markets: Vec<Market>,
    pub settlement_sources: Vec<(String, String)>, // (name, url) | Polymarket resolutionSource as ("", url-or-text)
    pub strike_date_ns: Option<i64>, pub end_date_ns: Option<i64>, pub last_updated_ns: Option<i64>,
    pub slug: Option<String>,                      // Polymarket Event `slug` (alias, D1); always None for Kalshi
}
pub struct VenueStatus { pub venue: Venue, pub state: VenueState, pub detail: String }
pub enum VenueState { Ok, OptInRequired, Unavailable, Error }
pub struct BoardSnapshot { pub venues: Vec<VenueStatus>, pub events: Vec<Event>, pub captured_at_ns: i64, pub fetch_id: String }
```

The `Flag` enum is closed. Its wire name (in every `flags` column) is the snake_case string in brackets:
- `WideSpread` [`wide_spread`] (last used because the spread is > 0.10);
- `NoTrades` [`no_trades`];
- `UndefinedPrice` [`undefined_price`];
- `PlaceholderLast` [`placeholder_last`] (Polymarket's never-traded `0.5`);
- `Restricted` [`restricted`];
- `Paused` [`paused`];
- `Amended` [`amended`];
- `Disputed` [`disputed`];
- `NoBookSymbol` [`no_book_symbol`] (Polymarket `version` missing or unsupported, the selected id missing or not decimal; the live strip is disabled for that outcome);
- `MalformedOutcomes` [`malformed_outcomes`];
- `UnsupportedOutcomes` [`unsupported_outcomes`] (decoded `outcomes` is not exactly one `Yes` and one `No`);
- `QuoteSideUnverified` [`quote_side_unverified`] (`Yes` is not at index 0, so Gamma's market-level quote fields are not used, §4.5.3);
- `ChangeScaleUnverified` [`change_scale_unverified`];
- `UnparsedTime` [`unparsed_time`];
- `DistributionAdjusted` [`distribution_adjusted`];
- `DateProxy` [`date_proxy`];
- `SumOff` [`sum_off`] (§4.3.3).

A `flags` column holds the wire names of the flags present, sorted ascending and joined by `,` (empty string when none).

#### 4.3.2 Displayed probability (`price.rs`)

```rust
pub const DISPLAY_SPREAD_MAX: Micros = Micros(100_000);   // $0.10
pub enum PriceBasis { Mid, Last, Undefined }
pub struct Displayed { pub p: Option<f64>, pub basis: PriceBasis, pub spread: Option<f64> }
pub fn displayed_probability(q: &Quote) -> Displayed;
```

Polymarket's documented rule is: "the midpoint of the bid-ask spread. If the spread is wider than $0.10, the last traded price is shown instead." It is applied to **both** venues; using it for Kalshi is a Sentinel decision, made for cross-venue consistency.

- **Side normalization first.** A bid `== 0` is treated as no bid. An ask `== 1_000_000` is treated as no ask. A `last` is absent when `traded == Some(false)`, which covers Kalshi `0` and Polymarket's placeholder `0.5` (flag `PlaceholderLast`).
- **Mid.** When both sides are present and `ask − bid ≤ 100_000` micros, the result is `Mid` with `p = (bid+ask)/2`. The comparison is in integer micros, so the 0.10 boundary is exact.
- **Last.** Otherwise, when `last` is present, the result is `Last`, with `WideSpread` raised when both sides exist.
- **Undefined.** Otherwise the result is `Undefined` with `p = None`. It is never 0.5 (inventory §21: "não inventar 50%").
- **Spread.** `spread = ask − bid` whenever both sides are present.

**Change over 24 h.**
- Kalshi: `Δ = last − prev_day_last` when both are present and `traded == Some(true)`.
- Polymarket: `oneDayPriceChange` is used when `|x| ≤ 1`. Otherwise `ChangeScaleUnverified` is raised and the raw value is shown.

#### 4.3.3 Event structure (`classify.rs`)

`classify(event) -> EventStructure { MutuallyExclusive { exactly_one: bool }, CumulativeLadder { direction: Above | Below }, Independent }`. The rules apply in order:

1. Kalshi `collateral_return_type == "MECNET"` (equivalently `mutually_exclusive == true`) gives `MutuallyExclusive { exactly_one: false }`. Kalshi documents "at most one market can resolve to Yes".
2. Polymarket `negRisk == true` gives `MutuallyExclusive { exactly_one: true }`. Polymarket documents "Exactly one market in the group resolves Yes".
3. When there are ≥ 2 Kalshi markets, all with `strike_type ∈ {greater, greater_or_equal}` and a finite `floor_strike`, the result is `CumulativeLadder { Above }`. When all have `strike_type ∈ {less, less_or_equal}` and a finite `cap_strike`, it is `CumulativeLadder { Below }`.
4. Otherwise the result is `Independent`.

`between`, `functional`, `custom` and `structured` never enter a ladder.

**Exclusive sum.** For a `MutuallyExclusive` event, `raw_sum = Σ p` over defined outcomes is always shown. Normalization `π = p / Σp` happens only in the derived panels (ladder, decision). The board flags a raw sum outside `[0.97, 1.03]` with `sum_off` (Sentinel tolerance). With `exactly_one == false`, a sum below 1 is not flagged.

#### 4.3.4 Board rows and ranking (`board.rs`)

- **Rows.** There is one row per event in state `Open` or `Paused`. `Closed`, `Determined`, `Disputed`, `Amended` and `Finalized` events leave the open board.
- **Leading outcome** (the highlighted one):
  - for `MutuallyExclusive` and `Independent`, the outcome with the largest defined `p`. Ties go to the larger `volume_24h` (compared within the venue only), then to the lexically smaller `market_key`;
  - for a ladder, the bucket that holds the median (§4.3.5). A ladder has no single leading market, so the `events` row holds:
    - `leading_label`: the median bucket as text, `"<lower>–<upper>"` for an interior bucket, `"≤ <k₁>"` for the lowest and `"> <kₙ>"` for the highest; numbers use Rust's shortest round-trip `f64` `Display`;
    - `leading_p`: that bucket's `prob` (from the fitted survival values);
    - `leading_basis`: `last` when any ladder point has basis `Last`, else `mid`;
    - `delta_24h`, `spread` and `volume_24h`: null.
    
    When `ladder` returns an error (for example `InsufficientData`), the event falls back to the `Independent` rule for these columns.
- **Units.** Volumes and OI stay in their native unit: Kalshi `Contracts`, Polymarket `Usd { unit_verified: false }` until the unit is confirmed. They are **never summed or compared across venues**.
- **Ranking within a venue:** `volume_24h` descending, then `close_time` ascending, then `event_key`.
- **The "All venues" view** merges by within-venue percentile rank: `rank_pct = (n − rank)/n`, ties broken by venue order (`Polymarket`, `Kalshi`) and then `event_key`. It never ranks by raw volume.
- **Market state mapping** (a Sentinel decision; Kalshi documents filter values but no mapping to response values):
  - Kalshi: `active` → Open, `initialized` → Upcoming, `inactive` → Paused, `closed` → Closed, `determined` → Determined, `disputed` → Disputed, `amended` → Amended, `finalized` → Finalized, anything else → `Unknown(raw)`.
  - Polymarket (market level): `closed == true` or `archived == true` → Closed; `active == true && acceptingOrders != false && enableOrderBook != false` → Open; `active == true && acceptingOrders == false` → Paused; `active == false` or absent → `Unknown("inactive")`. A non-empty `umaResolutionStatus` keeps the raw text in `detail`.
  - **This mapping is the only active/archived filter for Polymarket.** The keyset request sends no `active` or `archived` parameter (they are not documented for `/events/keyset`, §4.5.3), so the client drops on receipt every event whose event-level `closed == true`, `archived == true` or `active == false` (each when present), and every market that does not map to Open or Paused.
- **Event state.** An event is on the open board when at least one of its markets maps to `Open` or `Paused`. Its state is `Open` if any market is `Open`, otherwise `Paused`.

#### 4.3.5 Ladder distribution (`ladder.rs`)

```rust
pub struct LadderPoint { pub strike: f64, pub p: f64 }        // displayed probability of the YES contract
pub struct Bucket { pub lower: Option<f64>, pub upper: Option<f64>, pub prob: f64 } // (lower, upper]
pub struct Ladder {
    pub survival_raw: Vec<f64>, pub survival_fit: Vec<f64>, pub buckets: Vec<Bucket>,
    pub adjusted: bool, pub max_violation: f64,
    pub median: Summary, pub mean: Option<f64>, pub mode_bucket: Option<usize>, pub tail_mass: (f64, f64),
}
pub enum Summary { Value(f64), Below(f64), Above(f64) }
pub fn ladder(points: &[LadderPoint], dir: LadderDirection) -> Result<Ladder, PredError>;
```

The method follows Arrow (1964) and Breeden & Litzenberger (1978): adjacent digital prices give bucket probabilities.

- **Survival values.** `Above` uses $S(k)=p$. `Below` uses $S(k)=1-p$, since the price is $P(X<k)$. Points are sorted by strike, and values are clamped to `[0, 1]`. Fewer than 2 points with defined `p` gives `InsufficientData`. A duplicate strike gives `PredError::DuplicateStrike`. The `>` versus `≥` distinction is a boundary label only.
- **Monotone repair.** $S$ must be non-increasing. It is fit by **isotonic regression** (pool-adjacent-violators, equal weights). `adjusted = max|S_raw − S_fit| > 1e-9`, which raises the `DistributionAdjusted` badge "distribution adjusted".
- **Buckets:** $P(X\le k_1)=1-S(k_1)$, $P(k_i<X\le k_{i+1})=S(k_i)-S(k_{i+1})$ and $P(X>k_n)=S(k_n)$.
- **Median.** If $S(k_1)<0.5$, the result is `Below(k₁)`. If $S(k_n)>0.5$, it is `Above(k_n)`. Otherwise it is interpolated linearly in $k$ between the adjacent strikes where $S$ crosses 0.5; a flat 0.5 segment gives its midpoint.
- **Mean.** The mean is reported only when **each** tail mass is ≤ 0.10, otherwise it is `None` with reason `tails_too_heavy`. Interior buckets sit at their midpoint. Tails sit half a step outside: $k_1-(k_2-k_1)/2$ and $k_n+(k_n-k_{n-1})/2$. This tail convention is a Sentinel decision, labelled in the UI.
- **Mode.** The bucket with the largest probability, ties going to the lower bucket.

#### 4.3.6 Central-bank decision odds (`decision.rs`) and cross-venue comparison (`compare.rs`)

```rust
pub enum Direction { Cut, Hold, Hike }
pub enum DecisionBucket { Mapped { dir: Direction, bps: u32, open_ended: bool }, Unmapped(String) }
pub fn parse_bucket(label: &str) -> DecisionBucket;
pub struct DecisionOdds { pub rows: Vec<(DecisionBucket, Option<f64> /*p*/, Option<f64> /*π*/)>,
                          pub expected_change_bps: Option<f64>, pub unmapped_mass: f64, pub incomplete: bool,
                          pub open_bucket_bound: bool }
pub fn decision_odds(outcomes: &[(String, Displayed)]) -> DecisionOdds;
pub enum Polarity { Same, Inverse }
pub struct PairComparison { pub delta_p: Option<f64>, pub quote_gap: Option<f64>, pub overlap: Option<bool>,
                            pub rules_differ: bool }
pub fn compare(a: &Market, b: &Market, polarity: Polarity) -> PairComparison;
```

**Bucket grammar.** `parse_bucket` is a hand-written matcher over the token stream of §4.3.7 (`text::tokens(text::fold(label))`). It uses no regex crate. Every phrase below is matched as a sequence of **whole tokens**, so `hold` never matches inside `threshold`, `cut` never matches inside `execute`, and `pause` never matches inside `paused` (which is not listed).
- **Direction phrases** (each a token sequence):
  - `Cut`: `cut`, `cuts`, `lower`, `decrease`, `reduce`, `reduction`, `corte`, `reducao`;
  - `Hike`: `hike`, `hikes`, `raise`, `increase`, `alta`, `aumento`;
  - `Hold`: `hold`, `unchanged`, `no change`, `maintain`, `pause`, `keep`, `manutencao`, `sem alteracao`.
  
  The direction is the set of distinct directions found. Zero directions or two or more directions make the label `Unmapped`.
- **Size.** A size is a `Num` token, optionally followed by one `Sym('+')` token, followed by a unit token sequence:
  - `bp`, `bps`, `basis point`, `basis points` → the value in basis points;
  - `Sym('%')`, `pp`, `p p` (the tokens of `p.p.`) → the value × 100.
  
  Whitespace is allowed between the three parts, because whitespace only separates tokens: `50+ bps`, `50 + bps` and `50+bps` all give the same tokens. In `50bps+` the `+` follows the unit, so it is not part of the size and does not set `open_ended`. A `Num` that is not followed (through the optional `+`) by a unit is ignored, so dates and meeting numbers do not count as sizes. More than one size in a label makes it `Unmapped`. A size must convert to a whole number of basis points (`25`, `0.25 %` → 25); otherwise the label is `Unmapped`.
- **Open-ended.** `open_ended = true` when the size carries the `Sym('+')` between number and unit, or when the label contains any of the token sequences `or more`, `or above`, `at least`, `more than`, `ou mais`, or the symbol tokens `Sym('>=')` or `Sym('>')`.
- **Mapped labels:** exactly one direction and
  - `Cut` or `Hike` with exactly one size, which gives `Mapped { dir, bps, open_ended }`;
  - `Hold` with no size, or with a size of 0, which gives `Mapped { Hold, 0, false }`.
- **Unmapped labels** (`Unmapped(original_label)`; these rules are checked first, and any match wins over the mapped rules):
  - `Hold` with a non-zero size;
  - `Cut` or `Hike` with no size;
  - zero directions, or two or more directions in one label;
  - more than one size, or a size that is not a whole number of basis points;
  - an upper-bounded size, which v1 does not support: the label contains `Sym('<=')`, `Sym('<')`, or the token sequences `at most`, `less than`, `up to`, `no more than`, `ate`.
  
  Unmapped outcomes are always listed, never dropped.
- **Grammar vectors** (in `prediction_vectors.json`, asserted in Rust): `"Hold"` → Hold 0; `"No change"` → Hold 0; `"Cut 25 bp"` → Cut 25; `"25bps cut"` → Cut 25; `"50+ bps decrease"` → Cut 50 open-ended; `"Hike ≥ 50bps"` → Hike 50 open-ended; `"Corte de 0,50 p.p."` → Cut 50 (decimal comma, §4.3.7); `"Redução de 0.50 p.p."` → Cut 50; `"Cut 25bps+"` → Cut 25, not open-ended; `"Cut 12.5 bps"` → Unmapped; `"Manutenção"` → Hold 0; `"Threshold"` → Unmapped; `"Cut"` → Unmapped; `"Hold 25bps"` → Unmapped; `"Cut or hike 25bps"` → Unmapped; `"Cut 25 bps or 50 bps"` → Unmapped; `"Cut up to 25 bps"` → Unmapped.

**Odds.**
- Normalization runs over every outcome with a defined `p`, unmapped ones included: `π = p/Σp`.
- **Expected change.** $E[\Delta]=\sum_{mapped}\pi_d\,\Delta_d$, with Cut negative, Hold 0 and Hike positive. It is computed only when `unmapped_mass ≤ 0.05`, otherwise it is `None`.
- **Open-ended buckets** use their lower bound and set `open_bucket_bound`. The UI then labels E[Δ] "at least this magnitude".
- **Undefined `p`.** Any outcome with undefined `p` sets `incomplete`.
- **No cross-venue blend in v1.** The venues are shown side by side, with a per-bucket venue difference. Blending would need a methodology that no public source documents for these instruments (Q6).

**Meeting date.** The meeting date comes from the official calendar (SPEC-0031) when that dataset exists. Otherwise it is Kalshi `strike_date` or Polymarket `endDate`, flagged `DateProxy`, because a market close is not the decision time.

**Cross-venue comparison.** Pairs exist only for links the user created (`pred.links` in C4 `userState`, at most 50). Each link side stores `{ venue, eventKey, marketKey }`, and the link stores its `polarity`. The `eventKey` lets the host fetch the market through `PredictionSource::event` (§4.6.2), so the port needs no by-market lookup.
- **Kalshi link sides (Amendment A1).** A link with a Kalshi side holds Kalshi keys, so it is never written to `pred.links` or to any other C4 namespace. The widget holds it in memory for the session only, and it is gone after a restart. Only links whose two sides are Polymarket persist in `pred.links`, at most 50.
- With `Inverse` polarity, venue B's quote is transformed: $b' = 1-a_B$, $a' = 1-b_B$, $p' = 1-p_B$.
- `delta_p = p_A − p'_B`.
- `quote_gap = max(bid_A, bid'_B) − min(ask_A, ask'_B)`. `overlap = quote_gap ≤ 0`.
- `rules_differ` is always true unless both rule texts are byte-identical. It is shown as a fixed caveat: "Different venues, fees, rules and resolution sources. This is not an arbitrage signal."
- **Kalshi pairs.** A pair with a Kalshi side needs the Kalshi grant; without it the pair gets status `opt_in_required` and no Kalshi request is made. The grant does **not** lift Developer Agreement §3.5, which bars access "for any other benchmarking or competitive purposes" for members too. A Kalshi-versus-Polymarket comparison is close to that use, so enabling Kalshi pairs is part of owner decision Q1 and needs legal review (Q1).

#### 4.3.7 Text folding and tokens (`text.rs`, std only)

There is no Unicode normalization crate in core (P3), so folding uses a **closed table**, asserted entry by entry in tests. Any non-ASCII character that is not in the table becomes a separator; nothing else is normalized.

```rust
pub fn fold(s: &str) -> String;
pub enum TokenKind { Word, Num, Sym }
pub struct Token { pub kind: TokenKind, pub text: String }
impl Token { pub fn num_micros(&self) -> Option<i64>; } // Num only: value × 10⁶, exact; None for any other kind
pub fn tokens(folded: &str) -> Vec<Token>;
```

**`fold`**, applied per `char`:
1. Lowercase with `char::to_lowercase` (std).
2. Map through the table:

   | Input (after step 1) | Output |
   |---|---|
   | `à á â ã ä å` | `a` |
   | `ç` | `c` |
   | `è é ê ë` | `e` |
   | `ì í î ï` | `i` |
   | `ñ` | `n` |
   | `ò ó ô õ ö` | `o` |
   | `ù ú û ü` | `u` |
   | `ý ÿ` | `y` |
   | `≥` (U+2265) | `>=` |
   | `≤` (U+2264) | `<=` |
   | `＋` (U+FF0B) | `+` |
   | `％` (U+FF05) | `%` |
   | `０`–`９` (U+FF10–U+FF19) | `0`–`9` |
   | `−` (U+2212), `–` (U+2013) | `-` |
   | any char with `char::is_whitespace` | ` ` |
   | any other ASCII char | unchanged |
   | any other char | ` ` (a separator) |

**`tokens`**, scanning the folded string left to right:
- `Word`: a maximal run of `a`–`z`.
- `Num`: a maximal run of `0`–`9`, optionally followed by exactly one `.` or `,` and then one or more digits. Both `.` and `,` are decimal separators; this is a Sentinel decision, because bucket labels in Portuguese use the decimal comma and never need a thousands separator. `num_micros` is exact. A literal with more than 6 fraction digits yields `None`, so it cannot be a size.
- `Sym`: `>=` and `<=` (greedy, two chars), else one of `+ % > < -`.
- Every other char separates tokens and is dropped.

**Fold and token vectors** (in `prediction_vectors.json`): `fold("Redução") == "reducao"`; `fold("MANUTENÇÃO") == "manutencao"`; `fold("≥50") == ">=50"`; `fold("５０％") == "50%"`; `fold("Straße") == "stra e"` (`ß` is not in the table); `tokens("50+bps")` = `[Num "50", Sym "+", Word "bps"]`; `tokens("0,50 p.p.")` = `[Num "0,50", Word "p", Word "p"]` with `num_micros = 500_000`; `tokens("threshold")` = `[Word "threshold"]`.

The providers local search (§4.5.4) uses the same `fold` and `tokens`. Bucket parsing and search run only in Rust, so there is no TS port of this module.

### 4.4 Port (`sentinel_core::analytics::prediction::port`)

```rust
pub type PortFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, PortError>> + Send + 'a>>;
pub enum Theme { FedUsRates, UsInflation, UsActivity, Brazil, UsPolitics, Geopolitics, Crypto, Featured }
pub struct BoardQuery { pub venues: Vec<Venue>, pub theme: Option<Theme>, pub query: Option<String> /* ≤ 128 chars */,
                        pub max_events: u32 /* 1..=500 */ }
pub struct EventQuery { pub venue: Venue, pub event_key: String }
pub enum Window { Day1, Week1, Month1, All }
pub struct HistoryQuery { pub venue: Venue, pub series_key: Option<String>, pub market_key: String,
                          pub book_symbol: Option<String>, pub window: Window,
                          pub end_ns: i64 /* the op's asOf; the window is [end − len, end] with len 1 d, 7 d, 30 d, or 365 d for All */ }
pub enum HistoryBasis { Trade, QuoteMid, VenuePrice }
pub struct HistoryPoint { pub ts_ns: i64, pub known_at_ns: i64, pub p: f64, pub basis: HistoryBasis } // §4.6.3
pub struct PriceHistory { pub points: Vec<HistoryPoint>, pub granularity_secs: u32, pub captured_at_ns: i64 }
/// D3 bound for one history point (pure; §4.6.3). `period_end_ns` is Kalshi `end_period_ts`,
/// or Polymarket `t + granularity_secs` (the conservative reading of the undocumented `t`).
pub fn history_known_at(period_end_ns: i64, captured_at_ns: i64) -> i64; // min(period_end_ns + 60 s, captured_at_ns)
/// `Unavailable(token)`: the venue cannot serve this query (for example `"historical"`, §4.5.2).
/// `Upstream { status: None }` is a timeout or transport failure. `Invalid(token)`: the port rejected
/// the query before any request; `token` is a snake_case reason. Host mapping: §4.6.2.
pub enum PortError { OptInRequired(Venue), Unavailable(String), Upstream { venue: Venue, status: Option<u16> }, Invalid(String) }
pub trait PredictionSource: Send + Sync {
    fn board(&self, q: &BoardQuery) -> PortFuture<'_, BoardSnapshot>;
    fn event(&self, q: &EventQuery) -> PortFuture<'_, BoardSnapshot>;   // one event, full markets and rules
    fn history(&self, q: &HistoryQuery) -> PortFuture<'_, PriceHistory>;
}
```

`schema.rs` defines Arrow schemas for `BoardSnapshot` (as two tables: `events` and `markets`, joined by `event_key`) and for `PriceHistory`. These are the SHP1 payloads for X-3 and X-4 (Rule S3: Arrow, never JSON, for tables). Round-trip encode and decode helpers are std-only plus `arrow-array`.

### 4.5 Providers Module (`sentinel_providers::prediction`, cfg `sentinel_has_prediction`)

**Layout:** `mod.rs` (`PredictionService`, config, the `impl PredictionSource`), `kalshi.rs`, `polymarket.rs`, `themes.rs`, `cache.rs`, `error.rs`, `fixtures/**` (synthetic). There is **no `provider.toml`**: the ids `kalshi` and `polymarket` are registered by SPEC-0007's manifests. This module reuses those ids, the SPEC-0028 policy rows and the opt-in gate, so it can never create a duplicate registry id.

#### 4.5.1 Common rules

- **Transport.** Every call goes through `HttpGateway::get` with a module-owned `RateLimiter`. The base URLs live in `KalshiEndpoints` and `PolymarketEndpoints` structs (production constants; tests use loopback or `ScriptedTransport`).
- **Gate before the first transport call.** The module calls the SPEC-0028 M1 registry fetch-mode gate for `kalshi` and `polymarket`, using the exact API name on `main` (verified at pre-flight). `OptInRequired` becomes `VenueStatus { state: OptInRequired }` in a board, and `Err(PortError::OptInRequired(Venue::Kalshi))` from `event` and `history`, in both cases with zero HTTP calls.
- **No credentials.** Requests carry no `Authorization` header, cookie or key. A test asserts that no request URL contains `key=`, `token=`, `signature`, `apikey` or `auth` (case-insensitive), and that no request has an `Authorization` header (S5).
- **Parsing.** Responses are parsed with `sonic-rs`.
- **Time fields.**
  - RFC 3339 times are parsed with `jiff` and must carry an offset or `Z`; otherwise the result is `UnparsedTime` and `None`. A bare wall clock is never read as UTC.
  - Kalshi candle and Polymarket history `t` values are Unix seconds.
- **Logs.** Logs carry the venue, endpoint path template, status, latency and row counts. They never carry query text, the full URL with parameters, or response bodies.

#### 4.5.2 Kalshi client (`kalshi.rs`)

- **Base:** `https://external-api.kalshi.com/trade-api/v2`, the documented "Production" server. The documented "production shared" host `https://api.elections.kalshi.com/trade-api/v2` is an alternate constant and is not used by default.
- **Limiter:** `RateLimiter::token_bucket(50, 50.0)`, cost 10 per request, so ≤ 5 req/s from this module. This limiter is independent of SPEC-0007's own Kalshi limiter (`token_bucket(200, 200.0)`) on the same host, so it does not bound the combined rate. It only keeps this module's share small: SPEC-0007 uses Kalshi REST only for book resync. The unauthenticated limits are "separate" and unpublished.
  - **HTTP 429** carries `X-RateLimit-Reset` and no `Retry-After`. Kalshi documents the reset as seconds "to the millisecond", so it is parsed as a fractional number of seconds. Publicly cacheable responses carry no rate-limit headers, so only a 429 is expected to carry it. The reset value is passed as `retry_after` when the SPEC-0028 gateway exposes response headers. Otherwise the call uses `on_throttled(None)` (jittered exponential backoff), bounded by the gateway retry cap. This satisfies Developer Agreement §4.3.

| Call | Parameters | Use |
|---|---|---|
| `GET /events` | `status=open`, `with_nested_markets=true`, `limit=200`, `series_ticker=<one ticker>` (themed) or no `series_ticker` (no theme), `cursor`; follow the cursor until it is empty; deduplicate markets by `ticker` | board |
| `GET /events/{event_ticker}` | `with_nested_markets=true` | event detail and rules; compare (one call per distinct Kalshi `eventKey`, §4.6.2) |
| `GET /series` | `category=<c>`; catalogue cached in memory for at most 24 h and never beyond the session (Amendment A1); fetched **only** by local search (§4.5.4), never by a board refresh | local search |
| `GET /series/{series_ticker}` | — | `category`, `frequency` |
| `GET /series/{s}/markets/{t}/candlesticks` | `start_ts`, `end_ts` (seconds), `period_interval` ∈ {1, 60, 1440}; split so that each request is ≤ 5,000 periods | history |

- **Board fan-out and page cap.** A theme maps to an ordered Kalshi series allowlist (§4.5.4). One board refresh issues, for each series in table order, one `/events?series_ticker=<s>` request per page, and **one shared cap of 10 `/events` pages per refresh across all series**. When the cap is reached, the remaining pages and series are skipped and the Kalshi `VenueStatus.detail` gets `truncated`. With no theme, a single unfiltered paging run is made under the same cap. So a Kalshi board refresh makes exactly `min(Σ_s pages_s, 10)` requests and nothing else.
- **Market field mapping:**
  - `yes_bid_dollars`, `yes_ask_dollars`, `last_price_dollars` and `previous_price_dollars` map to `Micros`, parsed exactly from the decimal strings;
  - `yes_bid_size_fp`, `yes_ask_size_fp`, `volume_fp`, `volume_24h_fp` and `open_interest_fp` map to `Qty::Contracts`;
  - `traded = volume_fp > 0`;
  - the label is `yes_sub_title` (`title`, `subtitle` and `no_sub_title` are deprecated);
  - `strike_type`, `floor_strike`, `cap_strike`, `close_time`, `status`, `rules_primary` and `rules_secondary` map directly;
  - `book_symbol` is the ticker, with `KalshiTicker` source.
- **Event field mapping:** `collateral_return_type` (→ `KalshiMecnet` when `MECNET`), `strike_date`, `settlement_sources`, `last_updated_ts`. The category comes from the **series**, because event `category` is deprecated.
- **Candles:** `price.close_dollars` gives `Trade`. When it is null and both `yes_bid.close_dollars` and `yes_ask.close_dollars` exist with a spread ≤ 0.10, the point is their mid with basis `QuoteMid`. Otherwise there is no point; a gap is never filled.
  - **Timestamp:** `ts_ns = end_period_ts · 10⁹`. Kalshi documents `end_period_ts` as the "inclusive end of the candlestick period", so a close value is never stamped before the period it closes. `known_at_ns = history_known_at(ts_ns, captured_at_ns)` (§4.4, §4.6.3). A period start is never used as `ts_ns`. A still-forming candle can have `ts_ns` later than `captured_at` (for example `end_period_ts = T0 + 30`). It is kept and plotted at its `ts_ns`, with `known_at_ns = captured_at_ns`. This is not look-ahead: `captured_at` is read after the last response body of the refresh (§4.5.5), so the value was in hand then, and the §4.6.3 filter uses `known_at_ns`.
  - **Request window:** `start_ts = floor(end_ns/10⁹) − len`, `end_ts = floor(end_ns/10⁹)`; Kalshi selects candles by their end (`start_ts` and `end_ts` both filter on the ending time).
  - Granularity: `Day1` → period 1, `Week1` → 60, `Month1` → 60, `All` → 1440.
  - Markets settled before the historical cutoff (`/historical/...`) are out of scope in v1: they return `Unavailable("historical")`.
- **Search.** Kalshi has no text search, so the search is local, over the in-memory series catalogue (§4.5.4). No user text is ever sent to Kalshi.

#### 4.5.3 Polymarket client (`polymarket.rs`)

- **Limiters** (latency-adaptive, `RateLimiter::latency_adaptive(…, Duration::from_secs(2))`, because Cloudflare throttles by delaying rather than with a documented 429). Each is 20 % of the documented per-IP limit, so this module plus SPEC-0007 stay under it:

  | Limiter | This module | Documented limit |
  |---|---|---|
  | Gamma `/events` (shared by `/events/keyset` and `/events/{id}`) | 100 per 10 s | 500 |
  | Gamma `/public-search` | 70 per 10 s | 350 |
  | Gamma `/tags` (also used for `/tags/slug/{slug}`, whose limit is not listed separately) | 40 per 10 s | 200 |
  | CLOB `/prices-history` | 200 per 10 s | 1,000 |

  A CLOB error body's `retry_after_seconds` is honoured. This module calls no Gamma `/markets` endpoint, so it declares no `/markets` limiter.

| Call | Parameters | Use |
|---|---|---|
| Gamma `GET /events/keyset` | **Only** documented keyset parameters: `limit=100`, `closed=false`, `tag_id=<n>` (one integer; the parameter is documented as an integer array and is sent once), `after_cursor=<next_cursor>` from the second page on. Follow `next_cursor` until the response omits it, at most 10 pages per refresh (then `VenueStatus.detail` gets `truncated`). Never sent: `active`, `archived` (documented only for the offset `/events` endpoint, not for keyset), `offset` (documented to return 422), `order`, `ascending`. `active`/`archived`/`acceptingOrders` are applied on the client through the §4.3.4 mapping. Events are sorted locally by `volume24hr`. | board |
| Gamma `GET /events/{id}` | — | detail; compare (one call per distinct Polymarket `eventKey`, §4.6.2) |
| Gamma `GET /tags/slug/{slug}` | — | resolves the theme's tag slug to its `id` (a string in the `Tag` schema; it must be all ASCII digits and parse as `u64`, else the theme is unresolved for Polymarket and `VenueStatus.detail` gets `tag_unresolved`); cached 24 h per slug; a `404` is cached as unresolved for the same 24 h |
| Gamma `GET /public-search` | `q`, `page`, `limit_per_type`; read `pagination.hasMore`; keep only event results. Other parameters are sent only if documented at implementation. | search |
| CLOB `GET /prices-history` | `market=<YES asset id>`, explicit `startTs`/`endTs` (seconds) in chunks ≤ 15 days ending at `floor(end_ns/10⁹)` (the CLOB reference states no maximum span; the 15-day chunk is a conservative Sentinel decision), and `fidelity` (minutes): `Day1` 5, `Week1` 60, `Month1` 240, `All` 1440; `granularity_secs = fidelity · 60`. Never sent: `interval`. | history (basis `VenuePrice`) |

- **Outcome arrays.** `outcomes` and `outcomePrices` are JSON arrays encoded inside strings and are parsed as a second level. If either fails to parse, or their lengths differ, that **market** gets `MalformedOutcomes` and is excluded; the event is kept. `clobTokenIds` is **not** part of this check: it is decoded only for `version == "v1"` markets (below), and a null or absent `clobTokenIds` on a `v2` market is expected and raises nothing.
- **YES index.** The YES index is the position of the decoded `outcomes` entry equal to `Yes` (ASCII case-insensitive, trimmed). A market whose decoded `outcomes` is not exactly two entries, one `Yes` and one `No`, gets `UnsupportedOutcomes` and is excluded from board rows (counted in `VenueStatus.detail` as `unsupported_outcomes=<n>`). Index 0 is never assumed.
- **YES symbol, chosen by `version`** (Polymarket Protocol V2 API migration guide: "Choose the ID field by `version`, even when both fields are present"):
  - `version == "v2"`: `book_symbol = positionIds[yes_index]` (an array of decimal strings), source `PositionIdV2`. `clobTokenIds` is ignored even when present.
  - `version == "v1"`: `book_symbol = decode(clobTokenIds)[yes_index]` (a JSON-encoded string array), source `ClobTokenIdV1`. `positionIds` is ignored even when present.
  - `version` null, absent or any other value; the selected field missing, not decodable or shorter than `yes_index + 1`; or the selected id empty or not all ASCII digits: `book_symbol = None`, source `Missing`, flag `NoBookSymbol`. The market stays on the board with its Gamma quote; only the live strip is disabled.
  - SPEC-0007 resolves both id forms to the same CLOB asset-id `VenueSymbol` (SPEC-0007: "Both `version=v2` markets (`positionIds`) and legacy markets (`clobTokenIds`) resolve to the same CLOB token-id `VenueSymbol`").
- **Quote side.** Gamma does not document which outcome token its market-level `bestBid`, `bestAsk` and `lastTradePrice` refer to. Sentinel decision: they are read as the YES quote only when `yes_index == 0`. When `yes_index == 1`, they are not used (`Quote` sides and `last` are `None`, so the displayed probability is `Undefined` until the live strip has a book), and the market gets `QuoteSideUnverified`.
- **History timestamps.** The official `/prices-history` reference gives `t` only as `uint32` with no stated meaning (bucket start, end or sample instant). Sentinel decision, the conservative reading: `t` is treated as the **start** of a bucket. Nothing guarantees that the server honours `fidelity`, so the bucket length is taken from the response, never below the requested one. The points of all chunks of one refresh are first merged and sorted by `t` ascending (ties keep the response order). For each point but the last, `bucket_secs = max(granularity_secs, t_next − t)`, where `t_next` is the `t` of the next point. For the last point, `bucket_secs = max(granularity_secs, t − t_prev)`, where `t_prev` is the `t` of the previous point, or `granularity_secs` when the response has one point. `ts_ns = t · 10⁹` is plotted as returned, and `known_at_ns = history_known_at((t + bucket_secs) · 10⁹, captured_at_ns)` (§4.4). For the last, still-forming bucket this gives `captured_at_ns`. Example: at fidelity 5, points at `t = T − 7200` and `t = T − 3600` give both points `bucket_secs = 3600`, not 300. If a later official source defines `t` as a sample instant, the bound may change to `t + 60 s` only through a Spec amendment, never silently.
- **Market field mapping:**
  - `bestBid`, `bestAsk`, `lastTradePrice` map to `Micros`;
  - `traded = volumeNum > 0`;
  - `oneDayPriceChange`;
  - `volumeNum`, `volume24hr` and `liquidityNum` map to `Qty::Usd { unit_verified: false }`;
  - `restricted`, `negRiskOther`, `active`, `closed`, `archived`, `acceptingOrders`, `enableOrderBook` and `endDate` map directly;
  - the label is `groupItemTitle`, else `question`;
  - `conditionId` (a field of the Gamma **Market** schema only; it does not exist on the Event schema) maps to `Market.condition_id`; an absent, null or empty value gives `None`. It is an alias only: it never replaces `market_key` and never selects the book symbol.
- **Event field mapping:** `id` (→ `event_key`), `slug` (→ `Event.slug`; absent, null or empty gives `None`), `negRisk` (→ `PolymarketNegRisk`), `title`, `description`, `resolutionSource`, `endDate`, `tags[]`. A negRisk event carries one `conditionId` per market, so no condition id is ever stored at event level.

#### 4.5.4 Themes (`themes.rs`)

`Theme` maps to a versioned const table `THEMES_V1: &[ThemeEntry]`, with `pub type ThemeEntry = (Theme, &'static [&'static str] /* Kalshi series allowlist, ordered */, Option<&'static str> /* Polymarket tag slug */)`. The assignment of seeds to themes is a Sentinel decision:

| `Theme` | Kalshi series allowlist (order = request order) | Polymarket tag slug |
|---|---|---|
| `FedUsRates` | `KXFEDDECISION`, `KXFED` | `fed-rates` |
| `UsInflation` | `KXCPI`, `KXCPIYOY` | `inflation` |
| `UsActivity` | — | `economy` |
| `Brazil` | `KXCBDECISIONBRAZIL` | `brazil` |
| `UsPolitics` | — | `politics` |
| `Geopolitics` | — | `geopolitics` |
| `Crypto` | — | `crypto` |
| `Featured` | unfiltered (no `series_ticker`) | unfiltered (no `tag_id`) |

- An empty allowlist (`—`) means zero Kalshi requests for that theme and `VenueStatus.detail = "no_theme_mapping"`.
- The seeds come from inventory §19 and §20, which are `[obs]`. They are **seed values to verify, not facts.** At implementation, each seed is checked once against the live API (Kalshi `GET /series/{t}` with Q1 granted, or skipped otherwise; Polymarket `GET /tags/slug/{slug}`). The result goes in the handoff (`verified` / `dropped` / `unverified` when Q1 is not granted), and dropped seeds are removed from the table. For a Kalshi seed the handoff records only that status token, never a response body or field value (Amendment A1 R2). Kalshi seeds stay `unverified` without Q1, because any API access is binding acceptance of the Developer Agreement (§1).
- **Tests do not depend on `THEMES_V1`.** `PredictionService::with_themes(table)` (test-only, like `with_endpoints`) replaces the table. The §7 budget and pagination fixtures inject their own table with the synthetic series `KXFEDDECISION` and `KXFED` and the tag slug `fed-rates` under `FedUsRates`, so dropping a seed from `THEMES_V1` never breaks them.
- Discovery uses only stable keys (series tickers, numeric tag `id`). Title patterns are never used.
- **Local search** (Kalshi catalogue, and a re-rank of Polymarket results), using `sentinel_core::analytics::prediction::text::{fold, tokens}` (§4.3.7):
  - The query's `Word` and `Num` tokens are the terms. Each term must equal, or be a prefix of, the text of some token of the folded title, subtitle, outcome labels or ticker. So matching is case-insensitive and insensitive to the accents of the §4.3.7 table only.
  - Ranking: exact ticker match, then the count of terms that hit the title, then within-venue `volume_24h`, then `event_key`.

#### 4.5.5 In-memory service (`cache.rs`, `mod.rs`)

```rust
pub struct PredictionConfig {
    pub board_ttl: Duration,    // default 30 s, min 15 s
    pub event_ttl: Duration,    // default 15 s
    pub history_ttl: Duration,  // default 300 s
    pub catalog_ttl: Duration,  // default 24 h
    pub cache_budget_bytes: usize, // default 32 MiB; LRU by estimated bytes
}
pub struct PredictionService { /* gateways, limiters, cache, clock: Arc<dyn Clock>, registry gate */ }
impl PredictionService {
    pub fn new(cfg: PredictionConfig, registry: &ProviderRegistry, clock: Arc<dyn Clock>) -> Result<Self, ProviderError>;
    pub fn with_endpoints(self, k: KalshiEndpoints, p: PolymarketEndpoints) -> Self; // tests
    pub fn with_themes(self, t: &'static [ThemeEntry]) -> Self;                     // tests, §4.5.4
}
impl sentinel_core::analytics::prediction::PredictionSource for PredictionService { /* … */ }
```

- **Single-flight per query key.** Concurrent identical queries share one upstream fetch.
- **Snapshot identity.** Each upstream refresh (board, event or history) reads the injected `Clock` for `captured_at_ns` exactly once, **after** the last response body of the refresh has been read (or its last request has failed or timed out). That completion instant is the snapshot's `captured_at_ns` for every venue and request in it. It is never the start of the refresh, because the data arrive later (limiter waits, Cloudflare delay, up to 10 pages or 25 history chunks), so only the completion instant is a true upper bound on what the snapshot holds. `fetch_id` = SHA-256 hex (`official::clock::sha256_hex`) of one canonical string per snapshot, fields joined by `|`:
  - board: `board|<venues as wire names, sorted, joined by ",">|<theme wire name or "-">|<fold(query) or "-">|<max_events>|<captured_at_ns>`;
  - event: `event|<venue>|<event_key>|<captured_at_ns>`.
  
  `fetch_id` hashes the completion instant, so it stays unique per fetch. A cache hit returns the stored snapshot with its original `captured_at_ns` and `fetch_id`.
- **Venue isolation.** One venue failing gives `VenueStatus::Error` for that venue, and the other venue's rows are still returned.
- **Memory only.** Nothing is written to disk: no `std::fs` in `src/prediction/**` (enforced by a scan, §6). Revoking the Kalshi grant clears every Kalshi cache entry before the next call returns.
- **Kalshi on demand (Amendment A1).** A Kalshi entry lives only in this in-process cache, for at most its TTL and never beyond the life of the process that holds the `PredictionService`; there is no disk spill and no memory-mapped file. The service takes no storage, DataHub or recorder handle (`new` takes only the config, the registry and the clock), so it cannot publish or persist anything. The only way out for Kalshi data is the `PredictionSource` return value. The §6 scan rejects `sentinel_storage`, `stream::recorder`, `RecorderHandle` and `DataHubSink` in `src/prediction/**`.

### 4.6 Host Ops (`apps/desktop/src-tauri/src/analytics/{positioning,prediction}`)

Execution rules follow SPEC-0022 §4.3:
- Reads use `known_at ≤ asOf`.
- Kernels run in `spawn_blocking` (S2).
- Logs carry the op name, duration and row counts only.
- Results go out as `SXA1` with `meta` first.
- *(Amendment A1)* The `xa.pred.*` handlers never touch `ctx.analytical` or `ctx.state`, keep no result cache, and write no file. Kalshi data exists in the host only while the op builds its SXA1 response. Enforced by the §6 scan `SPEC0036_PRED_HOST_NO_STORAGE_OK` and the §7 sink test.

`meta.freshness` is the worst badge of the inputs.

**Clock seam.** The P4 stub signature `dispatch(ctx, op, args_json, as_of)` has no clock, and M2 cannot edit `analytics/mod.rs`. So each sub-module's `dispatch` reads `jiff::Timestamp::now()` once and calls its own `pub(crate) async fn dispatch_at(ctx, op, args_json, as_of, now: jiff::Timestamp)`. All logic lives in `dispatch_at`. Tests call `dispatch_at` with a fixed `now = T0`; this is what §7 means by "at `T0`".

**Check order** (every op): 1. parse the arguments (`deny_unknown_fields`, ranges, required fields) → `InvalidArgument`; 2. the `asOfUtc` rule of §4.6.2 (`xa.pred.*` only) → `InvalidArgument`; 3. the data source: `prediction` is `None` → `DatasetUnavailable { dataset: "prediction_source" }`, or no chain reader → `DatasetUnavailable { dataset: "option_chain_snapshots" }`; 4. the work.

#### 4.6.1 `xa.opos.positioning.v1`

**Arguments** (camelCase, `deny_unknown_fields`):

A `?` marks an optional argument. Every argument without `?` and without a default is required; a missing one returns `InvalidArgument { field: <name>, reason: "required" }`. Defaults are applied before `result_id` is computed, so an omitted argument and its explicit default give the same `result_id`.

| Argument | Type / values | Default |
|---|---|---|
| `underlyingFigi` | string | required |
| `snapshotUtc` | RFC 3339; the latest `snapshot_ts ≤ min(snapshotUtc, asOf)` is used | required |
| `expiries?` | `"all"` \| `"next"` \| `{ "maxDays": n }` \| `["YYYY-MM-DD", …]` | `"all"` |
| `signHypothesis?` | `"paper"` \| `"inverse"` \| `"unknown"` | `"paper"` |
| `ivSource?` | `"providedThenSolved"` \| `"solved"` | `"providedThenSolved"` |
| `stalePolicy?` | `"exclude"` \| `"include"` | `"exclude"` |
| `flipRangePct?` | number | 30 |
| `flipStepPct?` | number | 0.25 |
| `rateCc?` | number (continuous) | none |
| `rateSeriesId?` | string | `"bcb.sgs.4389"` for `Business252` when `rateCc` is absent; else none |
| `rateQuote?` | `"cc"` \| `"annual_effective_pct"` | `"annual_effective_pct"` for `bcb.sgs.4389`, else `"cc"` |
| `divYieldCc?` | number | none |

`rateCc` together with `rateSeriesId` returns `InvalidArgument { field: "rateCc", reason: "conflicts_with_rate_series" }`. `rateQuote` without a rate series (explicit or default) returns `InvalidArgument { field: "rateQuote", reason: "requires_rate_series" }`.

`flipRangePct` (5..=50) and `flipStepPct` (0.05..=1) are percent of spot. Out-of-range or non-finite values return `IpcError::InvalidArgument { field: "flipRangePct" | "flipStepPct", reason: "out_of_range" | "non_finite" }`, through the mapping of §4.2.6. The op reads `option_chain_snapshots` and, when needed, `macro_pit`. Without a storage reader (XS-6) it returns `DatasetUnavailable { dataset: "option_chain_snapshots" }`.

**Parts** (exactly 9, in this order; every part is always present, possibly with 0 rows). Types are Arrow types; "null?" says whether the column is nullable. Every `*_ns` column is Int64 UTC nanoseconds. Every string vocabulary below is closed; the TS decoder rejects unknown values.

| Part | Column | Arrow type | null? | Values / rule |
|---|---|---|---|---|
| `meta` | — | — | — | SPEC-0022 §4.1 |
| `provenance` (1 row) | `model_version` | Utf8 | no | `opos-1` |
| | `result_id` | Utf8 | no | 64 lowercase hex: SHA-256 of the canonical string defined below this table (args and resolved inputs) |
| | `underlying_figi` | Utf8 | no | |
| | `source_provider` | Utf8 | no | the chain writer's provider id |
| | `snapshot_ts_ns` | Int64 | no | |
| | `observation_date` | Date32 | no | snapshot civil date in the venue zone |
| | `known_at_ns` | Int64 | no | max of every input `known_at` |
| | `oi_as_of` | Date32 | yes | earliest X-2 `open_interest_as_of` of the selected rows with OI (§4.2.5) |
| | `oi_lag_days` | Int32 | yes | business days for `business252`, else calendar days |
| | `day_count` | Utf8 | no | `act365f` \| `business252` |
| | `spot` | Float64 | no | |
| | `rate_cc` | Float64 | no | |
| | `rate_source` | Utf8 | no | `argument` \| `series` \| `assumed_zero` |
| | `rate_series_id` | Utf8 | yes | set when `rate_source = series` |
| | `div_yield_cc` | Float64 | no | |
| | `div_source` | Utf8 | no | `argument` \| `assumed_zero` |
| | `multiplier` | Float64 | yes | null when `multiplier_status` is `mixed` or `unknown` |
| | `multiplier_status` | Utf8 | no | `verified` \| `inferred` \| `mixed` \| `unknown` |
| | `sign_hypothesis` | Utf8 | no | `paper` \| `inverse` \| `unknown` |
| | `iv_source` | Utf8 | no | `provided_then_solved` \| `solved` |
| | `stale_policy` | Utf8 | no | `exclude` \| `include` |
| | `flip_range_pct`, `flip_step_pct` | Float64 | no | |
| | `currency` | Utf8 | yes | ISO 4217 |
| `strikes` (1 row per distinct strike, ascending) | `strike` | Float64 | no | |
| | `call_oi`, `put_oi` | Float64 | yes | sum of OI over series with OI; null when none |
| | `call_ccy_per_1pct`, `put_ccy_per_1pct`, `gross_ccy_per_1pct` | Float64 | yes | null when no gamma-usable series on that side (or at all, for gross) |
| | `net_ccy_per_1pct` | Float64 | yes | also null under `unknown` |
| | `call_shares_per_point`, `put_shares_per_point`, `gross_shares_per_point` | Float64 | yes | as above |
| | `net_shares_per_point` | Float64 | yes | also null under `unknown` |
| | `delta_oi_call`, `delta_oi_put` | Float64 | yes | §4.2.9 |
| `profile` (grid rows; 0 rows under `unknown` or with no usable series) | `spot_level` | Float64 | no | |
| | `net_ccy_per_1pct` | Float64 | no | |
| `levels` | `kind` | Utf8 | no | `flip` (1 row) \| `flip_root` (1 per root) \| `call_wall` (1) \| `put_wall` (1) \| `max_oi_call` (1) \| `max_oi_put` (1) \| `max_pain` (1 per selected expiry) |
| | `expiry_ts_ns` | Int64 | yes | set only for `max_pain` |
| | `value` | Float64 | yes | the level; null exactly when `reason` is set |
| | `reason` | Utf8 | yes | `no_crossing_in_range` \| `sign_unknown` \| `no_usable_series` \| `no_open_interest` \| `one_sided_oi` |
| | `multiplier_status` | Utf8 | no | as in `provenance` (D5) |
| `totals` (exactly 6 rows, this order) | `metric` | Utf8 | no | `net_ccy_per_1pct`, `gross_ccy_per_1pct`, `net_shares_per_point`, `gross_shares_per_point`, `regime`, `used_oi_share` |
| | `unit` | Utf8 | no | `ccy_per_1pct` \| `shares_per_point` \| `none` (regime) \| `ratio` (used_oi_share) |
| | `value` | Float64 | yes | null for `regime`, for `net_*` under `unknown`, and for every metric when no series is usable |
| | `text` | Utf8 | yes | `regime` only: `positive` \| `negative` \| `zero` \| `undefined` |
| `coverage` (exactly 9 rows, this order) | `reason` | Utf8 | no | `used`, `missing_open_interest`, `non_positive_time`, `multiplier_unknown`, `missing_price`, `iv_failed`, `stale_premium`, `non_finite`, `stale_included` |
| | `series` | UInt32 | no | count, 0 allowed |
| | `open_interest` | Float64 | yes | OI sum; null for `missing_open_interest` |
| `maxpain` (1 row per selected expiry × listed strike) | `expiry_ts_ns` | Int64 | no | |
| | `settle_price` | Float64 | no | the candidate strike `P` |
| | `payout_ccy` | Float64 | no | the bracketed sum of §4.2.8 |
| `neighbors` (exactly 4 rows, this order) | `metric` | Utf8 | no | `pcr_oi`, `pcr_volume`, `pcr_premium`, `top5_oi_concentration` |
| | `value` | Float64 | yes | null per §4.2.9 |

**`result_id` preimage.** `asOf` is not an argument, but it changes which inputs are selected (the snapshot, the rate row and the ΔOI previous snapshot). So the preimage names the resolved inputs, not dataset fingerprints. It is one UTF-8 string, fields joined by `|`, in this order:

`opos-1|<args>|<underlying_figi>|<source_provider>|<snapshot_ts_ns>|<known_at_ns>|<spot>|<rate_cc>|<rate_source>|<rate_row>|<div_yield_cc>|<div_source>|<multiplier>|<multiplier_status>|<prev_snapshot_ts_ns>`

- `<args>` is the arguments after defaults are applied, as JSON with sorted keys and no whitespace (the SPEC-0022 canonical sorted-key form).
- The fields from `<underlying_figi>` to `<multiplier_status>`, except `<rate_row>`, are the `provenance` columns of the same name.
- `<rate_row>` is `<series_id>,<observation_date YYYY-MM-DD>,<known_at_ns>` of the rate row used when `rate_source = series`, else `-`.
- `<prev_snapshot_ts_ns>` is the `snapshot_ts` of the ΔOI previous snapshot (§4.2.9), else `-`.
- Integers are decimal. Floats use Rust `f64` `Display` (shortest round-trip). Null is `-`.

`asOf` itself is not in the preimage: two calls that resolve the same inputs give the same `result_id`, and two calls that resolve different inputs give different ones.

**`provenance` value rules (D3):**
- `observation_date` is the chain's snapshot date in the venue zone of §4.2.2 (UTC when the table gives no zone).
- `currency` comes from X-2, else the currency fallback of the `SOURCE_PROVIDERS` table (§4.2.2).
- `known_at_ns` is never earlier than any input `known_at` (chain rows and the rate row). Results are never persisted.

**Freshness:**
- End-of-day sources (`b3_cotahist`, `brapi` EOD) give `*`.
- Intraday sources use `FreshnessBadge::from_age(now − snapshot_ts)`.

**`meta.warnings` (closed vocabulary for `xa.opos.positioning.v1`).** The host emits every token; the kernel emits none. Tokens appear at most once each, in this table's order. A `=<n>` token carries the count of affected selected series or rows, which is how per-row flags surface; it is emitted only when `n > 0`. The TS decoder rejects any other token.

| Token | Emitted when | Source of the rule |
|---|---|---|
| `rate_assumed_zero` | `provenance.rate_source = assumed_zero` | §4.2.2 |
| `dividend_yield_assumed_zero` | `provenance.div_source = assumed_zero` | §4.2.2 |
| `american_as_european=<n>` | `n` selected series have `style == American` | §4.2.4 |
| `staleness_unknown=<n>` | `n` selected series have no `last_trade_ts_ns` | §4.2.5 |
| `stale_included=<n>` | `stalePolicy = include` and `n` stale series were kept (equal to the `stale_included` coverage row) | §4.2.5 |
| `oi_lagged` | `provenance.oi_lag_days` is over the §4.2.5 threshold | §4.2.5 |
| `oi_date_unknown=<n>` | `n` selected rows with OI have no `open_interest_as_of` | §4.2.5 |
| `known_at_suspect=<n>` | `n` selected rows with OI fail the D3 check | §4.2.5 |
| `partial_chain` | `provenance.source_provider = brapi` | §4.2.5 coverage ledger |

#### 4.6.2 `xa.pred.*`

**`asOfUtc` rule (D3).** Snapshots are not persisted, so no as-of reconstruction of a board is possible, and the op never presents present data as past knowledge.
- `xa.pred.board.v1`, `xa.pred.event.v1` and `xa.pred.compare.v1`: `asOfUtc` must be within 120 s of the host clock (either side). Otherwise the op returns `IpcError::InvalidArgument { field: "asOfUtc".to_owned(), reason: "prediction_as_of_must_be_now".to_owned() }`. This window is a **liveness check only**: it rejects a request for a past or future instant more than 120 s away, and it tolerates clock skew between the widget and the host. It does not make the result known at `asOfUtc`.
- **Effective as-of of board, event and compare ("as of capture").** These ops always serve a live snapshot, and every value in it has `known_at = captured_at` (§4.5.5). So the host computes `E = max(asOfUtc, C)`, where `C` is the largest `captured_at_ns` among the snapshots the result uses (the board snapshot; the event snapshot; every event snapshot that compare resolved), and writes `meta.as_of_utc = E` (RFC 3339 UTC) instead of the requested `asOfUtc`. When no snapshot is used (every venue or side failed), `E = asOfUtc`. `E` is never earlier than any `known_at` in the result, so an `asOfUtc` up to 120 s in the past never yields look-ahead. Each snapshot's own instant also travels in the parts: `venues.captured_at_ns` and `venues.fetch_id`, `event.captured_at_ns` and `event.fetch_id`, and `pairs.captured_at_ns`.
- `xa.pred.history.v1` is **exempt** from the 120 s window. `asOfUtc` more than 120 s **after** the host clock returns `IpcError::InvalidArgument { field: "asOfUtc".to_owned(), reason: "prediction_as_of_in_future".to_owned() }`. Any earlier `asOfUtc` is accepted: the window ends at `asOfUtc` (`HistoryQuery.end_ns`), only points with `known_at_ns ≤ asOfUtc` are returned (§4.6.3), and `meta.as_of_utc = asOfUtc`.
- On the wire (SPEC-0006, `#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]`) both errors arrive as `{ "kind": "invalid_argument", "detail": { "field": "asOfUtc", "reason": "<token>" } }`. The 120 s bound is inclusive: a difference of exactly 120 s is accepted.

| Op | Arguments | Parts after `meta`, in order (always all present, possibly 0 rows) |
|---|---|---|
| `xa.pred.board.v1` | `venues[]`, `theme?`, `query?`, `maxEvents` (1..=500) | `venues`, `events` |
| `xa.pred.event.v1` | `venue`, `eventKey`, `decisionMode` (`"auto"` \| `"off"`) | `event`, `outcomes`, `ladder`, `ladder_stats`, `decision`, `decision_stats`, `rules`, `sources` |
| `xa.pred.history.v1` | `venue`, `seriesKey?`, `marketKey`, `bookSymbol?`, `window` (`"1d"` \| `"1w"` \| `"1m"` \| `"all"`) | `points` |
| `xa.pred.compare.v1` | `links[{a:{venue,eventKey,marketKey}, b:{venue,eventKey,marketKey}, polarity}]` (1..=50; `polarity` is `"same"` \| `"inverse"`) | `pairs` |

**Argument vocabularies and rules.**
- `venue` and each `venues[]` entry: `"kalshi"` \| `"polymarket"`. `venues` is 1..=2 distinct entries.
- `theme`: `"fed_us_rates"` \| `"us_inflation"` \| `"us_activity"` \| `"brazil"` \| `"us_politics"` \| `"geopolitics"` \| `"crypto"` \| `"featured"`, mapping one to one to the `Theme` variants of §4.4. Absent means no theme filter, like `"featured"`.
- `query`: ≤ 128 chars; otherwise `InvalidArgument { field: "query", reason: "too_long" }`.
- `xa.pred.history.v1` with `venue = "kalshi"` and no `seriesKey` returns `InvalidArgument { field: "seriesKey", reason: "required_for_kalshi" }`. With `venue = "polymarket"` and no `bookSymbol` it returns `InvalidArgument { field: "bookSymbol", reason: "required_for_polymarket" }`. A market whose source is `Missing` therefore has no history.
- **Compare resolution.** The host collects the distinct `(venue, eventKey)` pairs over all link sides (at most 100) and calls `PredictionSource::event` once for each, in first-appearance order, including Kalshi pairs. The port has no grant query, so the host learns that Kalshi is not granted only from that call: it returns `Err(PortError::OptInRequired(Venue::Kalshi))`, and the provider makes zero Kalshi HTTP requests for it (§4.5.1, §5). Each event comes from the event cache when fresh (`event_ttl`). A side whose `event()` call failed gets the compare-column status of the `PortError` table below. Otherwise the host finds the side's market by `market_key` in that event's markets, and a side whose market is not in its event gives the pair status `market_not_found`.

**`PortError` mapping.** No `PortError` maps to a demo-mode kind (`unknown_op`, `dataset_unavailable`, `engine_unavailable`, `not_ready`); only `prediction = None` does (§4.0). So a venue failure never swaps live data for demo data.

| `PortError` | `xa.pred.board.v1` | `xa.pred.event.v1` and `xa.pred.history.v1` | `xa.pred.compare.v1` (pair `status`) |
|---|---|---|---|
| `OptInRequired(v)` | not an error: the `venues` row of `v` is `opt_in_required` | `InvalidArgument { field: "venue", reason: "opt_in_required" }` | `opt_in_required` (returned by the side's `event()` call, Compare resolution above) |
| `Unavailable("historical")` | — | history: `InvalidArgument { field: "marketKey", reason: "historical_market" }` | — |
| `Unavailable(_)`, any other token | `venues` row `unavailable` | `Internal { code: "prediction_unavailable" }` | `unavailable` |
| `Upstream { status: Some(404) }` | `venues` row `error`, detail `http_404` | event: `InvalidArgument { field: "eventKey", reason: "not_found" }`; history: `InvalidArgument { field: "marketKey", reason: "not_found" }` | `not_found` |
| `Upstream { status: Some(s) }`, `s ≠ 404` | `venues` row `error`, detail `http_<s>` | `Internal { code: "prediction_upstream" }` | `upstream_error` |
| `Upstream { status: None }` | `venues` row `error`, detail `timeout` | `Internal { code: "prediction_upstream" }` | `upstream_error` |
| `Invalid(token)` | `InvalidArgument { field: "args", reason: token }` | `InvalidArgument { field: "args", reason: token }` | `invalid` |

The board op itself fails only on its arguments, the `asOfUtc` rule and `prediction = None`. The compare op fails only on those too; every per-link failure becomes a pair `status`.

**Part schemas** (closed vocabularies; `venue` is always `kalshi` \| `polymarket`; `flags` is the sorted comma-joined wire-name list of §4.3.1; prices and probabilities are Float64 in `[0, 1]` converted exactly from `Micros`):

| Part | Column | Arrow type | null? | Values / rule |
|---|---|---|---|---|
| `venues` (1 row per requested venue) | `venue` | Utf8 | no | |
| | `state` | Utf8 | no | `ok` \| `opt_in_required` \| `unavailable` \| `error` |
| | `detail` | Utf8 | no | comma-joined tokens from: `truncated`, `tag_unresolved`, `no_theme_mapping`, `unsupported_outcomes=<n>`, `malformed_outcomes=<n>`, `http_<status>`, `timeout`; empty when none |
| | `captured_at_ns` | Int64 | no | `BoardSnapshot.captured_at_ns` (§4.5.5); the same on every row of one board |
| | `fetch_id` | Utf8 | no | `BoardSnapshot.fetch_id` = `vintage_id` (D3); the same on every row |
| `events` (≤ `maxEvents` rows, ranked §4.3.4) | `venue`, `event_key`, `title` | Utf8 | no | |
| | `structure` | Utf8 | no | `exclusive_exactly_one` \| `exclusive_at_most_one` \| `ladder_above` \| `ladder_below` \| `independent` |
| | `leading_label` | Utf8 | yes | null when no outcome has a defined `p` |
| | `leading_p` | Float64 | yes | |
| | `leading_basis` | Utf8 | no | `mid` \| `last` \| `undefined` |
| | `delta_24h`, `spread`, `volume_24h` | Float64 | yes | of the leading outcome |
| | `raw_sum` | Float64 | yes | exclusive structures only |
| | `volume_unit` | Utf8 | no | `contracts` \| `usd_unverified` |
| | `close_time_ns` | Int64 | yes | earliest market close |
| | `state` | Utf8 | no | `open` \| `paused` |
| | `rank_pct` | Float64 | no | §4.3.4 |
| | `flags` | Utf8 | no | |
| `event` (1 row) | `venue`, `event_key`, `title` | Utf8 | no | |
| | `series_key`, `subtitle`, `category` | Utf8 | yes | |
| | `slug` | Utf8 | yes | Polymarket event alias (D1); null for Kalshi. The Gamma event `id` is already `event_key`. |
| | `structure` | Utf8 | no | as in `events` |
| | `exclusivity` | Utf8 | no | `kalshi_mecnet` \| `polymarket_neg_risk` \| `none` |
| | `strike_date_ns`, `end_date_ns`, `last_updated_ns` | Int64 | yes | |
| | `market_count` | UInt32 | no | markets kept after parsing |
| | `captured_at_ns` | Int64 | no | |
| | `fetch_id` | Utf8 | no | = `vintage_id` (D3) |
| | `flags` | Utf8 | no | event-level flags (`sum_off`, `date_proxy`, `distribution_adjusted`) |
| `outcomes` (1 row per kept market) | `market_key`, `label` | Utf8 | no | |
| | `book_symbol` | Utf8 | yes | |
| | `condition_id` | Utf8 | yes | Polymarket market alias `conditionId` (D1), one per market; always null for Kalshi |
| | `book_symbol_source` | Utf8 | no | `kalshi_ticker` \| `clob_token_id_v1` \| `position_id_v2` \| `missing` |
| | `bid`, `ask`, `last`, `p`, `spread`, `delta_24h` | Float64 | yes | |
| | `basis` | Utf8 | no | `mid` \| `last` \| `undefined` |
| | `volume`, `volume_24h`, `open_interest`, `liquidity` | Float64 | yes | native unit |
| | `volume_unit` | Utf8 | no | `contracts` \| `usd_unverified` |
| | `strike_kind` | Utf8 | yes | `greater` \| `greater_or_equal` \| `less` \| `less_or_equal` \| `between` \| `functional` \| `custom` \| `structured` \| `unknown` |
| | `floor_strike`, `cap_strike` | Float64 | yes | |
| | `close_time_ns` | Int64 | yes | |
| | `state` | Utf8 | no | `upcoming` \| `open` \| `paused` \| `closed` \| `determined` \| `disputed` \| `amended` \| `finalized` \| `unknown` |
| | `flags` | Utf8 | no | |
| `ladder` (n + 1 bucket rows for a ladder, else 0) | `lower`, `upper` | Float64 | yes | bucket `(lower, upper]`; null = open end |
| | `prob` | Float64 | no | |
| | `raw_s`, `fit_s` | Float64 | yes | `S` at `upper` when `upper` is a strike; null on the last bucket |
| `ladder_stats` (exactly 7 rows for a ladder, else 0) | `metric` | Utf8 | no | `median`, `mean`, `mode_bucket`, `tail_low`, `tail_high`, `max_violation`, `adjusted` |
| | `value` | Float64 | yes | `mode_bucket` = bucket index; `adjusted` = 1 or 0; `mean` null when tails too heavy |
| | `detail` | Utf8 | yes | `median`: `value` \| `below` \| `above`; `mean`: `tails_too_heavy` when null |
| `decision` (1 row per outcome when decision mode applies, else 0) | `bucket` | Utf8 | no | the original label |
| | `mapped` | Boolean | no | |
| | `dir` | Utf8 | yes | `cut` \| `hold` \| `hike`; null when unmapped |
| | `bps` | UInt32 | yes | null when unmapped |
| | `open_ended` | Boolean | yes | null when unmapped |
| | `p`, `pi` | Float64 | yes | |
| `decision_stats` (exactly 6 rows when decision mode applies, else 0) | `metric` | Utf8 | no | `expected_change_bps`, `unmapped_mass`, `incomplete`, `open_bucket_bound`, `meeting_date`, `date_proxy` |
| | `value` | Float64 | yes | booleans as 1 or 0; `expected_change_bps` null per §4.3.6; `meeting_date` always null |
| | `detail` | Utf8 | yes | `meeting_date`: RFC 3339 UTC instant, or null when unknown |
| `rules` | `kind` | Utf8 | no | `primary` \| `secondary` \| `description` \| `resolution_source` |
| | `text` | Utf8 | no | |
| `sources` | `name`, `url` | Utf8 | no | empty string when absent |
| `points` | `ts_ns`, `known_at_ns` | Int64 | no | §4.6.3 |
| | `p` | Float64 | no | |
| | `basis` | Utf8 | no | `trade` \| `quote_mid` \| `venue_price` |
| `pairs` (1 row per link) | `a_key`, `b_key` | Utf8 | no | `<venue>:<market_key>` |
| | `polarity` | Utf8 | no | `same` \| `inverse` |
| | `status` | Utf8 | no | `ok` \| `opt_in_required` \| `market_not_found` \| `not_found` \| `unavailable` \| `upstream_error` \| `invalid`; when a pair has two failing sides, side A's status wins |
| | `p_a`, `p_b_adj`, `delta_p`, `quote_gap` | Float64 | yes | null unless `status = ok` |
| | `overlap` | Boolean | yes | |
| | `rules_differ` | Boolean | no | |
| | `captured_at_ns` | Int64 | yes | the larger `captured_at_ns` of the two side events; null when either side's `event()` call failed |

**Decision mode.** `decisionMode = "auto"` fills `decision` and `decision_stats` only when ≥ 2 outcomes parse to `Mapped` buckets **and** the event belongs to `Theme::FedUsRates` or `Theme::Brazil` (its series is in that theme's allowlist, or it carries that theme's tag). `"off"` leaves both empty.

**Freshness:** board, event and history use `FreshnessBadge::from_age(now − captured_at)`. `meta.source_provider` lists the venues. `meta.warnings` of every `xa.pred.*` op is exactly `["implied_not_forecast"]` (a closed vocabulary of one token); per-market and per-event conditions travel in the `flags` columns and the `venues.detail` tokens instead.

#### 4.6.3 History time rule (D3)

| Venue | `ts_ns` | `known_at_ns` |
|---|---|---|
| Kalshi | `end_period_ts · 10⁹` (documented inclusive period end) | `history_known_at(ts_ns, captured_at_ns)` = `min(end_period_ts + 60 s, captured_at)` |
| Polymarket | `t · 10⁹` as returned (`t` undocumented) | `history_known_at((t + bucket_secs) · 10⁹, captured_at_ns)` = `min(t + bucket_secs + 60 s, captured_at)`, with `bucket_secs = max(granularity_secs, t_next − t)`, and `max(granularity_secs, t − t_prev)` for the last point (§4.5.3) |

- The `+ 60 s` covers the documented few-second lag of recent Kalshi candles and the unspecified Polymarket aggregation delay.
- `captured_at` is a true upper bound: it is read after the last response body of the refresh (§4.5.5), so the point was in hand then. A still-forming last bucket gets `known_at = captured_at`, never an instant before it existed.
- A Polymarket response whose spacing is coarser than the requested `fidelity` never gets a `known_at` earlier than the end of its actual bucket.
- Points with `known_at_ns > asOfUtc` are dropped. `ts_ns` is never moved earlier than the venue's value.

### 4.7 Widgets

Both packs follow the SPEC-0022 §4.5 shared rules:
- the data door and the SXA1 decode worker;
- C3, C4 and C5 feature detection;
- the Panel Host calls;
- UI-kit chrome only, with `readToken` colours;
- lifecycle;
- the live-vs-demo rule;
- the keyboard routing of SPEC-0020 §4.8.

The demo fixtures are generated by the real Rust kernels from synthetic inputs and committed as `demo/fixtures/*.ts`.

#### 4.7.1 `OPOS` pack (`apps/desktop/src/widgets/positioning/**`)

- **Registration:** `{ codes: ['OPOS'], title: 'Options positioning', supportedAssetClasses: ['EQ','ETF','IDX','CC'], mount }`.
- **Header:**
  - underlying and spot;
  - snapshot date with ‹ › stepping;
  - expiry `Select`;
  - sign `Segmented` (`Paper convention | Inverse | Unknown`);
  - unit `Select` (`Currency per 1% move | Underlying units per 1-point move`);
  - freshness.
- **Fixed statement** (always visible, not dismissible): "Positioning is an assumption. Open interest shows how many contracts exist, not who holds each side."
- **Function tabs:**
  - `By strike`: uPlot mirrored bars, call above and put below, a net line, and spot, flip and wall markers;
  - `Profile`: Net(S) line with the flip marker and a shaded regime;
  - `Max pain`: payout curve per expiry with the minimum marked, plus the caveat;
  - `Coverage`: a `DataTable` of reasons, the used OI share and the provenance key-values.
- **Statements:**
  - `null` totals render "No series with usable open interest and volatility."
  - The `unknown` sign hides net, profile and flip and shows "Net exposure needs a sign assumption."
- **Export:** CSV of `strikes`, and PNG. Every export carries the footer "Derived from <source_provider>; multiplier <m> (<verified|inferred>); sign: <hypothesis>. Personal use; do not redistribute."
- **No `GEX` in strings.** No user-visible string contains `GEX` or `Gamma Exposure™`. The help sheet cites the white paper by title and author.
- **Regions:** `header`, `statement`, `tabs`, `view`, `levels`.

#### 4.7.2 `PRED` pack (`apps/desktop/src/widgets/predictions/**`)

- **Registrations:**
  - `{ codes: ['PRED'], title: 'Prediction markets', supportedAssetClasses: [], mount }` (all enabled venues);
  - `{ codes: ['POLY'], … }` (Polymarket preset);
  - `{ codes: ['KALSHI'], … }` (Kalshi preset).
  
  Venue toggles persist in C4 `pred.params`. *(Amendment A1: `pred.params` holds only the venue toggles, the theme and the structure filter. No C4 namespace, layout or persisted panel state ever holds a Kalshi datum, such as a selected event or market key, a label or a quote.)*
- **Layout:**
  - Toolbar: venue `Segmented`, theme `Select`, a search `TextInput` (debounced 400 ms, ≤ 128 chars), structure filter and freshness.
  - Board: the shared Perspective engine, ≤ 500 rows, refreshed at `board_ttl` (default 30 s, minimum 15 s, never faster) and paused while hidden. Columns: event, venue, structure, leading outcome, probability (`basis` glyph M/L/—), Δ24h, spread, 24h volume (native unit in the header), closes, flags.
  - Detail pane:
    - outcomes `DataTable`;
    - history (Lightweight Charts, `attributionLogo: false`, gaps unfilled);
    - ladder histogram (uPlot) with an "adjusted" badge;
    - decision bars with E[Δ] and the date-proxy flag;
    - rules and settlement sources as plain text. URLs are opened only through C5 `openExternalUrl` with a confirm.
  - Compare tab: user-created links. A link is created from two selected outcomes, so each side stores the `venue`, `eventKey` and `marketKey` it was selected from (§4.3.6). The tab shows each pair's `status`. *(Amendment A1: a link with a Kalshi side is kept in memory for the session only and marked "Not saved: Kalshi data is never stored"; it is never written to `pred.links`.)*
- **Live strip.** The selected outcome subscribes to `prediction:book:<venue>:<book_symbol>` and `prediction:trade:<venue>:<book_symbol>` (SPEC-0007). It shows best bid and ask, the spread and the displayed probability, using a TS port of `displayed_probability` that must pass `prediction_vectors.json`. Unsubscribe happens on deselect or unmount. When the topic is absent or stale, the strip shows the stream state and never fabricates a quote.
- **Fixed banners:** "Prices are traders' implied probabilities, not forecasts. They include spread, fees and risk premium." and "Source: Kalshi" / "Source: Polymarket" per row group.
- **Venue states.** `OptInRequired` renders "Kalshi is off. Its developer agreement limits API use to members' own trading. Enable it in Settings → Providers after reading the terms." Settings is the host's opt-in UI (X-26 of SPEC-0028). The widget never grants.
- **No export, by construction:** no `setExportHandler`, no `navigator.clipboard`, no "Copy", no drag-out, and Perspective's export and copy plugins are disabled (Kalshi `export_class = forbidden`; Polymarket §4.2).
- **Kalshi panels (Amendment A1).** A `KALSHI` panel, and a `PRED` panel with the Kalshi venue enabled, show Kalshi data live with its freshness badge and nothing else. The widget never registers an export handler, so the shell's Export action stays disabled (SPEC-0020 §4.6: Export is enabled only when a handler is registered). The board, detail and live regions put no Kalshi value on a `copy`, `cut` or `dragstart` event. No Kalshi value is included in a shared or exported workspace or layout. The widget writes no Kalshi value to C4, `localStorage`, `sessionStorage` or IndexedDB.
- **Regions:** `toolbar`, `banner`, `board`, `detail`, `live`, `compare`.

### 4.8 Rule mapping summary

| Rule | How this Spec meets it |
|---|---|
| D1 | Prediction keys are venue-native, as in SPEC-0011 and SPEC-0007 (`prediction:book:kalshi:<TICKER>` with the ticker upper-case as returned; `prediction:book:polymarket:<token>`). Board identity is `(venue, event_key)` and `(venue, market_key)`, with Polymarket aliases kept but never used as keys: the event alias is `slug` (part `event`, column `slug`; the Gamma event `id` is already `event_key`) and the market alias is `conditionId` (part `outcomes`, column `condition_id`, one per market). Kalshi has neither alias. Option underlyings arrive as FIGIs. Bare tickers never reach an op (C5). |
| D2 | Widgets are read-only subscribers. The only producer of live books is SPEC-0007. |
| D3 | Positioning results are never persisted, and `provenance.known_at_ns` is the max of the input `known_at`. The host checks a date-only OI date against the start of the next day in the venue zone, or against `D+1 12:00Z` when the zone is unknown (§4.2.5). Prediction snapshots: `known_at = captured_at`, where `captured_at` is read after the last response body of the refresh (§4.5.5); `vintage_id = fetch_id` (unique per fetch: it hashes `captured_at_ns`); never persisted. For board, event and compare, an `as_of` more than 120 s from the host clock is refused (a liveness check), and the result is stamped "as of capture": `meta.as_of_utc = max(asOfUtc, captured_at)`, so no value is presented as known before it was captured (§4.6.2). History (§4.6.3): Kalshi points are stamped at the inclusive `end_period_ts`; Polymarket's undocumented `t` is read as a bucket start, with a bucket never shorter than the returned spacing; `known_at = min(period end + 60 s, captured_at)`; points are filtered by `known_at ≤ asOf`. OPOS `result_id` hashes the resolved inputs, so two `asOf` values that select different snapshots give different ids (§4.6.1). Times are offset-aware only. |
| D5 | Badges per surface. The flags of §4.3.1 and §4.2.5. Multiplier verified or inferred. Sign hypothesis shown. "Implied, not a forecast". "Partial chain". |
| S3 / D4 | Every table travels as Arrow (SXA1, and SHP1 for X-3/X-4). Boards are capped at 500 events per op. |
| S5 | Keyless, with the URL and header assertions (§4.5.1). Logs carry no query text. |
| S6 | §4.1 classes, P6 rows, no export for prediction data, and a footer on OPOS exports. Kalshi data is on demand and in memory only, with no storage, recorder, export or sharing sink (Amendment A1). |

### 4.9 Cross-Spec Needs (routed by the Architect; none are executed here)

| Id | Target | Request | Needed for |
|---|---|---|---|
| **X-1** | SPEC-0007 | `kalshi` and `polymarket` manifests: `commercial_redistribution_allowed = false`, required by SPEC-0028 policy-gate rule 3 with P6. The recorder must **never record `kalshi`** topics (Developer Agreement §3.1 "storing"). *(Amendment A1: the recorder refuses venue `kalshi` and writes nothing for it, with a test; follow-up tracked in issue #45 as a SPEC-0007 amendment; this Spec does not edit SPEC-0007.)* Kalshi streaming must sit behind the same opt-in gate. The Kalshi cents "/100" WebSocket mapping must be reconciled with the REST `_dollars` fields (inventory §19 item 8). | P6 green; legal |
| **X-2** | SPEC-0022 (schema amendment) | Add nullable columns to `option_chain_snapshots`: `open_interest_as_of: Date32`, `contract_multiplier: Float64`, `multiplier_source: Utf8` (`exchange_spec`\|`instrument_master`\|`provider`\|`inferred`), `last_trade_ts_ns: Int64`, `currency: Utf8`. Writers (XS-7, XS-8) fill them. | OI date, stale premium and verified multiplier; until then the §4.2 fallbacks apply |
| **X-3** | SPEC-0026 | Under `#[cfg(sentinel_has_prediction)]` (host `build.rs` probe of `../sentinel-providers/src/prediction/mod.rs`), build `PredictionService` and expose the SHP1 request ops `pred.board.v1`, `pred.event.v1` and `pred.history.v1` (Desktop role only), with Arrow payloads from §4.4. Forward the SPEC-0028 opt-in grant and revocation. | Live PRED |
| **X-4** | SPEC-0006 desktop host-bridge follow-up | Implement `PredictionSource` over SHP1 and chain `.with_prediction(bridge)` onto `AnalyticsHostContext::new(…)` at the construction site that P4 rewrote. | Live PRED |
| **X-5** | SPEC-0021 (optional) | `CENB` (Fed) may read `xa.pred.event.v1` decision odds instead of raw books. It must honour the Kalshi gate in any case. | consistency |
| **X-6** | SPEC-0014 | Register no MCP tool over `xa.pred.*`. Kalshi has `ai_exposure = never`, and Polymarket is `never` pending review (P6). | legal |
| **X-7** | SPEC-0031 | Expose official FOMC and Copom meeting instants as a dataset readable by host ops, to replace `DateProxy`. | decision odds date |
| **X-8** | SPEC-0030 | Expose a DI1 zero curve reader, so a later `opos-2` can interpolate `r` per expiry. | B3 rate fidelity |

---

## 5. Performance & RAM Budget

All gates are measured in release mode by `#[ignore]` tests in `crates/sentinel-core/tests/analytics_spec0036_perf.rs`, over seeded synthetic inputs. Each case gets 20 warm-up and 200 timed runs, and p95 is recorded. Regressions of more than +10 % against the recorded handoff numbers fail review.

| Path | Fixture | Ceiling |
|---|---|---|
| `resolve_series` + `analyze` (IV solve, gamma, 241-point profile, flip, walls, max pain, neighbours) | 5,000 series, 8 expiries | p95 **≤ 40 ms**, single thread |
| same | 20,000 series, 20 expiries | p95 **≤ 160 ms**; peak extra heap **≤ 16 MiB** (counted by a test allocator wrapper) |
| `bsm_gamma` | 1,000,000 calls | **≤ 60 ns** mean per call |
| board kernels (classify, display, flags, rank) | 2,000 events × 10 markets | p95 **≤ 15 ms** |
| `ladder` | 100 strikes | p95 **≤ 50 µs** |
| `parse_bucket` | 1,000 labels | p95 **≤ 2 ms** total |
| providers parse (`sonic-rs` + map) | synthetic Kalshi `/events` page (200 events × 10 markets); Polymarket keyset page (100 events × 8 markets) | p95 **≤ 8 ms** each (`prediction::perf`, `#[ignore]`, release) |
| providers cache | any workload | **≤ 32 MiB** (`cache_budget_bytes`, asserted by byte accounting) |
| `SXA1` payloads | `OPOS` 20,000 series; board 500 events | **≤ 2 MiB** and **≤ 1 MiB**, asserted by the host tests `sxa1_payload_ceiling` in `analytics::positioning` and `analytics::prediction` (run by the §6 `cargo test -p sentinel-desktop` lines) |
| Widgets: main-thread work | `OPOS` tab switch; board refresh of 500 rows | p95 **≤ 8.33 ms**, asserted by vitest `apps/desktop/src/widgets/{positioning,predictions}/__tests__/perf.test.ts` (run by `npm --prefix apps/desktop run test`) |
| Widgets: frames | same | frame p95 **< 16.67 ms**: a manual Edge performance trace on the demo hub, recorded in the handoff `perf_notes` (not a CI gate; the SPEC-0020 practice) |
| Lazy chunks (excluding shared libraries) | each pack | **≤ 60 KB gz**: the gzip sizes that `npm --prefix apps/desktop run build` prints for each pack chunk, copied into the handoff `perf_notes` |
| Upstream request budget | board refresh of one theme, both venues | Formula: Kalshi `min(Σ_{s ∈ allowlist} pages_s, 10)` + Polymarket `min(pages, 10)` + `1` when the theme's tag slug is not cached (0 when cached); no other request. Upper bound **≤ 21** cold and **≤ 20** warm. Exact counts on the `ScriptedTransport` fixtures of §7 (Throttling and budget). |
| Upstream request budget | `xa.pred.compare.v1` | Exactly one event request (Kalshi `GET /events/{event_ticker}` or Gamma `GET /events/{id}`) per distinct `(venue, eventKey)` whose event is not fresh in the event cache, and no other request. Upper bound **≤ 100** (50 links × 2 sides). Kalshi sides without the grant make 0 requests. |

---

## 6. Deterministic Verification Commands

Run from the worktree root. Paste the literal outputs into `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`) and the PR. Every test is offline: synthetic fixtures, `ScriptedTransport` or loopback, `FixedClock` (providers) or `dispatch_at` with a fixed `now` (host, §4.6), and zero live network calls in CI.

```bash
# M1 and M2
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-core --test analytics_positioning
cargo test -p sentinel-core --test analytics_prediction
cargo test --release -p sentinel-core --test analytics_spec0036_perf -- --ignored
cargo test -p sentinel-providers prediction::
cargo test --release -p sentinel-providers prediction::perf -- --ignored
cargo test --workspace
cargo deny check
python3 tools/check_deps.py
python3 -c "import pathlib, re; roots=[pathlib.Path('crates/sentinel-core/src/analytics/positioning'), pathlib.Path('crates/sentinel-core/src/analytics/prediction')]; bad=[str(p) for r in roots for p in r.rglob('*.rs') if re.search(r'\.unwrap\(\)|\.expect\(|println!|dbg!|todo!|unimplemented!|std::fs|std::net|std::time::SystemTime|rand::|regex::|unicode_normalization', p.read_text(encoding='utf-8').split('#[cfg(test)]')[0])]; assert not bad, f'SPEC0036_CORE_PURITY:{bad}'; print('SPEC0036_CORE_PURITY_OK')"
python3 -c "import pathlib, re; r=pathlib.Path('crates/sentinel-providers/src/prediction'); bad=[str(p) for p in r.rglob('*.rs') if re.search(r'std::fs|tokio::fs|File::create|OpenOptions|sentinel_storage|stream::recorder|RecorderHandle|DataHubSink|\.unwrap\(\)|\.expect\(|println!|dbg!|Authorization|api_key|apikey', p.read_text(encoding='utf-8').split('#[cfg(test)]')[0])]; assert not bad, f'SPEC0036_PRED_NO_PERSIST_NO_AUTH:{bad}'; print('SPEC0036_PRED_NO_PERSIST_NO_AUTH_OK')"
python3 -c "import pathlib; r=pathlib.Path('crates/sentinel-providers/src/prediction/fixtures'); fs=[p for p in r.rglob('*') if p.is_file()]; m=r/'FIXTURES.md'; assert m.exists(), 'missing FIXTURES.md'; assert 'synthetic' in m.read_text(encoding='utf-8').lower(); undeclared=[p.name for p in fs if p.name!='FIXTURES.md' and p.name not in m.read_text(encoding='utf-8')]; assert not undeclared, f'UNDECLARED_FIXTURES:{undeclared}'; print('SPEC0036_FIXTURES_DECLARED_OK', len(fs))"
# M2 only
cargo test -p sentinel-desktop analytics::positioning
cargo test -p sentinel-desktop analytics::prediction
python3 -c "import pathlib, re; r=pathlib.Path('apps/desktop/src-tauri/src/analytics/prediction'); bad=[str(p) for p in r.rglob('*.rs') if re.search(r'\bctx\.(analytical|state)\b|sentinel_storage|std::fs|tokio::fs|File::create|OpenOptions|stream::recorder|RecorderHandle|DataHubSink', p.read_text(encoding='utf-8').split('#[cfg(test)]')[0])]; assert not bad, f'SPEC0036_PRED_HOST_NO_STORAGE:{bad}'; print('SPEC0036_PRED_HOST_NO_STORAGE_OK')"  # Amendment A1
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[]; [bad.append(str(p)) for root in ['apps/desktop/src/widgets/positioning','apps/desktop/src/widgets/predictions'] for p in pathlib.Path(root).rglob('*') if p.is_file() and p.suffix in {'.ts','.css','.html'} and '__tests__' not in p.parts and 'fixtures' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(|\bconsole\.(log|debug|info)\s*\(|\bfetch\s*\(|XMLHttpRequest|new\s+WebSocket|EventSource|<table\b|bloomberg|\bbbg\b', p.read_text(encoding='utf-8'), re.I)]; assert not bad, f'SPEC0036_PACK_HYGIENE:{bad}'; print('SPEC0036_PACK_HYGIENE_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/positioning').rglob('*') if p.is_file() and p.suffix in {'.ts','.html'} and '__tests__' not in p.parts and re.search(r'\bGEX\b|Gamma Exposure™|SqueezeMetrics™', p.read_text(encoding='utf-8'))]; assert not bad, f'SPEC0036_NO_TRADEMARK:{bad}'; print('SPEC0036_NO_TRADEMARK_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/predictions').rglob('*') if p.is_file() and p.suffix=='.ts' and '__tests__' not in p.parts and re.search(r'setExportHandler|navigator\.clipboard|toBlob|download\s*=|localStorage|sessionStorage|indexedDB', p.read_text(encoding='utf-8'))]; assert not bad, f'SPEC0036_PRED_NO_EXPORT:{bad}'; print('SPEC0036_PRED_NO_EXPORT_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
git diff --name-only origin/main...HEAD
git diff -w --name-only origin/main...HEAD
```

**Visual capture (M2; local, Windows with Microsoft Edge, recorded, not a CI gate).** It uses the SPEC-0020 demo workspace and the same `shot` helper as SPEC-0022 §6:

```bash
npm --prefix apps/desktop run dev   # background; http://localhost:1420
OUT="$PWD/docs/screenshots/ui-2.0/spec-0036"
shot() { npx --prefix apps/desktop playwright screenshot --channel msedge --viewport-size "1920,1080" --wait-for-timeout 2500 "$1" "$OUT/$2-1920x1080.png"; }
A="http://localhost:1420/?demo=1&fn="
shot "${A}SYNA%20OPOS" opos-strike;  shot "${A}PRED" pred-board;  shot "${A}POLY" poly-board;  shot "${A}KALSHI" kalshi-optin
```

Until P5 lands, captures use the pack harness pattern of SPEC-0021 §6 (`__visual__/harness.html?w=<CODE>&freeze=1`). `SYNA` is a synthetic demo underlying.

---

## 7. Binary Acceptance Criteria

**Formulas (core, offline; tolerances are relative unless stated):**
- [ ] `bsm_gamma(100, 100, 1.0, 0, 0, 0.20)` equals `1.984762737385059e-2` within `1e-12`. `bsm_gamma(100, 110, 0.5, 0.05, 0.02, 0.25)` equals `2.089620892581652e-2` within `1e-12`. `bsm_gamma(38.5, 40, 21/252, ln 1.149, 0, 0.32)` equals `1.089291891966856e-1` within `1e-12`. Non-finite, zero or negative inputs return `None`.
- [ ] **Synthetic chain A** (spot 100, T = 30/365, r = q = 0, σ = 0.25 on every series, M = 100; calls OI {90: 1000, 100: 3000, 110: 2000}; puts OI {90: 4000, 100: 2500, 110: 500}) under `PaperConvention`:
  - per-1 % notional: call 100 = `1.6687767721e6`, put 90 = `−7.1649150379e5`;
  - net = `1.0222941272e5`; gross = `4.5574860928e6` (each within `1e-9`);
  - `call_wall = 100`, `put_wall = 100`;
  - exactly one root, with `|flip − 99.4353380126| ≤ 2e-4`;
  - under `Inverse`, the same flip level and a net of opposite sign;
  - under `Unknown`, net, profile and flip are null and gross is unchanged.
- [ ] **Flip parameters (§4.2.6):** `analyze` with `flip_range = 0.04` returns `Err(AnalyticsError::InvalidParameter { name, reason })` with `name == "flip_range"` and `reason == "out_of_range"`; with `flip_step = f64::NAN` it returns `name == "flip_step"`, `reason == "non_finite"`; `flip_range = 0.05` and `flip_range = 0.50` (with the default step) return `Ok`.
- [ ] **Max pain on chain A:** payouts {90: 3,500,000; 100: 1,500,000; 110: 5,000,000}, so `max_pain = 100`. A tie fixture resolves to the strike nearest spot, then the lower strike. A one-sided fixture gives `null` with `one_sided_oi`. Two expiries are never aggregated.
- [ ] **Edge-case fixtures:**
  - missing OI is excluded and counted, never treated as zero;
  - an all-invalid chain gives null totals;
  - `DU = 0` gives `NonPositiveTime`;
  - a stale premium is excluded under `Exclude` and kept with a flag under `Include`;
  - an unknown multiplier gives `MultiplierUnknown`;
  - totals are identical with and without a display strike filter;
  - a stale-premium fixture with `stale_cutoff_ns = C` marks a series with `last_trade_ts_ns = C − 1` stale and one with `last_trade_ts_ns = C` not stale.
  
  (The OI-date and D3 checks are host tests; see M2 below.)
- [ ] **B3 day count:** `t_years` for snapshot 2025-04-14 and expiry 2025-04-25 equals `Anbima::business_days(2025-04-15, 2025-04-26)/252` exactly. Expiry-day snapshots give 0.
- [ ] **Displayed probability** (all in `prediction_vectors.json`):
  - bid 0.40 / ask 0.48 gives `Mid` 0.44;
  - 0.40 / 0.50 gives `Mid` 0.45 (exact boundary);
  - 0.40 / 0.51 with last 0.47 gives `Last` 0.47 with `WideSpread`;
  - 0.40 / 0.51 with no trade gives `Undefined`;
  - no bid, ask 0.30, last 0.22 gives `Last`;
  - Kalshi `"0.0000"` / `"1.0000"` never traded gives `Undefined`;
  - Polymarket last 0.5 with `volumeNum = 0` gives `Undefined` with `PlaceholderLast`.
  
  No case returns 0.5 by default.
- [ ] **Kalshi decimals** `"0.123456"` and `"0.12"` parse to exactly `Micros(123456)` and `Micros(120000)`. `"10.00"` contracts parse to `Contracts { centi: 1000 }`.
- [ ] **Ladder** (Above; strikes 2.0…4.5 step 0.5; raw S = [0.92, 0.70, 0.74, 0.41, 0.15, 0.03]):
  - fit = [0.92, 0.72, 0.72, 0.41, 0.15, 0.03], `adjusted = true`;
  - buckets = [0.08, 0.20, 0.00, 0.31, 0.26, 0.12, 0.03] (within `1e-12`), summing to 1;
  - median `Value(3.3548387097)`; mean `3.2250000000`; mode = bucket (3.0, 3.5];
  - a `Below` ladder uses `1 − p`;
  - a tail mass > 0.10 gives mean `None`;
  - fewer than 2 points gives `InsufficientData`.
- [ ] **Decision odds** (labels and displayed `p`: `"Hold"` 0.62, `"Cut 25 bp"` 0.30, `"50+ bps decrease"` 0.05, `"Hike 25 bp"` 0.02):
  - `parse_bucket("50+ bps decrease") == Mapped { Cut, 50, open_ended: true }` (tokens `[Num "50", Sym "+", Word "bps", Word "decrease"]`);
  - every bucket is mapped, so `unmapped_mass = 0`;
  - π(Hold) = 0.62/0.99 = `0.6262626263` (within `1e-9`);
  - `expected_change_bps` = (−25·0.30 − 50·0.05 + 25·0.02)/0.99 = `−9.595959596` (within `1e-9`);
  - `open_bucket_bound = true`.
  
  Every grammar vector of §4.3.6 and every fold and token vector of §4.3.7 passes. Labels `"Cut"` (no size), `"Hold 25bps"`, `"Cut or hike 25bps"` and `"Threshold"` are `Unmapped`. An unmapped mass > 0.05 gives E[Δ] `None`. `SPEC0036_CORE_PURITY_OK` shows that no regex crate is used in core.
- [ ] **Compare:** A bid 0.55 / ask 0.58 and B (`Inverse`) bid 0.40 / ask 0.43 give `delta_p = −0.02` and `quote_gap = −0.01`, each within `1e-12` **absolute**, and `overlap = true`. `rules_differ = true` unless the rule texts are identical.
- [ ] **Classification:** `MECNET` gives `MutuallyExclusive { exactly_one: false }`; `negRisk` gives `{ exactly_one: true }`; a Kalshi all-`greater` event with ≥ 2 floors gives `CumulativeLadder { Above }`; mixed `between` gives `Independent`. The status mapping table of §4.3.4 is asserted entry by entry.

**Providers (offline, `ScriptedTransport` and synthetic fixtures only):**
- [ ] `src/prediction/fixtures/FIXTURES.md` declares every fixture synthetic (hand-written in the documented response shape, with fake tickers such as `KXSYNFED-26JAN` and fake token ids). No fixture contains a real vendor payload.
- [ ] **Pagination:** Kalshi follows `cursor` until it is empty, stops at 10 pages per refresh across all series of the theme, and deduplicates markets by `ticker`. Polymarket keyset follows `next_cursor` until it is omitted and stops at 10 pages. No captured keyset URL contains `active=`, `archived=`, `offset=`, `order=` or `ascending=`; every keyset URL contains `closed=false` and `limit=100`, and `tag_id=<n>` exactly once when the theme has a tag. An event fixture with event-level `archived: true`, and one whose markets all have `acceptingOrders: false` and `active: false`, are dropped from the board on the client. Candle and history requests are split at ≤ 5,000 periods (Kalshi) and ≤ 15 days (Polymarket), and every timestamp is sent in seconds.
- [ ] **Polymarket parsing** (synthetic fixtures, fake decimal ids):
  - malformed `outcomes` or `outcomePrices` (or different lengths) excludes that market only, with `MalformedOutcomes`, and the event is kept;
  - `version: "v2"` with **both** `positionIds = ["111","222"]` and `clobTokenIds = "[\"333\",\"444\"]"`, outcomes `["Yes","No"]` → `book_symbol = "111"`, source `PositionIdV2`;
  - `version: "v1"` with both fields as above → `book_symbol = "333"`, source `ClobTokenIdV1`;
  - `version: "v2"` with `clobTokenIds: null` → `PositionIdV2`, and no `MalformedOutcomes` flag;
  - outcomes `["No","Yes"]`, `version: "v2"` → `book_symbol = "222"` and flag `QuoteSideUnverified` (Gamma quote not used, `basis = undefined`);
  - `version` null, `version: "v3"`, or a selected id `"0xabc"` → `book_symbol = None`, source `Missing`, flag `NoBookSymbol`, market kept;
  - outcomes `["Over","Under"]` → excluded with `UnsupportedOutcomes`, counted in `venues.detail`;
  - a `negRisk: true` event with `id = "7001"`, `slug = "syn-fed-dec"` and two markets whose `conditionId` are `"0xsyn01"` and `"0xsyn02"` → `event_key = "7001"`, `Event.slug = Some("syn-fed-dec")`, and `Market.condition_id` equal to `Some("0xsyn01")` and `Some("0xsyn02")` respectively; a market with `conditionId: ""` or no `conditionId` → `None`. Every Kalshi-parsed `Event.slug` and `Market.condition_id` is `None`;
  - `/book` and `/orderbook` are never requested by this module.
- [ ] **Kalshi gate:** with the `kalshi` registry row `fetch_mode = opt_in_download` and no grant, a board query makes **zero** Kalshi requests and returns `VenueStatus::OptInRequired`, while Polymarket rows are still returned. After grant and then revoke, the Kalshi cache is empty and the next call makes zero Kalshi requests.
- [ ] **Throttling and budget:** a 429 with no `Retry-After` follows the backoff path, with bounded retries. The Kalshi reset parser maps `"1.250"` to 1.25 s and `"2"` to 2 s, and rejects `"-1"` and `"abc"` (backoff path). A CLOB error with `retry_after_seconds: 3` waits ≥ 3 s under paused time. Request counts on `ScriptedTransport`, with the test theme table injected through `with_themes` (§4.5.4; independent of `THEMES_V1`), theme `FedUsRates`, Kalshi granted:
  - fixture `budget_normal`: `KXFEDDECISION` scripted as 2 pages, `KXFED` as 1 page; `/tags/slug/fed-rates` returns id `"9001"`; keyset scripted as 3 pages. Cold refresh = **exactly 7** requests (3 Kalshi `/events`, 1 tag, 3 keyset); a second refresh after `board_ttl` = **exactly 6** (tag cached);
  - fixture `budget_cap`: `KXFEDDECISION` scripted as 12 pages, keyset as 12 pages, tag cached. Refresh = **exactly 20** requests (10 + 10), `KXFED` is never requested, and both venues' `detail` contains `truncated`;
  - no `/series` request occurs during any board refresh;
  - fixture `event_cache`: `event()` for one Kalshi and two Polymarket events makes **exactly 3** requests (`GET /events/{event_ticker}` once, Gamma `GET /events/{id}` twice); the same three calls again within `event_ttl` make **0**. With Kalshi not granted, the Kalshi `event()` call returns `Err(PortError::OptInRequired(Venue::Kalshi))` and makes **0** Kalshi requests (the compare gate; §4.6.2 Compare resolution).
- [ ] **No credentials:** no captured request URL matches `(?i)key=|token=|signature|apikey|auth`, no request has an `Authorization` header, and a `tracing` capture contains no query text or response body.
- [ ] **No persistence:** `SPEC0036_PRED_NO_PERSIST_NO_AUTH_OK` is printed. The cache stays within `cache_budget_bytes` under a 10,000-query LRU churn test.
- [ ] **Kalshi memory only (Amendment A1, providers):** with Kalshi granted and `ScriptedTransport` fixtures whose tickers, labels and rules text carry the synthetic marker `a1-kalshi-canary`, a board, an event and a history call leave no file in the test's temp working directory that contains the marker, and a `tracing` capture of the whole run contains no marker. Dropping the `PredictionService` and building a new one makes the next Kalshi call a cache miss (one upstream request), so no Kalshi entry outlives the service.
- [ ] **Time parsing:** an RFC 3339 time without an offset gives `UnparsedTime` and `None`. `fetch_id` is deterministic under `FixedClock`, equals the SHA-256 hex of the §4.5.5 canonical string for a board and an event fixture, and both venues of one board refresh share one `captured_at_ns`.
- [ ] **Capture instant (§4.5.5):** with a test-local `Clock` that starts at `T0` and that the `ScriptedTransport` advances by 1 s as each response body is read, a board refresh with 3 scripted responses (2 Kalshi `/events` pages and 1 keyset page; tag cached) has `captured_at_ns = (T0 + 3 s)·10⁹`, shared by both venues and hashed into `fetch_id`. An event refresh of 1 response has `captured_at_ns = (T0 + 1 s)·10⁹`. Neither equals `T0`, the instant before the first request.

**Host ops and widgets (M2):**
- [ ] With `AnalyticsHostContext.prediction = None`, every `xa.pred.*` op with valid arguments and `asOfUtc = now` returns `DatasetUnavailable { dataset: "prediction_source" }`. `xa.opos.positioning.v1` without the chain reader returns `DatasetUnavailable { dataset: "option_chain_snapshots" }`. Both widgets then render demo mode with the demo label. With `prediction = None` and `asOfUtc = now − 121 s`, `xa.pred.board.v1` returns the `asOfUtc` `InvalidArgument` (check order of §4.6).
- [ ] Through `dispatch_at` with `now = T0` (§4.6 clock seam), with a fake `PredictionSource`: `xa.pred.board.v1`, `xa.pred.event.v1` and `xa.pred.compare.v1` with `asOfUtc = T0 − 121 s` and with `asOfUtc = T0 + 121 s` each return `Err(IpcError::InvalidArgument { field, reason })` with `field == "asOfUtc"` and `reason == "prediction_as_of_must_be_now"`, and with `asOfUtc = T0 ± 120 s` they do not return `InvalidArgument`. `xa.pred.history.v1` with `asOfUtc = T0 + 121 s` returns `Err(IpcError::InvalidArgument { field, reason })` with `field == "asOfUtc"` and `reason == "prediction_as_of_in_future"`, and with `asOfUtc = T0 − 86 400 s` returns `Ok`. The serialized error of the first case equals `{"kind":"invalid_argument","detail":{"field":"asOfUtc","reason":"prediction_as_of_must_be_now"}}`.
- [ ] **As of capture (§4.6.2):** through `dispatch_at` with `now = T0` and a fake `PredictionSource` whose snapshots have `captured_at_ns = T0·10⁹`: `xa.pred.board.v1`, `xa.pred.event.v1` and `xa.pred.compare.v1` with `asOfUtc = T0 − 120 s` each emit `meta.as_of_utc = T0`, so the emitted as-of is ≥ every `captured_at_ns` in the result. The board's `venues.captured_at_ns`, the event's `event.captured_at_ns` and every `ok` pair's `pairs.captured_at_ns` equal `T0·10⁹`. With a cached snapshot captured at `T0 − 30 s` and `asOfUtc = T0 − 120 s`, `meta.as_of_utc = T0 − 30 s`. With `asOfUtc = T0 + 120 s`, `meta.as_of_utc = T0 + 120 s`. `xa.pred.history.v1` with `asOfUtc = T0 − 3600 s` emits `meta.as_of_utc = T0 − 3600 s`.
- [ ] `xa.opos.positioning.v1` with `flipRangePct = 60` returns `Err(IpcError::InvalidArgument { field, reason })` with `field == "flipRangePct"` and `reason == "out_of_range"`, and with `flipStepPct = 0.01` (fraction `0.0001`) returns `field == "flipStepPct"`, `reason == "out_of_range"` (host mapping of §4.2.6).
- [ ] **History arguments:** `xa.pred.history.v1` with `venue = "kalshi"` and no `seriesKey` returns `InvalidArgument { field: "seriesKey", reason: "required_for_kalshi" }`; with `venue = "polymarket"` and no `bookSymbol` it returns `field: "bookSymbol"`, `reason: "required_for_polymarket"`.
- [ ] **`PortError` mapping:** a fake `PredictionSource` that returns each `PortError` of the §4.6.2 table yields exactly the listed result for board, event, history and compare. No case yields a demo-mode kind.
- [ ] **Compare resolution:** links `[{a:{polymarket,"E1","M1"}, b:{polymarket,"E2","M2"}}, {a:{polymarket,"E1","M3"}, b:{kalshi,"KE","KM"}}, {a:{polymarket,"E1","M9"}, b:{polymarket,"E2","M2"}}]` on a fake source where `E1` holds `M1` and `M3`, `E2` holds `M2`, and Kalshi is not granted: the fake records exactly 3 `event()` calls (`E1`, `E2`, `KE`, in that order) and returns `Err(PortError::OptInRequired(Venue::Kalshi))` for `KE`; the `pairs` statuses are `ok`, `opt_in_required` and `market_not_found`; the numeric columns of rows 2 and 3 are null, and `pairs.captured_at_ns` is null on row 2 only. (Zero Kalshi HTTP requests is asserted at the providers level, in the `event_cache` fixture and the §5 compare budget, where the `PredictionService` gate applies.)
- [ ] **OPOS warnings (host):** a chain fixture with `source_provider = "brapi"`, snapshot date `D = 2024-03-28`, no rate or dividend argument, and a qualifying `bcb.sgs.4389` row. Every row is European, has a fresh `last_trade_ts_ns`, `open_interest_as_of = 2024-03-28` and `known_at = 2024-03-29T03:00:00Z`, except: one American series; one series without `last_trade_ts_ns`; one OI row without `open_interest_as_of`; one OI row with `known_at = 2024-03-29T02:59:59Z`. `meta.warnings` equals, in order, `["dividend_yield_assumed_zero", "american_as_european=1", "staleness_unknown=1", "oi_date_unknown=1", "known_at_suspect=1", "partial_chain"]`. The same fixture with that last row at `known_at = 2024-03-29T03:00:00Z` drops `known_at_suspect=1`. The D3 bound helper passes the three vectors of §4.2.5 (two SPEC-0028 vectors and the no-zone fallback). `oi_lagged` appears for a `Business252` lag of 2 business days and not for 1.
- [ ] **OPOS arguments:** omitting every optional argument gives the same `result_id` as passing each default explicitly. `rateCc` with `rateSeriesId` returns `InvalidArgument { field: "rateCc", reason: "conflicts_with_rate_series" }`. An explicit `rateSeriesId` with no qualifying row returns `field: "rateSeriesId"`, `reason: "no_observation"`. A `bcb.sgs.4389` fixture with a preliminary row dated after the snapshot date and a non-preliminary row on the snapshot date uses the non-preliminary row.
- [ ] **History D3 vectors** (`FixedClock`, captured_at = `T0`): a Kalshi candle with `end_period_ts = T0 − 3600` gives `ts_ns = (T0 − 3600)·10⁹` and `known_at_ns = (T0 − 3540)·10⁹`; a Kalshi candle with `end_period_ts = T0 + 30` gives `known_at_ns = T0·10⁹`; a Polymarket point at fidelity 60 with `t = T0 − 7200` gives `known_at_ns = (T0 − 3540)·10⁹`; a Polymarket point with `t = T0 − 600` at fidelity 60 gives `known_at_ns = T0·10⁹` (each Polymarket point here comes in its own one-point response, so `bucket_secs = granularity_secs`). With `asOfUtc = T0 − 3540` exactly the first and third points are returned; with `asOfUtc = T0 − 3541` none is. **Coarser-than-requested spacing:** a Polymarket response at fidelity 5 (`granularity_secs = 300`) holding `t = T0 − 7200` and `t = T0 − 3600` (1-hour spacing) gives the first point `known_at_ns = (T0 − 3540)·10⁹` (bucket 3600 s, not `T0 − 6840`) and the last point `known_at_ns = T0·10⁹` (bucket 3600 s from the previous spacing, capped by `captured_at`); with `asOfUtc = T0 − 6840` neither point is returned.
- [ ] `xa.opos.positioning.v1` on chain A (an in-memory test reader whose rows have `source_provider = "deribit"`, `provided_iv = 0.25`, `contract_multiplier = 100` with `multiplier_verified = true`, expiry exactly 30 days after the snapshot, and `ivSource = "providedThenSolved"`, so that σ = 0.25, M = 100 and T = 30/365 hold exactly) produces all 9 parts with the schemas of §4.6.1, and the values asserted above. `provenance.result_id` equals the SHA-256 hex of the §4.6.1 preimage, changes when any of sign, expiries, stale policy, flip parameters, rate or multiplier changes, and is stable otherwise. **`asOf` and `result_id`:** a reader holding the chain A rows at two snapshots, `snapshot_ts = 2024-03-27T20:00:00Z` with `known_at = 2024-03-28T00:00:00Z` and `snapshot_ts = 2024-03-28T20:00:00Z` with `known_at = 2024-03-29T00:00:00Z`, and identical args with `snapshotUtc = 2024-03-29T00:00:00Z`: `asOf = 2024-03-28T12:00:00Z` selects the first snapshot and `asOf = 2024-03-29T12:00:00Z` selects the second, and their `result_id`s differ. `asOf = 2024-03-29T13:00:00Z` resolves the same inputs as `2024-03-29T12:00:00Z` and gives the same `result_id`.
- [ ] `SPEC0036_PACK_HYGIENE_OK`, `SPEC0036_NO_TRADEMARK_OK` and `SPEC0036_PRED_NO_EXPORT_OK` are printed. The `predictions` pack registers no export handler (asserted in a vitest with a fake Panel Host). The `OPOS` export includes the footer text of §4.7.1.
- [ ] **Kalshi never reaches a storage or recorder sink (Amendment A1, host and widget).** `SPEC0036_PRED_HOST_NO_STORAGE_OK` is printed. Host test `kalshi_never_reaches_storage`: through `dispatch_at`, with a fake `PredictionSource` whose Kalshi events, markets, labels, rules and history points carry the marker `a1-kalshi-canary`, and an `AnalyticsHostContext` whose analytical and state stores are opened in a temp directory, the test runs `xa.pred.board.v1`, `xa.pred.event.v1`, `xa.pred.history.v1` and `xa.pred.compare.v1` (one link with a Kalshi side). Afterwards no file under the temp directory contains the marker, no state-store row contains it, and the `tracing` capture contains none. No recorder sink is reachable from this Spec's code: the scans `SPEC0036_PRED_NO_PERSIST_NO_AUTH_OK` and `SPEC0036_PRED_HOST_NO_STORAGE_OK` show that neither `src/prediction/**` nor the host sub-module names a storage, recorder or `DataHubSink` handle. The SPEC-0007 recorder's own refusal of `kalshi` is tested in SPEC-0007 (issue #45). Vitest `kalshi_no_storage`: the `KALSHI` preset is mounted with a fake Panel Host and a recording fake C4 `userState`. The test selects a Kalshi outcome, opens its detail and creates a Kalshi–Polymarket link. Then no `userState.put` value contains a Kalshi key, label or the marker; `pred.links` holds no Kalshi side; and `localStorage`, `sessionStorage` and `indexedDB` are never called (spied). A Polymarket–Polymarket link is still written to `pred.links` (R5).
- [ ] **Kalshi export actions are disabled (Amendment A1).** Vitest `kalshi_export_disabled`, with a fake Panel Host, for the `KALSHI` preset and for `PRED` with the Kalshi venue enabled and Kalshi rows on screen: `setExportHandler` is never called with a handler, so the shell's Export action stays disabled. Dispatching `copy`, `cut` and `dragstart` events on the `board`, `detail` and `live` regions leaves the event's `clipboardData` or `dataTransfer` without any Kalshi value. The Perspective viewer config lists no export or copy plugin. The serialized layout and workspace (SPEC-0020 `toPersisted`) of a page holding that panel contain no Kalshi value.
- [ ] Vitest: the TS `displayedProbability` port passes every case of `prediction_vectors.json`. The live strip never shows a probability when the book topic is absent or `Stale`. The `PRED`, `POLY` and `KALSHI` registrations mount the same widget with the stated venue presets.
- [ ] The §5 gates pass, with literal numbers in the handoff.

**Process:**
- [ ] Every command in Section 6 exits with code `0`, and the literal outputs are recorded in the handoff artifact.
- [ ] `git diff --name-only origin/main...HEAD` contains zero files outside Section 2 for the milestone being merged.
- [ ] Zero unrelated auto-formatter churn: `git diff -w --name-only origin/main...HEAD` lists the same files as `git diff --name-only origin/main...HEAD`.

---

## 8. Owner Questions (with recommendations)

- **Q1 — Enable Kalshi at all? (blocking for live Kalshi only).** The Developer Agreement v1.1 allows API use only to facilitate a Kalshi member's own trading, and forbids collecting, caching, aggregating or storing otherwise. *Recommendation:* build and test the code path on synthetic fixtures, but keep `kalshi` `opt_in_download` and `default_enabled = false`. Grant it only if you are a Kalshi member using it for your own trading, or you hold written authorization from Kalshi. Otherwise PRED is Polymarket-only, and the `KALSHI` code shows the opt-in statement. Two uses depend on the §3.1 exception ("except for purposes of facilitating your own trading on Kalshi") and need it explicitly: the in-memory caches, including the 24 h series catalogue of §4.5.4, which are "caching" and "aggregating"; and Kalshi pairs in compare (§4.3.6). §3.5 bars access "for any other benchmarking or competitive purposes" whether or not the user is a member, and a Kalshi-versus-Polymarket comparison is close to that use. *Recommendation for compare:* even with the grant, do not use Kalshi pairs until a legal review confirms that the own-trading exception covers them. *(Amendment A1, owner decision 2026-12-09: Kalshi data is never stored and is loaded on demand only. This settles the storage part of Q1. Whether Kalshi is enabled at all still goes through the opt-in grant, and the compare recommendation above stands.)*
- **Q2 — Default sign hypothesis and the "GEX" name.** *Recommendation:* default to the documented paper convention, with the permanent assumption statement. Never use "GEX" or "Gamma Exposure™" in the UI, because the white paper restricts use and the name is trademarked. The internal op name stays `xa.opos.*`.
- **Q3 — Catalog codes.** *Recommendation:* add `OPOS` and `PRED` in the next consolidated catalog amendment (P5), keeping `POLY` and `KALSHI` as venue presets. If you prefer no new codes, `PRED` can be dropped (the `POLY` and `KALSHI` presets suffice), but `OPOS` needs a code.
- **Q4 — B3 multiplier and OI unit.** *Recommendation:* keep the inferred default of 1.0 (OI counted in options on one share each) until X-2 provides a verified `contract_multiplier` from the instrument master. Show "inferred" until then. Verify against OC 007/2026-VPC and a B3 open-positions file before promoting `OPOS` to `Implemented` for B3.
- **Q5 — Board refresh cadence.** *Recommendation:* 30 s default and 15 s minimum. The board is a discovery surface, and the live strip covers the realtime need through SPEC-0007.
- **Q6 — Cross-venue blended decision odds.** *Recommendation:* none in v1. Show the venues side by side with the per-bucket difference. Revisit only with a published methodology.
- **Q7 — Future nonprofit open-source release.** *Recommendation:* release client code only, never datasets, cached snapshots or fixtures derived from real responses. The fixtures here are synthetic, so they can ship. Before release, get legal review of Kalshi §6.4 (public statements about the Kalshi API need written approval) and Polymarket §4.2 ("market data distributor"). Note ODbL share-alike for any published SGS-derived database.
- **Q8 — Polymarket AI exposure.** *Recommendation:* `never` until the ToS AI and data clauses are reviewed (P6 records it as `unverified`). The SPEC-0018 assistant then cannot read the board.

---

## Appendix A — Sources checked (accessed 2026-12-07)

| Source | Facts confirmed |
|---|---|
| https://kalshi-public-docs.s3.amazonaws.com/Kalshi-Developer-Agreement.pdf (v1.1, full text read) | §1 acceptance by use; §3 member's own trading only; §3.1 no collect, cache, aggregate or store, and no sharing; §3.5 no benchmarking or competitive use; §3.7 no sublicensing; §4.1.1 membership required; §4.3 exponential backoff, bounded retries; §6.4 public statements need approval |
| https://docs.kalshi.com/getting_started/rate_limits.md | Basic 200 read / 100 write tokens per second; most requests cost 10 tokens; 429 body `too_many_requests`, headers `X-RateLimit-{Limit,Remaining,Reset,Cost}`, no `Retry-After`, no cooldown; `X-RateLimit-Reset` is "Seconds, to the millisecond, until the bucket is full again"; "Publicly cacheable responses (`Cache-Control: public`), which include most market data, carry none of these headers"; unauthenticated limits "separate" and unpublished |
| https://docs.kalshi.com/api-reference/market/get-markets.md | servers (production, shared, demo); `limit` 0–1000, default 100; cursor semantics; `status` filter values versus response values; the `*_dollars` and `*_fp` fields; `strike_type` enum; `floor_strike`/`cap_strike`; deprecated `title`, `subtitle`, `no_sub_title`; responses cached, may lag by seconds; deduplicate by `ticker` |
| https://docs.kalshi.com/api-reference/events/get-events.md | `limit` 1–200; `with_nested_markets`; `collateral_return_type` `MECNET`/`DIRECNET`; `mutually_exclusive` means "at most one" market resolves Yes; event `category` deprecated; `strike_date` and `strike_period` exclusive; `settlement_sources`; `last_updated_ts` |
| https://docs.kalshi.com/api-reference/market/get-market-candlesticks.md | path; `period_interval` ∈ {1, 60, 1440}; ≤ 5,000 periods; seconds only; `price` OHLC nullable with no trade; `yes_bid`/`yes_ask` OHLC; `end_period_ts` = "Unix timestamp for the inclusive end of the candlestick period"; `start_ts`/`end_ts` both select candles by their ending time; "The most recent candlesticks can be a few seconds behind" |
| https://docs.polymarket.com/api-reference/rate-limits.md | Gamma `/events` 500, `/markets` 300, listing 900, `/tags` 200, `/public-search` 350 per 10 s; CLOB `/book` 1,500, `/prices-history` 1,000 per 10 s; throttled (delayed or queued), IP-based, Cloudflare, sliding windows |
| https://docs.polymarket.com/concepts/prices-orderbook.md | displayed price = midpoint, or last trade when the spread is wider than $0.10; price represents probability |
| https://docs.polymarket.com/concepts/markets-events.md | event and market hierarchy; one Yes and one No token; the negative-risk group has exactly one Yes; CLOB trading only when `enableOrderBook` |
| https://docs.polymarket.com/api-reference/markets/get-market-by-id.md | Market field types (`volume`/`liquidity` are strings, `*Num` are numbers, `outcomes`/`outcomePrices`/`clobTokenIds` are strings, `positionIds` is an array; `version` is a nullable string); `negRiskOther`; `restricted` |
| https://docs.polymarket.com/api-reference/events/list-events.md | `security: []`; filters; `closed` `true`/`false`/`any`, invalid gives 422; Event field types including `negRisk`, `openInterest` |
| https://docs.polymarket.com/api-reference/markets/get-prices-history.md | `market` (asset id) required; `startTs`, `endTs`, `interval` enum, `fidelity` in minutes (default 1); `history[{t,p}]`; `t` is given only as `uint32` and `p` only as `float`, with **no stated meaning** for `t` (hence the bucket-start reading of §4.6.3); **no maximum span** for `startTs`/`endTs` (so the ≤ 15-day chunk of §4.5.3 is a Sentinel decision); error `retry_after_seconds` |
| https://docs.polymarket.com/api-reference/events/list-events-keyset-pagination.md | `/events/keyset` query parameters: `limit` 1–100 (default 20), `order`, `ascending`, `after_cursor`, `offset` ("Not allowed. Returns 422"), `closed` (boolean or `any`), `tag_id` (integer array), `tag_slug`, others; **no `active` or `archived` query parameters**; response `next_cursor`, omitted on the last page |
| https://docs.polymarket.com/api-reference/tags/get-tag-by-slug.md | `GET /tags/slug/{slug}`; `Tag.id` is a string; `404` when not found |
| https://docs.polymarket.com/migrate/polymarket-v2/api-integrations.md | "Choose the ID field by `version`, even when both fields are present": `"v2"` → `positionIds` (array of decimal strings), `"v1"` → `clobTokenIds` (JSON-encoded array of decimal strings); select the id at the intended outcome's index after decoding `outcomes`; reject missing or unsupported versions, unmatched outcomes and missing or non-decimal ids. It does not say whether `clobTokenIds` is null on v2 markets. |
| https://polymarket.com/tos | §5.1 licence wording; §4.2 scraping, robots and "manual process to monitor or copy" bans; §4.2 "Data" definition (raw, derived, aggregated or anonymized; including through an API); access restriction for Capital Market Clients and market data distributors; resale, sublicensing and redistribution of the Data barred only "to any Capital Market Client or market data distributor, unless otherwise agreed to in writing by us"; no attribution clause |
| https://squeezemetrics.com/download/white_paper.pdf (SqueezeMetrics Research, "Gamma Exposure", March 2016, revised December 2017; text extracted with `pdftotext -layout`) | Assumptions 1–4 (delta-hedgers on every trade; investors sell calls that market-makers buy; investors buy puts that market-makers sell; market-makers hedge exactly to delta), the per-contract forms `Γ · OI · 100` (calls) and `Γ · OI · (−100)` (puts), and the sign interpretation (positive dampens volatility, negative magnifies it) are all confirmed in the PDF text. Basis of the `PaperConvention` row of §4.2.4. Use-restriction notice noted in §4.1. |
| https://spotgamma.com/what-is-gex-gamma-exposure/ | "Dollar GEX per 1% move = Γ × modeled dealer position × contract multiplier × spot² × 0.01"; per-$1 and per-1 % are not interchangeable; the sign is estimated unless participant-side data exists |
| https://optionalpha.com/learn/max-pain-options | OI-weighted intrinsic value summed per candidate settlement. Its calculation steps and its "How to calculate max pain?" FAQ say the strike with the **highest** value is the max pain point; its headline definition (most options expire worthless) and its worked example ("$100 strike since it results in the lowest total intrinsic value") imply the **minimum**, which this Spec uses. The page presents max pain as a "theory"; the "Not a forecast" caveat of §4.2.8 is a Sentinel decision, not a claim of the page. |
| https://www.b3.com.br/pt_br/produtos-e-servicos/negociacao/renda-variavel/opcoes-sobre-acoes.htm | contract size "Quantidade de Ativos-objeto da opção"; premium per unit or lot by quotation factor; European or American; expiry on the 3rd Friday (or the prior session); automatic exercise |
| https://www.cboe.com/exchange-traded-stock/equity-options-spec | "Generally, 100 shares" |

## Appendix B — Inventory leads resolved

| Inventory item | Resolution in this Spec |
|---|---|
| §18.1 B3 multiplier and quote factor | §4.2.3: inferred default and X-2 column; Q4 |
| §18.2 `openInterestDate` and publication time | X-2 `open_interest_as_of`; host D3 check with the `SOURCE_PROVIDERS` venue zones (§4.2.2, §4.2.5) |
| §18.3 aggregator IV convention | Provided IV used only when its convention matches (Deribit); B3 is always solved (§4.2.4) |
| §18.4 SGS 4389 / 432 | Default 4389 with `ln(1+x)`; its meaning is settled by SPEC-0028 Amendment A2 ("CDI annualized base 252, % a.a."), and forward-filled preliminary rows are never read (§4.2.2); DI1 is X-8 |
| §18.5 series code rules | Not used: identity comes from FIGI rows; codes are never parsed |
| §18.6 flip grid, range and root rule | §4.2.6 |
| §18.7 filters and liquidity groups | Display filters do not affect totals; expiry selection is an argument (§4.2.5) |
| §18.8 walls | §4.2.7 (gamma-notional walls; OI peaks separate) |
| §18.9 max-pain tie-break | §4.2.8 |
| §18.10 dollar unit label | Units in column names and UI (§4.2.4) |
| §18.11 versioned flip and walls | `MODEL_VERSION = "opos-1"` and `result_id` |
| §18.12 aggregator and B3 terms | §4.1 inherited class; Q7 |
| §18.13 "GEX" label | Q2; scan `SPEC0036_NO_TRADEMARK_OK` |
| §18.14 American series | `ChainRow.style`; host warning `american_as_european=<n>` (§4.2.4, §4.6.1) |
| §19.1 Developer Agreement | Read in full; opt-in, no persistence, no export (P6, X-1, Q1) |
| §19.2 unauthenticated limits | Unpublished; 5 req/s conservative (§4.5.2) |
| §19.3 tickers | Seeds verified at implementation; category-based discovery (§4.5.4) |
| §19.4 UTC `close_time` | Offset-aware parsing only; meeting date from SPEC-0031 (X-7) |
| §19.5 status mapping | §4.3.4 |
| §19.6 displayed-price rule | Polymarket rule applied to both venues (§4.3.2) |
| §19.7 null candles | Gaps, or quote mid flagged (§4.5.2) |
| §19.8 WebSocket cents format | X-1 to SPEC-0007 |
| §20.1 ToS §4.2 / §5.1 | Read; personal use, display-only (§4.1); Q7 |
| §20.2 V2 identifier | Confirmed against the official V2 migration guide: the id field is chosen by `version` (`v2` → `positionIds`, `v1` → decoded `clobTokenIds`) at the index of the `Yes` outcome; unsupported versions and non-decimal ids give `NoBookSymbol` (§4.5.3) |
| §20.3 `order=volume24hr` | Not used; sorted locally |
| §20.4 tags | Resolved at runtime via `/tags/slug/{slug}`, cached 24 h; seeds verified; the inventory's `/events` filter list (`active`, `archived`) belongs to the offset endpoint and is not sent to `/events/keyset` (§4.5.3) |
| §20.5 units and `oneDayPriceChange` | `unit_verified = false`; scale check (§4.3.2) |
| §20.6 `/book` order | Not called here (SPEC-0007) |
| §20.7 `interval` combinations | Explicit `startTs`/`endTs` chunks only (§4.5.3) |
| §20.8 title patterns | Never used |
| §21 board schema, highlight and order | §4.3.4, §4.6.2 |
| §21 monotonicity and tails | PAVA and the half-step tail convention (§4.3.5) |
| §21 decision buckets and cross-venue combination | §4.3.6 (whole-token grammar over the closed fold table of §4.3.7); Q6 |
| §19 / §20 history timestamps | Kalshi `end_period_ts` (inclusive end); Polymarket `t` read as a bucket start; `known_at = min(period end + 60 s, captured_at)` (§4.6.3) |

## Appendix C — Review log

| Round | Date | Outcome and changes |
|---|---|---|
| Rounds 1–2 | 2026-12-07 | Independent reviewers and the cross-spec critic. P6 now only overwrites fields of the existing `kalshi`/`polymarket` rows; the D3 open-interest bound is defined as the SPEC-0028 §4.4.7 rule; earlier findings applied in place. Three blocking findings remained. |
| Final round | 2026-12-07 | Fixes for the three residual blocking findings: (1) `IpcError` wire kinds are snake_case (`invalid_argument`), and the full SPEC-0006 attribute with `rename_all = "snake_case"` is quoted (§4.2.6, §4.6.2, §7). (2) Compare resolution: of the two offered options, the simpler option (a) was chosen. Each link side carries `eventKey`, the host resolves markets through `PredictionSource::event`, and the port gains no method. Added: a per-pair `status` column, the compare request budget (§5), the `event_cache` and compare-resolution criteria (§7), and a `PortError` → `IpcError` mapping table. The unused Gamma `/markets` limiter was removed. (3) OPOS warnings: `ChainRow` and `Series` gain `style: ExerciseStyle`. The OI-date and D3 checks move explicitly to the host (they need `known_at` and a zone; the kernel never sees `known_at`). The criterion moves to the M2 host tests. There is a closed `meta.warnings` vocabulary with `=<n>` counts, and a `SOURCE_PROVIDERS` table covers every writer (B3/brapi → `America/Sao_Paulo`, `deribit` → `UTC`, any other → D3 fallback `D+1 12:00Z`). The SPEC-0028 carve-out is renumbered **A4** (A3 is taken by PR #24). It is one joint amendment with SPEC-0033 PF-3 and SPEC-0034 P5, and the Protected-list extension now includes `macro_intl`, `macro_us` and `prediction`. Non-blocking notes applied: `stale_cutoff_ns` as a host-computed instant; required and default OPOS arguments; the rate row choice (latest non-preliminary, per SPEC-0028 A2, which also settles the meaning of SGS 4389); the per-snapshot `fetch_id`; the `theme` wire vocabulary; history missing-key errors; the `dispatch_at` clock seam and check order; measuring tests for the §5 gates; the 15-day chunk labelled a Sentinel decision; Kalshi limiter framing and fractional `X-RateLimit-Reset`; an absolute compare tolerance; a defined host chain-A fixture; the still-forming candle rule; Q1 covering §3.5 compare and the §3.1 caches; tests independent of `THEMES_V1`; ladder `leading_*` columns; the B3 citation aligned; Deribit IV marked "verify in XS-8"; P5 count deltas. Not applied (optional): replacing `/tags/slug` with keyset `tag_slug`. **Final-round follow-up (skeptic-confirmed findings):** (a) Compare resolution: the host calls `event()` for every distinct `(venue, eventKey)`, Kalshi included, and learns of a missing grant only from `Err(PortError::OptInRequired(Kalshi))`; the §7 criterion now expects 3 calls (`E1`, `E2`, `KE`), and zero Kalshi HTTP requests is asserted only at the providers level (§4.5.1, `event_cache`, §5). (b) `asOfUtc` for board, event and compare: the ±120 s window is a liveness check only; results are "as of capture", with `meta.as_of_utc = max(asOfUtc, captured_at)`, `venues.captured_at_ns`/`fetch_id` and `pairs.captured_at_ns` added, the §4.8 D3 row reworded, and a §7 "As of capture" vector. (c) `captured_at` is read after the last response body of the refresh, not at its start (§4.5.5, §4.5.2, §4.6.3), with a §7 stepping-clock criterion. (d) Polymarket `known_at` uses `bucket_secs = max(granularity_secs, observed spacing)`, with a §7 coarser-spacing vector. (e) OPOS `result_id` hashes a defined preimage of args and resolved inputs (snapshot, `known_at`, rate row, ΔOI previous snapshot), with a §7 case where two `asOf` values select different snapshots. The SPEC-0028 request stays the joint Amendment A4 (A3 = PR #24 carve-outs for `fundamentals_br`, `rates`, `official/econ_calendar`), giving `macro_intl`, `macro_us` and `prediction` the same treatment. |
| Approval pass | 2026-12-07 | Approval pass (2026-12-07): 0 skeptic-confirmed finding(s) fixed; status Approved by the Tech Lead. |
| Amendment A1 | 2026-12-09 | Owner decision: Kalshi data is never stored and is loaded on demand only (issue #45). Rules R1–R5, in-place notes, two §6 scan extensions and one new scan, and the §7 sink and export criteria. The SPEC-0007 recorder refusal is a cross-Spec follow-up, and SPEC-0007 is not edited here. |
