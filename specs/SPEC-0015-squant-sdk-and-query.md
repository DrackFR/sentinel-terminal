# SPEC-0015: SQuant SDK & SQQ (SQuant Query) — Point-in-Time Universes, Field Catalog, Screening, Time Series & Host Wiring

- **Spec ID:** `SPEC-0015`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 (Parallel — 3 Agents: SPEC-0012 ∥ SPEC-0014 ∥ SPEC-0015)` *(A1: delivered as milestones M1–M3, §8; M1 may start before SPEC-0009 merges)*
- **Model Routing (Implementer):** `Claude Opus 5.5`
- **Model Routing (Reviewer):** `Claude Opus 5.5 (clean context)`
- **Depends On:** `SPEC-0002`, `SPEC-0003`, `SPEC-0005`, `SPEC-0006`, `SPEC-0009`, `SPEC-0011` *(A1: M1 depends only on `SPEC-0002`/`SPEC-0003`/`SPEC-0006` contracts already on `main`; see §8)*
- **Target Subsystem(s):** `crates/sentinel-squant` (query compiler, field catalog, function registry, control plane, Wave 6 wiring, *(A2)* the `sentinel-squant-runtime` binary and its composition root `src/runtime/**`), `python/squant` (SDK), `apps/desktop/src-tauri/src/squant` (*(A2: an `SHP1` proxy; was "host composition"*), `apps/desktop/src/ipc/squant` (typed client) *(A1 path)*
- **Branch / Worktree Convention:** `feat/spec-0015-squant-sdk-and-query` *(A1: one branch per milestone — `feat/spec-0015-m1-query-compiler`, `feat/spec-0015-m2-sdk-execution`, `feat/spec-0015-m3-host-wiring`)*
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md` §7, `crates/sentinel-squant/AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/research/2026-12-08-bquant-feature-inventory.md` §6.2, §7 *(A1 input: parity gap analysis)*

> **Amendment A1 (2026-12-08, Architect — human-owner decisions: SQQ name, query-language parity, zero look-ahead; Tech Lead governance fixes; milestone slicing):**
> - **Name (binding, human owner):** the language is **SQQ** (SQuant Query). The owner first asked for "SSQL", then rejected it because it reads as SQL, and approved **SQQ**. The file extension stays `.sqq`, the entrypoint stays `sq.query(...)`, the Rust module stays `sentinel_squant::query` (§4.1). No Bloomberg product or query-language names are used for our features, functions, stages or docs; the parity work below uses our own vocabulary.
> - **Parity additions (binding, human owner: "Create those"):** closes the gaps of the research inventory §7 with precise grammar, typing, PIT rules, error codes and criteria: (a) explicit reduction axis `ts.*` / `xs.*` plus generic `rolling(...)` (§4.6.4); (b) per-field parameters, `as_of`-anchored relative dates, magnitude suffixes, `in`/`between`, string/date/math functions, metadata accessors (§4.6.2, §4.6.5); (c) `group by` stage with one row per group and `let` bindings usable inside `screen(...)` (§4.6.3, §4.6.6); (d) absolute fiscal references, period ranges, calendarisation, blended/forward periods and the `est.*` namespace over the optional `estimates_pit` dataset (§4.6.7); (e) universes `holdings`, `portfolio`, `peers`, `all`, `listing`, `primary` (§4.6.8); (f) pair statistics and the `of(...)` benchmark lookup (§4.6.4, §4.6.9); plus an `options` output stage (§4.6.10) and the machine-readable function registry `squant.functions.v1` served by the new control op `catalog.functions` (§4.5.2, §4.9).
> - **Zero look-ahead (binding, human owner, non-negotiable):** every A1 construct states its `pit rolling` and `pit fixed` semantics (§4.7.1); relative dates resolve against `as_of`, never the wall clock (`today`/`now` are a typed error); estimates, holdings, peers and portfolios filter by `known_at`. New look-ahead tests (f)–(j) cover estimate revisions, holdings changes and the deletion-invariance property (§7).
> - **`Cargo.lock` (Tech Lead):** the lockfile change IS committed in the same PR as the dependency change, limited to the packages that dependency change introduces, and the PR body shows the lock diff. `Cargo.lock` leaves the "do not commit" hygiene note and the Protected paths of this Spec. This is the only existing acceptance line that changes meaning (§7).
> - **Desktop paths (Tech Lead):** the planned `apps/desktop/src/squant/ipc/**` would trip `apps/desktop/src/__tests__/static-invariants.test.ts` (only `src/ipc/` and `src/widgets/` are exempt) and would not be found by `apps/desktop/src/registry/bootstrap.ts` (it discovers only `../ipc/index.ts`, `../widgets/index.ts` and `../widgets/*/index.ts`). Resolved here without loosening the invariant test: the typed client moves to `apps/desktop/src/ipc/squant/**`, SQuant widgets live under the `apps/desktop/src/widgets/squant/**` pack (found by the existing `../widgets/*/index.ts` glob, so no glob is added), and the only remaining `bootstrap.ts` change is the `.*` dot-command fallback (§2, §4.2, §4.10).
> - **Downstream path map (for the separate SPEC-0016/0017/0018 amendments; this Spec edits none of them):**
>
>   | Old path (pre-A1) | New path (A1) | Owner |
>   |---|---|---|
>   | `apps/desktop/src/squant/ipc/**` | `apps/desktop/src/ipc/squant/**` | SPEC-0015 |
>   | `apps/desktop/src/squant/index.ts` | `apps/desktop/src/widgets/squant/index.ts` | SPEC-0016 |
>   | `apps/desktop/src/squant/studio/**` | `apps/desktop/src/widgets/squant/studio/**` | SPEC-0016 |
>   | `apps/desktop/src/squant/apps/**` (incl. `contracts.ts`, `workers/`) | `apps/desktop/src/widgets/squant/apps/**` | SPEC-0016 |
>   | `apps/desktop/src/squant/shared/**` | `apps/desktop/src/widgets/squant/shared/**` | SPEC-0016 |
>   | `apps/desktop/src/squant/analytics/**` (incl. `renderers.ts`, `registration.ts`) | `apps/desktop/src/widgets/squant/analytics/**` | SPEC-0017 |
>   | `apps/desktop/src/squant/assistant/**` | `apps/desktop/src/widgets/squant/assistant/**` | SPEC-0018 |
>
>   The relative layout under the pack root is unchanged, so SPEC-0016's `./*/registration.ts` and `../analytics/renderers.ts` globs keep working verbatim. Imports of the client become `../../ipc/squant` (from `widgets/squant/*`). Files under `src/widgets/**` are excluded from `static-invariants.test.ts` and are "policed by their own specs", so SPEC-0016/0017/0018 must carry their own token/no-`<table>`/no-`console.log` checks for the pack.
> - **Notebook engine:** Marimo is being replaced by embedded Jupyter through a separate SPEC-0009/0016 amendment. Here only the Marimo mentions change: the CSP note now says "loopback notebook views" (the loopback `frame-src` itself is kept, §4.9), *(A1-r1, I8: was "the host constructs the SPEC-0009 notebook manager")* the host constructs **no** notebook manager — SPEC-0016's `studio::register` is its only constructor (§4.9), and the `marimo` rows of §4.12 are marked superseded. The Jupyter licence audit is NOT written here.
> - **Cross-spec request absorbed:** X-06-A3-3 (SPEC-0006 A3) — the §4.3 PIT column of `raw_ohlcv` is `known_at_ns` (Int64 ns) instead of "bar close (market event)".
> - **Milestones:** §8 splits this Spec into M1 (pure-Rust compiler, catalog, function registry — no runtime coupling, may start before SPEC-0009 merges), M2 (Python SDK + worker execution, needs SPEC-0009) and M3 (desktop host + typed client). Every §7 criterion is tagged with its milestone.
> - Changed lines and sections are marked *(A1)*. No existing acceptance criterion is relaxed except the `Cargo.lock` hygiene line; the §7 licence-audit line follows the §4.12 supersession (owner notebook decision).
> - **Fix round 1 (2026-12-09, Architect — PR #66 review; changed passages marked *(A1-r1)*).** Applies the ADR-0002 §7 SPEC-0015 follow-ups in this PR: **I8** the desktop host constructs only `WorkerPool` and the router (§4.9); **I9** `ui` joins the lazy subpackage list (§4.2); **I10** `bqplot`, `bqscales`, `ipydatagrid` (+ `py2vega`, `gast`, `traittypes`) join the `viz` layer with licence rows (§4.12); the `nbformat` row is superseded by SPEC-0009's `core` layer; the stale `marimo.rs` name is replaced. **I14 / PR #64** the Studio iframe's CSP change is written as an exact, PROPOSED delta on top of SPEC-0020 A4 (§4.9). Nits: shared `uv.lock` ownership with SPEC-0009 and its serialization rule; the instant mapping of `sq.query(as_of=…)` (SPEC-0009 §4.3); the `est.eps` id clash with SPEC-0011 C1. **No M1 contract changes** (compiler, catalog, registry are untouched).
> - **Fix round 2 (2026-12-09, Architect — PR #66 re-check of fix round 1; changed passages marked *(A1-r2)*; item numbers as in SPEC-0009's fix-round-2 entry).** **R2-06 / R2-07 / R2-11 / R2-10, N8 / N12:** D-CSP-1 is rewritten as an explicit **cross-spec amendment request to SPEC-0020** (A4 is APPROVED and on `main`; status corrected). The `tauri.conf.json` CSP item leaves this Spec's closed list, and the change is carried by a SPEC-0020 follow-up PR that also updates the exact-match checks. The wildcard-port residual and its controls are recorded (§4.9). **R2-12 / R2-14 / R2-16:** `perspective-python` is removed from `viz` (lead decision; deferred, owner decision pending; boxed note in §4.12). **R2-18:** this Spec's M3 ships the hash-verified `uv` sidecar that SPEC-0009 §4.5 locates (§2, §4.9). **R2-03:** `SquantHostConfig.projects_root` default and placement rule (§4.9). **M1 review of draft PR #82 (clean-context code review, forwarded by the Tech Lead; items M1-1 … M1-5):** **M1-1** look-ahead in `holdings("PORT:…", at = …)` under `pit rolling` corrected (§4.6.8, §4.7.1) with a new look-ahead test (k); **M1-2** range and robustness rules (i64-nanosecond representability, parser depth, bounded windows/offsets/fills, integer literals; an error path never widens a cut-off) and two new [M1] criteria (no-panic fuzz, structural cut-off per scan) (§4.6.12, §7); **M1-3** the FY1 "actual exists" rule and its invariance (§4.6.7, §7); **M1-4** frozen: the full error-code table incl. the pre-A1 codes and `E245`, the twelve pre-A1 reference queries Q01–Q12, the `-nB` anchoring rule, `E121` for oversized windows, `shape wide` output schema, and the provisional FX keying (§4.3, §4.6.2, §4.6.11, §4.6.12, §4.8); **M1-5** semantics: `xs.*` inside a `ts.*` window, multi-version bars, unpriced portfolio positions; plus the other implementer-resolved ambiguities of PR #82's `open_risks` (validity intervals, fundamentals inside windows, `neutralize` with a key tuple, `primary` scope, per-field params inside `screen`/grouped items, `addcols` placement, last bar of the day, call-style field ids, the two PIT-stricter adjustment cases, compile-time universe estimates) (§4.6–§4.7). These **do change M1** (see each *(A1-r2)* mark); PR #82 must be brought in line before it merges.
> - **Fix round 3 (2026-12-09, Architect — PR #66 second re-check, final round; changed passages marked *(A1-r3)*; item ids as in SPEC-0009's fix-round-3 entry).** **MF-7** (`let` expansion is bounded by checked counting before anything is expanded — `E400`; the AST-JSON path gets a byte cap, an iterative depth/value pre-scan and the parser's own caps — new code **`E421 AstInputTooLarge`** in the next free A1 slot, nothing renumbered; one new [M1] and one new [M2] criterion; §4.6.12, §7). **This changes M1** (PR #82): the AST-JSON reader and the `let` check. SPEC-0009 MF-3i: `query.compile` enforces the ceiling from `HostCallContext` (§4.7). **Owner decisions (owner, 2026-12-09 (SQuant thread), binding):** D-CSP-1 is **approved** — still a cross-spec request applied by the SPEC-0020 A5 amendment and its follow-up PR on top of the **A4.1** string now on `main`, with `devCsp` staying hash-free per A4.1's note (§4.9); `perspective-python` is **dropped** (boxed note, §4.12). The `uv` sidecar is placed by SPEC-0009's `fetch_uv_sidecar.py` (R2-18 owner). *(A1-r4, R4-6; replaces a sentence that described CI as disabled)* CI as it is on `main` (SPEC-0009 header): `.github/workflows/ci.yml` runs only on demand (`workflow_dispatch`) on the owner's self-hosted WSL runner, triggered by the Tech Lead for very important steps, and `main` has no required status check; the gates named here are run locally by the implementer with literal output in the PR and re-run locally by the Tech Lead before merge, and the SQuant jobs stay specified in `.github/workflows/ci.yml` (§8). Nits: stale PR #73 SHAs removed; the D-CSP-1 iframe fixture is a local harness; §8 names SPEC-0009 M1.
> - **Fix round 4 (2026-12-09, Architect — PR #66 final check; changed passages marked *(A1-r4)*; item ids R4-1 … R4-8 as in SPEC-0009's fix-round-4 entry).** **R4-5:** the interactive control op `query.run` takes its ceiling from SPEC-0016 §4.1.1's new "Interactive query" row — `min(query as_of, dispatch instant)`, so a future `as_of` fails `E305` (§4.7, §7). **R4-3/R4-4:** the SDK's DuckDB connection is locked down by SPEC-0009 §4.3; raw reads by user code are not PIT-guaranteed and are flagged by SPEC-0016's extended publish lint (§4.8, §4.11). **R4-6:** CI wording (this block, §8). **R4-8** errata #54/#62 (the depth-65 AST JSON case, §7). **No M1 contract change** (one M1 criterion is clarified, #54/#62); M2 gains the `query.run` ceiling rule. No criterion is relaxed.
>
> **Amendment A1.1 (2026-12-09, Architect — errata on A1; GitHub issue #102 and the Tech Lead's rulings of the same date; SPEC-0016 M1 draft PR #88 findings P-1/P-2/P-6, numbered as in SPEC-0016 A1.1).** Errata only; changed passages are marked *(A1.1)*.
> - **P-2 — `squant.functions.v1` vocabulary frozen** to what PR #82's registry (`src/catalog/functions.rs`) emits: closed lists for a param's `type`, `returns`, `axis` and `namespace`; a param has exactly the keys of the §4.5.2 example (no variadic or choice field in v1). This **changes nothing in PR #82**; it makes SPEC-0016's key-by-key fixture test well defined (§4.5.2).
> - **P-1 — a seventh result-metadata key, `squant.max_known_at`** (M2), which SPEC-0016's freshness indicator reads (§4.8, §7).
> - **i3 (SPEC-0009 A2.1).** The SDK's query connection opens the production DuckDB file as its main database (§4.8).
> - **i4.** The raw-reader list of §4.11 refers to SPEC-0016 §4.4, the authoritative list (§4.11).
> - **TL-1 (SPEC-0009 A2.1, X-09-A2-3) — reciprocal placeholder.** M3's composition root implements `RecordTagSource` over the desktop's Desktop-role SHP1 client and installs it before any `WorkerPool` (§8, M3 row). The exact text arrives with the SPEC-0026/SPEC-0027 errata that add the `squant.record_tag` op and the reserved vault entry.
> - **Round-3 depth-65 item (#54/#62, closed in fix round 4) — fallback.** If no schema-valid depth-65 AST has a JSON nesting ≤ `D_max`, criterion (b) accepts `E421` for that case and the PR records why (§7).
> - **P-6 (Tech Lead ruling) — no wall-clock assertion in default `cargo test`.** The two timing bounds of the bounded-compile criteria move to the `query_bench` target / an ignored serial test with literal output; their deterministic halves (allocation, node counts, error codes) stay in `cargo test`. No bound changes (§7).
> - **Naming (SPEC-0009 A2.1).** The layer SPEC-0009 adds in its M2 is `notebook` (was `jupyter`).
> - **Review fix (2026-12-09, Tech Lead review of PR #103; marked *(A1.1 review fix)*).** Item 7: the §4.12 licence row for `anywidget` still named SPEC-0009's `jupyter` layer; it now names `notebook`. B1, B2 and items 3–6 and 8 change SPEC-0009 and SPEC-0018 only. The M3 reciprocal line (TL-1 above) is unchanged: SPEC-0009 X-09-A2-3 (2) now lists every SPEC-0026 target, including a `record_mac_input()` builder and golden vector in `sentinel_core::shp1`. The `RecordTagSource` that M3 implements is unaffected.
> No acceptance criterion is relaxed.
>
> **Amendment A2 (2026-12-09, Architect — owner decision of 2026-12-09, GitHub issue #104: SQuant Studio runs as its own untrusted process; recorded in `docs/adr/ADR-0003-squant-process-split.md`, decision `ACCEPTED`, design `PROPOSED`).** Changed passages are marked *(A2)*. **M1 (PR #82) and M2 do not change.**
> - **M3 is rewritten as "SQuant runtime & proxies".** The composition root moves out of the desktop into a new binary of this crate, **`sentinel-squant-runtime`** (`src/bin/sentinel-squant-runtime.rs`, composition root `src/runtime/**`), spawned and supervised by `sentinel-host` over a private stdio channel with role `squant_runtime` (ADR-0003 §4.1, §4.5). The runtime builds `WorkerPool`, `build_router` and every Wave 6 `register`; implements `RecordTagSource` (`squant.record_tag`), `WatchlistSource` (`squant.watchlist.members`) and its configuration (`squant.runtime.config`) over that channel; fetches the calls the host forwards with the caller's role by long-polling `squant.work.next` and returns each result with `squant.work.result` (pull model: the host never sends a request, so the frozen `SHP1` codec and its direction rules are unchanged, ADR-0003 §5.5); writes Arrow results to the result spool (ADR-0003 §5.3); and stores approval requests (SPEC-0016 §4.17). The desktop builds **no** `WorkerPool`: its `squant_control` / `squant_arrow` / `squant_events` commands become proxies over its Desktop `SHP1` channel to `squant.call` / `squant.call_arrow` / `HostEvent::SquantEvent`, and `tools/check_deps.py` drops the `sentinel-desktop → sentinel-squant` edge. "Host compiles, workers execute" now reads "the runtime compiles, workers execute".
> - **`SquantHostConfig`** comes from `sentinel-host` (`squant.runtime.config`; SPEC-0026 `host.toml [squant]`, X-15-A2-1). `llm_gateway_endpoint` and the `K_squant` field SPEC-0026 §4.8 item 5 asked for are withdrawn: the runtime reaches `llm.*` over its own channel (SPEC-0018 A2).
> - **D-CSP-1 is withdrawn for the main window** (§4.9): the notebook frames live only in the SQuant app, whose CSP SPEC-0016 owns (§4.18 there). The SPEC-0020 follow-up PR `fix/spec-0020-a5-studio-frame-src` is not opened, and SPEC-0020 A5 becomes a one-line tombstone, "A5 — withdrawn by ADR-0003: the main window gets no `frame-src`" (cross-spec request X-16-A2-2; Tech Lead decision 2026-12-09). The text of D-CSP-1 is kept as the record; its analysis of the static `frame-src` now describes the SQuant window.
> - **Cross-spec request X-15-A2-1** (to SPEC-0026, milestone **M3 — SQuant processes**): the runtime process, role `squant_runtime` (accepted only on a runtime channel, host-side policy), the ops `squant.record_tag` (moved from Desktop to `SquantRuntime`; the Desktop role loses it), `squant.runtime.config`, `squant.watchlist.members`, `squant.event.publish`, `squant.work.next`, `squant.work.result`, `squant.runtime.boot_hint` (Q3 start rule), `llm.*` for `SquantRuntime`, and `host.toml [squant]` — no codec change (exact text: ADR-0003 §8, frame check §5.5).
> - **M3 depends on** SPEC-0026 M3 — SQuant processes and SPEC-0006 A4.1 (the desktop's host client). No criterion is relaxed: the M3 desktop criteria keep their values and now hold over the proxy; new criteria cover the runtime.
>
> **Parallel Worktree Hygiene:** Do NOT commit `docs/progress.*` inside this branch. *(A1)* `Cargo.lock` IS committed in the same PR as the `Cargo.toml` change that causes it, limited to the newly introduced packages (no version change of any pre-existing package), and the PR body pastes `git diff main -- Cargo.lock`. If `SPEC-0012`/`SPEC-0014` merge first, rebase and regenerate the lock delta so it again contains only this PR's packages. *(A1-r1)* `python/squant/pyproject.toml`, `uv.lock` and `license-allowlist.toml` are **shared with SPEC-0009** (which creates them in its M1 and adds the `notebook` layer *(A1.1: was `jupyter`)* in its M2; this Spec adds the Wave 5–6 layers in M2). Serialization rule (same as SPEC-0009 §2): the files are never edited by two open branches at once; the second branch to merge rebases and regenerates `uv.lock`, and each PR's lock diff contains only its own packages.

---

## 1. Goal

Give Sentinel SQuant a complete, point-in-time-correct programmatic data layer over Sentinel's own normalized local datasets: a named query language — **SQQ** (SQuant Query) *(A1)* — with a Python entrypoint `sq.query(...)`, a fluent Python builder, a typed **field catalog** and a machine-readable **function registry** *(A1)*, **universes** (explicit IDs, point-in-time index membership, screens, watchlists, saved universes, holdings, portfolios, peers, screenable reference universes, set algebra) *(A1)*, explicit-axis **time-series** (`ts.*`) and **cross-sectional** (`xs.*`) functions *(A1)*, grouped output *(A1)*, fundamentals and consensus estimates with fiscal-period parameters *(A1)*, and mandatory `as_of` / adjustment semantics (Rule **D3**) compiled by a pure Rust compiler into parameterized, partition-pruned DuckDB SQL executed read-only inside SPEC-0009 workers with Arrow end-to-end (Rules **S3/D4**). This Spec also composes the SQuant runtime *(A2: into its own process, `sentinel-squant-runtime`, spawned by `sentinel-host`; the desktop and the SQuant app reach it through `SHP1` proxies — was "into the desktop host")* (lazy `WorkerPool`, host services, two typed Tauri commands plus an event channel) and pre-wires every Rust, Python and TypeScript extension point so Wave 6 (`SPEC-0016`, `SPEC-0017`, `SPEC-0018`) never edits `Cargo.toml`, `lib.rs`, `pyproject.toml`, `uv.lock`, `src-tauri/**` or `registry/**`.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. This Spec executes in parallel with `SPEC-0012` (`crates/sentinel-llm/**`) and `SPEC-0014` (`crates/sentinel-mcp/**`); the three boundaries are disjoint. *(A1)* Each milestone PR touches only its own subset of this list (§8).

### Authorized Paths (Closed List)
- `crates/sentinel-squant/Cargo.toml` *(new dependencies of §4.2 + `[[bench]]` entries)*
- `Cargo.lock` *(A1 — narrow: only entries for packages newly introduced by this Spec's `Cargo.toml` changes, committed in the same PR; no version change of any pre-existing package)*
- `crates/sentinel-squant/build.rs` *(new — Wave 6 conditional-module cfgs, §4.2)*
- `crates/sentinel-squant/src/lib.rs` *(ONLY `pub mod query; pub mod catalog; pub mod control;` and the cfg-gated Wave 6 module declarations of §4.2)*
- `crates/sentinel-squant/src/query/**`
- `crates/sentinel-squant/src/catalog/**` *(including embedded `fields.toml` and, A1, the function registry `functions.rs`)*
- `crates/sentinel-squant/src/control/**`
- `crates/sentinel-squant/tests/query_*.rs`, `crates/sentinel-squant/tests/catalog_*.rs`, `crates/sentinel-squant/tests/control_*.rs`, `crates/sentinel-squant/tests/fixtures/query/**`
- `crates/sentinel-squant/benches/query_bench.rs`
- `crates/sentinel-squant/benches/studio_bench.rs`, `crates/sentinel-squant/benches/backtest_bench.rs` *(compiling placeholder stubs ONLY — ownership passes to `SPEC-0016` / `SPEC-0017`)*
- `python/squant/pyproject.toml`, `python/squant/uv.lock`, `python/squant/license-allowlist.toml`
- `python/squant/src/squant/__init__.py`
- `python/squant/src/squant/query/**`, `python/squant/src/squant/universe/**`, `python/squant/src/squant/fields/**`, `python/squant/src/squant/entities/**`
- `python/squant/tests/query/**`
- `apps/desktop/src-tauri/src/squant/**` *(new — host composition root for SQuant; *(A2)* in M3 an `SHP1` proxy only: no `WorkerPool`, no router)*
- *(A2, M3)* `crates/sentinel-squant/src/runtime/**`, `crates/sentinel-squant/src/bin/sentinel-squant-runtime.rs`, `crates/sentinel-squant/tests/runtime_*.rs` *(the runtime binary and its composition root; the `[[bin]]` entry goes in the `Cargo.toml` line above)*
- *(A2, M3)* `tools/check_deps.py` *(narrow: remove `sentinel-squant` from the `sentinel-desktop` row's allowed set and add one self-test case proving `sentinel-desktop → sentinel-squant` is rejected)*
- `apps/desktop/src-tauri/src/lib.rs` *(narrow: `mod squant;`, the setup hook and registration of the commands of §4.9)*
- `apps/desktop/src-tauri/Cargo.toml` *(narrow: ONLY the `sentinel-squant` dependency entry, if a feature flag is needed; *(A2)* M3 removes that entry)*
- `apps/desktop/src-tauri/src/ipc_error.rs` *(the single `src-tauri` module that defines `IpcError`; narrow: at most one new variant `Squant { code: String, message: String }`)*
- ~~`apps/desktop/src-tauri/tauri.conf.json`~~ *(A2: and D-CSP-1 itself is withdrawn for the main window; SPEC-0020 A5 is a tombstone, ADR-0003 §8)* *(A1-r2: removed from this list. The CSP and `devCsp` belong to SPEC-0020 since its Amendment A4, and D-CSP-1 is a cross-spec request applied by a SPEC-0020 follow-up PR, §4.9. Was: "narrow: CSP `frame-src http://127.0.0.1:*`")*
- `apps/desktop/src-tauri/tauri.squant-release.conf.json` *(A1-r2, new: a Tauri config overlay containing ONLY `{"bundle": {"externalBin": ["binaries/uv"]}}` *(A2: `["binaries/uv", "binaries/sentinel-squant-runtime", "binaries/sentinel-squant-app"]` — the runtime and the SQuant app ship next to the host, which spawns them)* for the `uv` sidecar of §4.9. It is passed only to release builds (`tauri build --config src-tauri/tauri.squant-release.conf.json`), so `cargo check`, `tauri dev` and every other build never need the binary, and the base `tauri.conf.json` is untouched)*
- `apps/desktop/src-tauri/binaries/.gitignore` *(A1-r2, new: ignores the `uv-<target-triple>[.exe]` sidecar binaries, which *(A1-r3)* SPEC-0009's `python/squant/scripts/fetch_uv_sidecar.py` places at release-build time (SPEC-0009 §6.1 increment 3) and which are never committed)*
- `apps/desktop/src-tauri/tests/squant_*.rs`
- `apps/desktop/src/ipc/bindings.ts` *(regenerated by `tauri-specta` only — no hand edits)*
- `apps/desktop/src/ipc/squant/**` *(A1 — new typed `SquantClient`; replaces the pre-A1 `apps/desktop/src/squant/ipc/**`)*
- `apps/desktop/src/registry/bootstrap.ts` *(A1 — narrow: ONLY the `.*` dot-command fallback in `findWidget`, §4.10; the existing `import.meta.glob` lines stay byte-identical)*
- `apps/desktop/src/__tests__/squant-bootstrap.test.ts` *(new)*

### Explicitly Reserved (DO NOT CREATE OR MODIFY — Wave 6) *(A1 paths)*
- `crates/sentinel-squant/src/studio/**`, `python/squant/src/squant/{studio,apps,ui}/**` *(A1-r1: `ui`)*, `apps/desktop/src/widgets/squant/index.ts`, `apps/desktop/src/widgets/squant/{studio,apps,shared}/**` — `SPEC-0016`
- `crates/sentinel-squant/src/analytics/**`, `python/squant/src/squant/{backtest,portfolio,risk,factors,viz}/**`, `apps/desktop/src/widgets/squant/analytics/**` — `SPEC-0017`
- `crates/sentinel-squant/src/assistant/**`, `python/squant/src/squant/ai/**`, `apps/desktop/src/widgets/squant/assistant/**` — `SPEC-0018`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `deny.toml`, `rust-toolchain.toml` *(A1: `Cargo.lock` moved to Authorized, narrow)*
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `crates/sentinel-llm/**`, `crates/sentinel-mcp/**`, `crates/sentinel-extract/**`
- SPEC-0009 files of `crates/sentinel-squant/src/**` (`pool.rs`, `uv_env.rs`, `jobs.rs`, `host_services.rs`, `egress.rs`, `shm_bridge.rs`, `src/jupyter/**` *(A1-r1; was `marimo.rs`)*, `dot_widgets.rs`, `scratch.rs`) and `python/squant/src/squant/_runtime/**` — consumed, never edited
- `apps/desktop/src/{shell,command-bar,styles,telemetry,widgets}/**`, `apps/desktop/src/main.*`, `apps/desktop/package.json`, `apps/desktop/tsconfig.json`
- *(A1)* `apps/desktop/src/ipc/**` other than `ipc/bindings.ts` (regenerated) and `ipc/squant/**` — in particular `ipc/index.ts` (SPEC-0006) does NOT re-export the SQuant client; `apps/desktop/src/__tests__/static-invariants.test.ts` is unchanged
- `tools/**` *(A2: except the M3 `check_deps.py` entry above)*, `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`, `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Writing production datasets. This Spec only READS the datasets of §4.3; the writers of the optional datasets (`fundamentals_pit`, `entity_map`, `index_membership_pit`, and *(A1)* `estimates_pit`, `holdings_pit`, `peers`) are owned by storage/ingestion Specs (SPEC-0029 drafts the first three; the A1 three have no writer Spec yet). Missing optional datasets yield `DatasetUnavailable`, never fabricated data.
- Projects, notebooks UI, app publishing, scheduling (`SPEC-0016`); backtesting, portfolio/risk/optimization, visualization, portfolio file formats (`SPEC-0017`, `SPEC-0024`); AI assistant (`SPEC-0018`).
- Any network access from the query layer; vendor fetches stay in `sentinel-providers` (Rule **S1**).
- Executing SQQ in the Tauri/host process. Execution happens only inside SPEC-0009 workers (single execution path); the host compiles *(A2: "the host" is the SQuant runtime; nothing of SQuant runs in the desktop or in `sentinel-host`'s own process)*.
- Intraday/tick queries over QuestDB, options analytics (`OMON`/`OVD`), real-time DataHub subscriptions inside queries.
- Trading calendars per exchange (weekday calendar only; see §4.6 and gaps).
- *(A1)* Broker-level estimates, estimate ratings, segment data, issuer-debt/option/futures chain and curve universes, country universes, technical-indicator (`ta.*`) fields, user-defined fields (`user.*`), saved queries as functions, regular expressions, and a `having` stage. Their namespaces (`ta`, `user`, `seg`, `own`, `esg`, `rating`) are reserved in the catalog and fail `UnknownFunction`/`DatasetUnavailable` until a later amendment.

---

## 4. Contracts & Types

`sentinel-squant` keeps its S1 position (depends ONLY on `sentinel-core`; zero `sentinel-storage`, `sentinel-providers`, `tauri`, HTTP clients, DB drivers). The query compiler is pure: no I/O, no DuckDB crate, no clock access *(A1)*, deterministic output for identical input. Rules **S2** (no `.unwrap()`/`.expect()`/`println!`/`dbg!`, no lock across `.await`), **S3/D4**, **S5**, **D1**, **D3**, **D5** apply.

### 4.1 Naming: "SQQ" *(A1)*

- The language is named **SQQ** (short for *SQuant Query*); saved query files use the extension **`.sqq`**; the Python entrypoint is **`sq.query(...)`**; the Rust module is `sentinel_squant::query`. "SQQ" is the short name everywhere (docs, errors, `explain` headers, function registry, UI panels such as the SQQ Builder and SQQ Reference of SPEC-0016).
- Justification: (1) it binds the language to our product name (SQuant), so users and agents recognise it as SQuant's, and it matches the `.sqq` extension; (2) it avoids "SQL" — "SSQL" was rejected by the owner because it reads as SQL, which would be actively confusing since SQQ compiles *to* SQL and `sq.explain()` prints both; (3) it uses no Bloomberg product or query-language name and a different, pipeline-shaped syntax (§4.6); (4) `sq.query` mirrors the `sq.macro`/`sq.prices` accessor family of SPEC-0009.

### 4.2 Zero-Conflict Wiring for Wave 6

1. **`build.rs`** (writes with `std::io::Write`, never `println!`): emits `cargo::rustc-check-cfg=cfg(squant_has_studio)`, `cfg(squant_has_analytics)`, `cfg(squant_has_assistant)`; `cargo::rerun-if-changed=src/{studio,analytics,assistant}/mod.rs`; and `cargo::rustc-cfg=squant_has_<x>` iff `src/<x>/mod.rs` exists.
2. **`src/lib.rs`:** `#[cfg(squant_has_studio)] pub mod studio;` (same for `analytics`, `assistant`).
3. **Frozen Wave 6 registration signature:** each Wave 6 module exposes
   ```rust
   pub fn register(router: &mut crate::control::ControlRouter, pool: &crate::WorkerPool, cfg: &crate::control::SquantHostConfig) -> Result<(), crate::SQuantError>;
   ```
   and `control::build_router(...)` calls it under the matching `cfg`. Wave 6 adds ops, host services and event topics only through this function.
4. **`Cargo.toml` pre-declared dependencies** (each MUST pass the unchanged `deny.toml`; if one cannot, omit it and record it in handoff `open_risks`): `serde`, `serde_json`, `toml` (MIT/Apache-2.0), `sha2` (MIT/Apache-2.0), `hex` (MIT/Apache-2.0), `jiff` 1.x, `arrow-array`/`arrow-schema`/`arrow-ipc` 60, `tokio`, `tracing`, `thiserror`; for `SPEC-0016`: `croner` (MIT, cron parsing), `zip` (MIT, bundles — `deflate` only, no `aes-crypto`/`bzip2`/`zstd` features), `ed25519-dalek` (BSD-3-Clause, bundle signatures), `rand` (MIT/Apache-2.0), `gix` (MIT OR Apache-2.0, `default-features = false`, local object/ref/index/commit/status features only, **no** network transport features). Dev: `criterion` (MIT/Apache-2.0), `tempfile` (MIT/Apache-2.0). *(A1)* M1 adds only `serde`, `serde_json`, `toml`, `sha2`, `hex`, `jiff`, `arrow-schema`, `thiserror` and the dev deps; M2 adds the rest (§8). Each PR commits its own `Cargo.lock` delta.
5. **Bench targets:** `[[bench]]` `query_bench`, `studio_bench`, `backtest_bench` (all `harness = false`); the latter two are compiling Criterion no-op stubs handed to `SPEC-0016`/`SPEC-0017`.
6. **Python:** `python/squant/pyproject.toml` declares every pre-installed layer for Waves 5–6 as optional-dependency groups (§4.12) so Wave 6 never edits `pyproject.toml`/`uv.lock`. `squant/__init__.py` resolves `studio`, `apps`, `ui` *(A1-r1, SPEC-0016 M3)*, `backtest`, `portfolio`, `risk`, `factors`, `viz`, `ai` lazily via module `__getattr__` (`importlib.import_module`); an absent subpackage raises `AttributeError("squant.<name> is not available in this build")`.
7. *(A1)* **Desktop:** Wave 6 widgets register through the `apps/desktop/src/widgets/squant/index.ts` pack (SPEC-0016), discovered by the existing `import.meta.glob("../widgets/*/index.ts", { eager: true })`; this Spec adds no glob and creates nothing under `src/widgets/**`. The typed client lives at `apps/desktop/src/ipc/squant/index.ts` and is imported directly by the pack.

### 4.3 Dataset Read Contract (`src/catalog/datasets.rs`)

Workers read the production store exclusively through SPEC-0009's read-only handles (`SENTINEL_PARQUET_ROOT`, `SENTINEL_READONLY_DUCKDB`). Hive layout from `sentinel_core::parquet_partition_path` (`asset_class=<AC>/region=<R>/year=<Y>`):

| Dataset | Path under `<parquet_root>` | Key columns (as written by `sentinel-storage`) | PIT column | Status |
|---|---|---|---|---|
| `raw_ohlcv` | `raw_ohlcv/**/*.parquet` | `figi`, `timestamp_ns`, `open`,`high`,`low`,`close`,`volume` | `known_at_ns` (Int64 ns, `sentinel_core::bar_known_at_ns`; SPEC-0006 A3) *(A1, X-06-A3-3)* | exists (SPEC-0003) |
| `corporate_actions` | `corporate_actions/**/*.parquet` | `figi`,`kind`,`ex_date`,`record_date`,`pay_date`,`ratio_numerator`,`ratio_denominator`,`cash_amount`,`currency`,`source_provider` | `known_at` (Int64 ns) | exists |
| `macro_pit_vintages` | `macro_pit_vintages/**/*.parquet` | core `macro_pit_arrow_schema()` | `known_at`, `realtime_end` | exists |
| `extracted_kpis` | `extracted_kpis/**/*.parquet` | `entity`,`metric`,`value`,`unit`,`source_file_hash`,`literal_quote`,`page_number`,`document_uri`,`review_status` | **none yet** | exists, not PIT-safe |
| `fundamentals_pit` | `fundamentals_pit/**/*.parquet` | `open_data_id`,`metric`,`period_end` (Date32),`fiscal_period` (`FY`/`Q1`..`Q4`),`fiscal_year`,`value`,`unit`,`currency`,`vintage_id`,`source_provider` | `known_at` | **optional — no writer yet** |
| `entity_map` *(A1-r2: FX keying, see note below the table)* | `entity_map/**/*.parquet` | `figi`,`open_data_id`,`lei`,`isin`,`mic`,`asset_class`,`country`,`currency`,`sector`,`name`,`valid_from`,`valid_to` | `known_at` | **optional — no writer yet** |
| `index_membership_pit` | `index_membership_pit/**/*.parquet` | `index_id`,`figi`,`valid_from`,`valid_to` | `known_at` | **optional — no writer yet** |
| `estimates_pit` *(A1)* | `estimates_pit/**/*.parquet` | `open_data_id` (nullable), `figi` (nullable; at least one non-null), `metric`, `fiscal_year` (Int32), `fiscal_period` (`FY`/`Q1`..`Q4`/`NONE` for horizon metrics), `period_end` (Date32, nullable for `NONE`), `source` (`consensus`/`guidance`), `mean`, `median`, `high`, `low` (F64, nullable), `count` (Int64), `std` (F64, nullable), `unit`, `currency` (nullable), `vintage_id`, `source_provider` | `known_at` (Int64 ns; one row = one consensus snapshot) | **optional — no writer yet** |
| `holdings_pit` *(A1)* | `holdings_pit/**/*.parquet` | `holder_id` (OpenDataId of the fund/entity), `figi`, `report_date` (Date32 — the date the positions refer to), `quantity`, `weight`, `market_value` (F64, nullable), `currency` (nullable), `vintage_id`, `source_provider` | `known_at` (Int64 ns; disclosure publication time per Rule D3) | **optional — no writer yet** |
| `peers` *(A1)* | `peers/**/*.parquet` | `figi`, `peer_figi`, `scheme` (Utf8, provider-curated scheme id), `rank` (Int32, nullable), `valid_from`, `valid_to` (nullable), `source_provider` | `known_at` | **optional — no writer yet** |
| `portfolios` *(A1)* | *(not Parquet)* — materialised in the worker by `squant.portfolio` (SPEC-0017) / SPEC-0024 readers from the active project's `portfolios/**` files, as an Arrow input table | `portfolio`, `figi`, `quantity` (nullable), `weight` (nullable), `effective_date` (Date32: ledger `trade_date` or snapshot date) | `known_at` := `eval_ts(effective_date)` (§4.7); the files carry no revision history → every row has `_quality = 'unversioned_user_data'` | **optional — gated on `squant.portfolio` being importable (Wave 6)** |

- *(A1-r1, PR #64 note)* SPEC-0011 §4.8.4 (C1) defines UI **dataset ids** `est.eps` and `est.ratings` (Arrow responses served to `DES`, producer: a SPEC-0010 BYOK amendment). They are a different namespace from SQQ **field ids** `est.*` above, which read only the `estimates_pit` Parquet dataset. No Spec yet makes that SPEC-0010 producer also write `estimates_pit`; until one does, `est.*` stays `DatasetUnavailable` on a real store. The writer Spec that adds it MUST keep `known_at` = consensus publication time (Rule D3).
- `DatasetRegistry::probe(parquet_root)` (Python side) detects which datasets exist and their schema fingerprints; the compiler receives the probe result and fails fields/universes whose dataset is absent with `QueryError::DatasetUnavailable { dataset }`. *(A1)* The probe reports `portfolios` present iff `importlib.util.find_spec("squant.portfolio")` succeeds; this Spec never parses portfolio files itself.
- *(A1)* Readers accept a column **superset** of the key columns above (SPEC-0029 writes supersets of `fundamentals_pit`, `entity_map`, `index_membership_pit`). An entity-keyed dataset row with null `open_data_id` joins through its `figi` when present, else it is not visible (SPEC-0029 C6 keeps `open_data_id` null live).
- `kpi(...)` fields compile only when `extracted_kpis` carries a `known_at` column (feature-detected); otherwise `QueryError::FieldNotPointInTimeSafe { field }`. Default review filter is `human_verified` (Rule **D5**); `review="any"` must be explicit.

*(A1-r2, M1-4)* **FX instruments — provisional reader contract.** Until SPEC-0029's writer fixes it, currency pairs are `entity_map` rows with `asset_class = 'CUR'` and `name = '<BASE><QUOTE>'` (e.g. `USDBRL`); only the latest valid version (validity rule of §4.7) is used. Their bars are `raw_ohlcv` rows under `asset_class=CUR`. Conversion tries the direct pair, then the inverse (`1 / close`). With no rate visible at the cut-off the value is null, never fabricated. If SPEC-0029's writer keys FX differently, this paragraph and the affected goldens change in one amendment.

### 4.4 Canonical Identity (Rule D1, `src/catalog/entities.rs`, `python/squant/src/squant/entities/`)

- Instrument key is **FIGI**; entity key is **OpenDataId**; **LEI** is an entity attribute. Query literals are prefixed: `"FIGI:BBG000B9XRY4"`, `"LEI:529900T8BM49AURSDO55"`, `"ODI:<id>"`, `"IDX:<index_id>"`, and *(A1)* `"PORT:<portfolio name>"` (holdings/portfolio universes only). Literal bodies are validated with `sentinel_core::{Figi, Lei, OpenDataId}::parse` at compile time. Bare tickers are rejected with `QueryError::NonCanonicalIdentifier` (no silent ticker resolution inside queries).
- `sq.entities.resolve(text: str, *, as_of) -> pa.Table` maps tickers/ISINs/CNPJ/CIK to candidates from `entity_map` (`resolution_state` column: `verified` | `pending`); only `verified` rows may be used as literals by helper constructors. LEI/ODI literals expand to that entity's instruments valid at each evaluation date.
- *(A1)* MIC and currency literals in `listing(..., mic=)`, `all(mic=/currency=)` and per-field `currency=` are validated with `sentinel_core::{ExchangeMic, CurrencyCode}::parse`.

### 4.5 Field Catalog & Function Registry (`src/catalog/fields.toml` embedded via `include_str!`, `src/catalog/{fields,functions}.rs`)

#### 4.5.1 Fields

```rust
pub struct FieldDef {
    pub id: &'static str,              // e.g. "px.close", namespaced `^[a-z]+(\.[a-z0-9_]+)+$`
    pub dataset: DatasetId,
    pub value_type: ValueType,         // F64 | I64 | Bool | Utf8 | Date
    pub unit: &'static str,            // "price", "shares", "currency", "currency_per_share", "ratio", "pct", ...
    pub pit: PitSemantics,             // MarketEvent | Bitemporal | Reference | Derived
    pub adjustment_sensitive: bool,    // requires an explicit adjustment mode
    pub params: &'static [ParamDef],   // field-specific params, e.g. period, offset, fiscal, year_end, review, stat, source
    pub meta: &'static [MetaKind],     // (A1) legal metadata accessors: Date | KnownAt | PeriodEnd | VintageId | Currency
    pub period_model: PeriodModel,     // (A1) None | Actual | Estimate
    pub derivation: Option<&'static str>, // SQQ expression for derived fields
    pub doc: &'static str,
}
pub const CATALOG_VERSION: &str = "squant.fields.v1";
```

Initial catalog (all must have docs and fixture tests): `px.open|high|low|close|volume|turnover|return` · `ca.dividend_cash|split_ratio` · `macro(series_id, include_preliminary=false)` · `fa.revenue|ebit|ebitda|net_income|eps_diluted|total_assets|total_equity|total_debt|operating_cash_flow|capex|shares_outstanding` with params `period = FY|FQ|LTM` (default `LTM`), `offset = 0..-20`, `calendarize = false` *(A1: plus `fiscal`, `year_end` and offset ranges, §4.6.7)* · derived `mkt.market_cap`, `val.pe`, `val.pb`, `val.ev_ebitda`, `qual.roe`, `qual.net_debt_ebitda` · `ref.name|asset_class|country|mic|sector|currency|lei|open_data_id` · `fx.close(pair)` (CUR instruments resolved through `entity_map`; backs the `currency` stage, else `CurrencyConversionUnavailable`) · `kpi(metric, review="human_verified")`. `sq.fields.search(text)` and `sq.fields.describe(id)` expose the catalog.

*(A1)* Additions:
- `est.eps|revenue|ebitda|ebit|net_income|dps` (`period_model = Estimate`, dataset `estimates_pit`, params of §4.6.7) and `est.target_price` (horizon metric: `fiscal_period = 'NONE'`; params `stat`, `source = consensus` only; `period`/`offset`/`fiscal` → `E222`).
- `member.weight` (F64, `ratio`), `member.quantity` (F64, `shares`), `member.market_value` (F64, `currency`) — universe-carried attributes of `holdings`/`portfolio`; `member.rank` (I64) — of `peers(..., scheme = "curated:<id>")`. Legal only under §4.6.8 rules, else `E232`.
- **Common per-field parameters** accepted by every field in addition to its own `params`: `dates`, `freq`, `fill`, `currency` (only for `unit ∈ {currency, currency_per_share, price}`, else `E243`), `scale` (only for `unit ∈ {currency, shares}`, else `E237`). Semantics in §4.6.5.
- Catalog invariant (test): no field id ends in a segment equal to a `META` name (`date`, `known_at`, `period_end`, `vintage_id`, `currency`) except where the field id itself is complete without it (`ref.currency` is a field; `ref.currency.known_at` is field + accessor); field namespaces and function namespaces (`ts`, `xs`) are disjoint; reserved namespaces `ta`, `user`, `seg`, `own`, `esg`, `rating` contain no entries.

#### 4.5.2 Function Registry *(A1)* (`src/catalog/functions.rs`)

```rust
pub enum Axis { Time, CrossSection, Scalar, Lookup, Universe, Stage, OutputOption, Meta }
pub struct FnParamDef { pub name: &'static str, pub ty: ParamType, pub required: bool, pub default: Option<&'static str>, pub doc: &'static str }
pub struct FnExample { pub sqq: &'static str, pub doc: &'static str }
pub struct FunctionDef {
    pub name: &'static str,            // "ts.avg", "xs.zscore", "rolling", "of", "holdings", "group by", "options.nulls", ".known_at", "abs"
    pub namespace: &'static str,       // "ts" | "xs" | "scalar" | "string" | "date" | "lookup" | "universe" | "stage" | "option" | "meta"
    pub axis: Axis,
    pub params: &'static [FnParamDef],
    pub returns: ReturnType,           // F64 | I64 | Bool | Utf8 | Date | Timestamp | SameAsArg(usize) | Universe | Stage
    pub alias_of: Option<&'static str>,// e.g. "zscore" -> Some("xs.zscore")
    pub datasets: &'static [DatasetId],// datasets that gate it (empty = none)
    pub pit: &'static str,             // one-line PIT statement copied from §4.7.1
    pub doc: &'static str,
    pub examples: &'static [FnExample],
}
pub const FUNCTIONS_VERSION: &str = "squant.functions.v1";
pub fn functions() -> &'static [FunctionDef];
pub fn functions_registry_json() -> &'static str; // built once (OnceLock), deterministic
```

- **Single source of truth:** the type checker resolves every function, universe constructor, stage keyword, `options` key and metadata accessor *only* through `functions()`; the registry and the language cannot drift (bidirectional set-equality test).
- **JSON export `squant.functions.v1`** (serde, sorted by `name`, stable key order, UTF-8, ≤ 256 KiB):
  ```json
  { "version": "squant.functions.v1", "catalog_version": "squant.fields.v1",
    "entries": [ { "name": "ts.avg", "namespace": "ts", "axis": "time",
                   "params": [ {"name": "x", "type": "num", "required": true, "default": null, "doc": "…"},
                               {"name": "w", "type": "window", "required": true, "default": null, "doc": "…"},
                               {"name": "min_obs", "type": "int", "required": false, "default": "1", "doc": "…"} ],
                   "returns": "f64", "alias_of": null, "aliases": ["rolling_mean"], "datasets": [],
                   "pit": "…", "doc": "…", "examples": [ {"sqq": "ts.avg(px.close, 20B)", "doc": "…"} ] } ] }
  ```
  `aliases` is the inverse of `alias_of`, computed. Every example is a complete SQQ expression or query that compiles against the all-datasets-present probe fixture (test).
- *(A1.1, P-2)* **Closed vocabulary of `squant.functions.v1`** (frozen as PR #82's `src/catalog/functions.rs` emits it; a new value is a new registry version or an amendment): a param's `type` ∈ {`num`, `any`, `bool`, `utf8`, `date`, `int`, `f64`, `window`, `reducer`, `by`, `string`, `universe`, `predicate`, `dbound`, `syntax`, `word`}; `returns` ∈ {`f64`, `i64`, `bool`, `utf8`, `date`, `timestamp`, `same_as_arg(<i>)` with `<i>` a decimal param index, `universe`, `stage`}; `axis` ∈ {`time`, `cross_section`, `scalar`, `lookup`, `universe`, `stage`, `output_option`, `meta`}; `namespace` ∈ {`ts`, `xs`, `scalar`, `string`, `date`, `lookup`, `universe`, `stage`, `option`, `meta`}. A param object has exactly the keys of the example above (`name`, `type`, `required`, `default`, `doc`): v1 has no variadic marker and no enumerated-choice field — allowed values of an enum-like param are stated in its `doc`. An M1 test asserts that every emitted value is in these lists. SPEC-0016's demo fixture uses only these values (SPEC-0016 §7).
- **Consumers:** control op `catalog.functions` (§4.9) returns it verbatim; `sq.fn.registry()` returns it as a `dict`; SPEC-0016 SQQ Builder/Reference panels and SPEC-0018 assistant consume it through `squant_control("catalog.functions", {})` and MUST NOT hard-code function lists.
- `query_hash = SHA-256(canonical AST JSON ‖ CATALOG_VERSION ‖ FUNCTIONS_VERSION)` *(A1: registry version added)*.

### 4.6 SQQ Language (`src/query/{lexer,parser,ast,typeck}.rs`)

#### 4.6.1 Grammar *(A1: complete EBNF; replaces the pre-A1 summary)*

UTF-8, ≤ 16 KiB, case-sensitive keywords; whitespace (space, tab, CR, LF) separates tokens (`#` below marks EBNF annotations, not SQQ syntax).

```
query      := stage ("|" stage)*
stage      := "universe" uexpr
            | "let" IDENT "=" expr
            | "where" expr
            | "select" item ("," item)*
            | "group" "by" gkey ("," gkey)*                                        (A1)
            | "dates" drange ["freq" FREQ] ["fill" fill]
            | "as_of" TIMESTAMP ["pit" ("rolling" | "fixed")] ["adjust" ADJ] ["currency" STRING]
            | "order" expr ["asc" | "desc"]
            | "limit" INT
            | "shape" ("long" | "wide")
            | "options" opt ("," opt)*                                              (A1)

uexpr      := uterm (("+" | "&" | "-") uterm)*          # union | intersection | difference, left-assoc
uterm      := "ids" "(" STRING ("," STRING)* ")"
            | "members" "(" STRING ")"
            | "watchlist" "(" STRING ")"
            | "saved" "(" STRING ")"
            | "screen" "(" uexpr "," expr ")"
            | "holdings" "(" STRING ["," "at" "=" dbound] ")"                       (A1)
            | "portfolio" "(" STRING ")"                                            (A1)
            | "peers" "(" STRING ["," "scheme" "=" STRING] ")"                      (A1)
            | "all" "(" ukwarg ("," ukwarg)* ")"                                    (A1)
            | "listing" "(" uexpr "," "mic" "=" STRING ")"                          (A1)
            | "primary" "(" uexpr ")"                                               (A1)
            | "(" uexpr ")"
ukwarg     := ("asset_class" | "country" | "mic" | "currency" | "sector") "=" strset
strset     := STRING | "(" STRING ("," STRING)* ")"

item       := [IDENT "="] expr
gkey       := [IDENT "="] expr
opt        := "nulls" "=" ("keep" | "drop_empty_rows" | "drop_any")
            | "sort" "=" ("date_id" | "id_date")
            | "date_format" "=" ("date" | "timestamp")
            | "scale" "=" ("none" | "k" | "m" | "bn" | "tn")
            | "addcols" "=" ("none" | "meta")

expr       := orexpr
orexpr     := andexpr ("or" andexpr)*
andexpr    := notexpr ("and" notexpr)*
notexpr    := "not" notexpr | cmpexpr
cmpexpr    := addexpr [ cmpop addexpr
                      | ["not"] "in" "(" literal ("," literal)* ")"
                      | ["not"] "between" addexpr "and" addexpr ]                   (A1)
cmpop      := "==" | "!=" | "<" | "<=" | ">" | ">="
addexpr    := mulexpr (("+" | "-") mulexpr)*
mulexpr    := powexpr (("*" | "/") powexpr)*
powexpr    := unary ["^" powexpr]                                                   (A1, right-assoc)
unary      := "-" unary | postfix
postfix    := primary ["." META]                                                    (A1)
primary    := literal
            | qualname ["(" [arg ("," arg)*] ")"]      # field ref, field call, function call, let name or select alias
            | ENUM                                     # typed by its parameter position (FQ, LTM, BF1, M, ...)
            | "all"                                    # (A1) expanding window marker; only where a window is expected
            | "(" expr ")"
qualname   := IDENT ("." IDENT)*
arg        := expr
            | IDENT "=" pvalue
pvalue     := drange | dbound | fill | expr            # parser tries drange, dbound, fill, then expr
META       := "date" | "known_at" | "period_end" | "vintage_id" | "currency"         (A1)

literal    := NUMBER | STRING | "true" | "false" | "null"
            | DATE | TIMESTAMP | FISCAL | DURATION                                   (A1: null, FISCAL, DURATION)
drange     := dbound ".." dbound
            | FISCAL ".." FISCAL                                                     (A1)
            | SINT ".." SINT                                                         (A1, offset ranges)
dbound     := DATE | TIMESTAMP | ["+" | "-"] DURATION                               (A1, relative bound)
fill       := "none" | "prev" ["(" INT ")"]                                          (A1: bare prev)

NUMBER     := DIGITS ["." DIGITS] [("e" | "E") ["+" | "-"] DIGITS] [MAG]            (A1: MAG)
MAG        := "k" | "m" | "bn" | "tn"                  # ×1e3, ×1e6, ×1e9, ×1e12; no whitespace before MAG
DURATION   := DIGITS DUNIT                                                           (A1)
DUNIT      := "B" | "D" | "W" | "M" | "Q" | "Y"       # weekdays, calendar days, weeks, months, quarters, years
FISCAL     := YEAR "Q" ("1" | "2" | "3" | "4") | "FY" YEAR                           (A1)
YEAR       := DIGIT DIGIT DIGIT DIGIT
DATE       := YEAR "-" DIGIT DIGIT "-" DIGIT DIGIT
TIMESTAMP  := RFC 3339 date-time with "Z" or a numeric offset
INT        := DIGITS                      SINT := ["-" | "+"] DIGITS
STRING     := '"' (any char except '"' and '\', or '\"', '\\') * '"'
IDENT      := [a-z_][a-z0-9_]*  that is not a keyword
ENUM       := [A-Z][A-Z0-9_]*   that is not a DURATION or FISCAL      (A1)
FREQ       := "D" | "W" | "M" | "Q" | "Y"
ADJ        := "raw" | "split_adjusted" | "total_return"
```

- **Lexing rules (A1):** longest match; `\d{4}Q[1-4]` and `FY\d{4}` lex as `FISCAL`; `\d+[BDWMQY]` not followed by an identifier character lexes as `DURATION`; `\d+(\.\d+)?(e[+-]?\d+)?(k|m|bn|tn)` lexes as `NUMBER` with magnitude. Durations are **upper-case**, magnitudes **lower-case**: `5m` = 5,000,000 and `5M` = five months. Any other letter suffix on a number is `E122`. `today`, `now` and `nan` are reserved words: `today`/`now` fail `E321`, `nan` fails `E122` (use `null`).
- **Keywords (A1 complete list):** `universe let where select group by dates freq fill as_of pit rolling fixed adjust currency order asc desc limit shape long wide options and or not in between true false null none prev at scheme mic ids members watchlist saved screen holdings portfolio peers all listing primary` plus the `opt` and `ukwarg` names. In `qualname` position a keyword followed by `.` or `(` is read as a name segment (e.g. `ref.currency`, `xs.count`).
- **Contexts (A1):** the `dates` stage accepts only `DATE`/`TIMESTAMP`/relative bounds (`E124` for fiscal or integer ranges); `FISCAL` ranges are legal only in `fiscal =`, integer ranges only in `offset =`. Lower-case enum values (`median`, `consensus`, `std` as a `rolling` reducer, option values) are `IDENT`s resolved against the parameter's enum; an `ENUM` or a parameter-enum word outside a parameter position fails `E223`.
- **Name resolution (A1):** a bare `IDENT` is a `let` binding, or — in `order` only — a `select`/`group by` alias (a name that is both fails `E125`); a `qualname` resolves first to the longest matching catalog field id, then to a registry function; a trailing segment equal to a `META` name after a complete field id is a metadata accessor (`px.close.known_at`). Unknown names fail `E221` with up to three nearest registry/catalog names in the hint.

Example: `universe screen(members("IDX:IBOV"), mkt.market_cap > 1bn) | select close = px.close, roe_z = xs.zscore(qual.roe, by = ref.sector) | dates 2020-01-01..2024-12-31 freq M | as_of 2024-12-31T21:00:00Z adjust total_return` *(A1: `1bn` and `xs.` spelling; the pre-A1 spelling `1e9`/`zscore` remains valid)*.

- One canonical AST (`QueryAst`, serde JSON `"squant.query.ast.v1"`, stable key order) is produced by both the text parser and the Python builder. *(A1)* No `v1` AST predates A1, so A1 constructs are part of `v1`. Canonicalisation: alias names are replaced by their `alias_of` target; `rolling(x, w, R)` becomes the same node as `ts.R(x, w)`; `portfolio("n")` becomes `holdings("PORT:n")`; `NTM` becomes `BF1`; `calendarize = true` becomes `year_end = "12-31"`; magnitudes are folded to plain F64; relative dates are kept **unresolved** in the AST (resolved values go to `CompiledQuery.params`), so the hash depends on the `as_of` stage, not on a resolved calendar.

#### 4.6.2 Literals, Relative Dates & Date Arithmetic *(A1)*

- **Relative bounds** resolve **once, at compile time, against the UTC calendar date of `as_of`** (`A = date(as_of)`), never against the wall clock: `-nD` = `A − n days`; `-nW` = `A − 7n days`; `-nM` = `A − n months`, `-nQ` = `A − 3n months`, `-nY` = `A − 12n months` (each clamped to the last day of the target month: 2024-03-31 `-1M` = 2024-02-29); *(A1-r2, M1-4; the rule text now matches the §7 table)* `0B` = `A` if `A` is a weekday, else the last weekday before `A`; `-nB` = the date reached by stepping back `n` weekdays from `0B` (so from Sunday 2024-03-31: `0B` = Friday 03-29, `-3B` = Tuesday 03-26); `0D` = `A`. A resolved bound after `A` (any `+` bound other than `+0`) fails `E320`. Resolved dates are shown by `explain`.
- **Per-date knowledge cut-off is unchanged:** a range ending at `A` still contributes to evaluation date `d` only values known at `eval_ts(d)` (rolling) or `as_of` (fixed) (§4.7), so a range that extends past `d` never leaks.
- **Absolute dates** in per-field `dates=` and `holdings(at=)` after `A` fail `E323` (the stage-level `dates` keeps the pre-A1 clamp `eval_ts(d) = min(as_of, …)`).
- **Date arithmetic:** `Date ± DURATION` (calendar rules above; `B` steps weekdays) → `Date`; `Date − Date` is not an operator (use `days_between`).
- **Comparison:** `x in (a, b, …)` / `x not in (…)` — all literals must share `x`'s type (`E236`); null `x` → null. `x between lo and hi` ≡ `x >= lo and x <= hi` (inclusive); inside `between` the first `and` binds to `between`.
- `null` is a typed-on-use literal; `if_else(c, a, null)` is the masking idiom.

#### 4.6.3 Stage Semantics & Evaluation Order *(A1)*

- `universe`, `dates`, `as_of`, `group by`, `order`, `limit`, `shape`, `options` appear at most once (`E120`); `let`, `where` (AND-combined) and `select` (concatenated) may repeat. Textual order is free; evaluation order is fixed: `as_of` → `dates` → `let` → `universe` (including `screen` predicates) → `where` → `group by` → `select` → `order` → `limit` → `shape` → `options`.
- **`let` (macro semantics):** a binding is an inlined expression, not a materialised value. It may be used in `screen(...)` predicates, `where`, `select`, `group by`, `order`, and other `let`s. Inside `screen(base, pred)`, every `xs.*` in `pred` (inlined bindings included) ranges over `base`'s members at that date; in `where`/`select` it ranges over the final universe. Cycles fail `E233`. `explain` prints the expanded form.
- **`order` / `limit`** apply **per evaluation date** (clarified by A1; true for grouped and ungrouped queries).
- **Output rows** (long shape): key columns `date` then `figi` (ungrouped) or the group keys (grouped, §4.6.6), then items in `select` order, then `_quality`. Items evaluated on different calendars (per-field `dates`/`freq`, §4.6.5) produce rows on the union of their dates; an item is null on dates outside its own calendar (no implicit fill).

#### 4.6.4 Functions & Reduction Axis *(A1: replaces the pre-A1 function list)*

Every function below is listed in the registry with the axis shown. `num` = F64 or I64 (I64 promoted to F64 where noted); `w` = window = `DURATION` or `all` (expanding from the earliest scanned date); `n` = positive `INT` (steps of the item's evaluation calendar).

**Time axis (`ts.*`, per instrument along time).** Window reducers evaluate their argument on the **base weekday calendar** over the trailing window `(d − w, d]` (or the last `n` weekdays for `nB`), skip nulls, and produce one value per (instrument, evaluation date `d`). Default `min_obs`: 2 for `std`, `var`, `corr`, `cov`, `beta`, `alpha`, `rsq`; 3 for `skew`; 4 for `kurt`; 1 otherwise; fewer non-null observations → null.

| Function | Signature → returns | Definition |
|---|---|---|
| `ts.avg`, `ts.sum`, `ts.min`, `ts.max`, `ts.median` | `(x: num, w [, min_obs: int])` → F64 | mean, sum, min, max, median (midpoint of two middles) |
| `ts.std`, `ts.var` | `(x: num, w [, min_obs])` → F64 | sample (ddof = 1) |
| `ts.skew`, `ts.kurt` | `(x: num, w [, min_obs])` → F64 | adjusted Fisher–Pearson skewness; excess kurtosis (pandas `skew`/`kurt` definitions) |
| `ts.quantile` | `(x: num, q: f64 ∈ [0,1], w [, min_obs])` → F64 | linear interpolation (pandas/NumPy default) |
| `ts.first`, `ts.last` | `(x: any, w)` → same as `x` | first / last non-null observation in window |
| `ts.count` | `(x: any, w)` → I64 | non-null count |
| `ts.product` | `(x: num, w [, min_obs])` → F64 | product |
| `ts.cagr` | `(x: num, w [, min_obs])` → F64 | `(last/first)^(365.25/days) − 1`, `days` = days between the first and last non-null observation dates; null if `first ≤ 0` or `days = 0` |
| `ts.cumsum`, `ts.cumprod`, `ts.cummax`, `ts.cummin` | `(x: num)` → F64 | expanding from the item's first evaluation date |
| `ts.lag` | `(x: any, n)` → same | value `n` evaluation steps earlier |
| `ts.diff`, `ts.pct_change` | `(x: num [, n = 1])` → F64 | `x − lag(x, n)`; `x / lag(x, n) − 1` |
| `ts.ret` | `(n [, x = px.close])` → F64 | price return over `n` steps under the query adjustment (adjustment-sensitive) |
| `ts.cumret` | `([x = px.return])` → F64 | `Π(1 + x) − 1` expanding from the first evaluation date |
| `ts.ewm` | `(x: num, halflife: int)` → F64 | exponentially weighted mean over evaluation steps, `adjust = true` (pandas) |
| `ts.corr`, `ts.cov` | `(x: num, y: num, w [, min_obs])` → F64 | Pearson correlation; sample covariance; pairwise-complete observations |
| `ts.beta`, `ts.alpha`, `ts.rsq` | `(y: num, x: num, w [, min_obs])` → F64 | OLS of `y = α + β·x` on pairwise-complete observations: slope, intercept (per observation period, not annualised), R² |
| `rolling` | `(x: num, w, R [, min_obs])` → F64 | generic spelling; `R ∈ {avg, sum, min, max, median, std, var, skew, kurt, first, last, count, product, cagr}`; canonicalised to `ts.R(x, w)` |

**Cross-section axis (`xs.*`, per evaluation date across the current universe, optional `by = key` or `by = (key, …)`).**

| Function | Signature → returns | Kind / definition |
|---|---|---|
| `xs.rank` | `(x: num [, by])` → F64 | transform; ascending, ties = average, 1-based (pandas `rank(method="average")`) |
| `xs.pct_rank` | `(x: num [, by])` → F64 | transform; pandas `rank(pct=True)` |
| `xs.zscore`, `xs.demean` | `(x: num [, by])` → F64 | transform; `(x − mean)/std` (ddof = 1); `x − mean` |
| `xs.winsorize` | `(x: num, p: f64 ∈ (0, 0.5) [, by])` → F64 | transform; clip at the `p` and `1 − p` quantiles (linear) |
| `xs.bucket` | `(x: num, n: int ≥ 2 [, by])` → I64 | transform; equal-count buckets `1..n` (pandas `qcut` codes + 1) |
| `xs.neutralize` | `(x: num, by)` → F64 | transform; residual of `x` on group dummies (`by` required) |
| `xs.top`, `xs.bottom` | `(x: num, n: int [, by])` → Bool | transform; true for the `n` largest / smallest (ties broken by FIGI ascending) |
| `xs.avg`, `xs.sum`, `xs.median`, `xs.min`, `xs.max`, `xs.std`, `xs.var`, `xs.skew`, `xs.kurt` | `(x: num [, by])` → F64 | aggregate (same estimators as `ts.*`) |
| `xs.count` | `(x: any [, by])` → I64 | aggregate; non-null count |
| `xs.quantile` | `(x: num, q: f64 ∈ [0,1] [, by])` → F64 | aggregate |
| `xs.wavg` | `(x: num, w: num [, by])` → F64 | aggregate; `Σwx / Σw` over rows where both non-null |
| `xs.corr`, `xs.cov` | `(x: num, y: num [, by])` → F64 | aggregate; across instruments at the date |

Aggregates **broadcast** (each row receives its group's value) in ungrouped queries and **collapse** to one row per group under `group by` (§4.6.6). Nesting across axes is legal and evaluated inside-out (`ts.avg(xs.zscore(x), 20B)`: daily z-score, then time mean; `xs.zscore(ts.last(x, 5B))`).

*(A1-r2, M1-5)* **`xs.*` inside a `ts.*` window.** For each observation date `t` in the window of evaluation date `d`, the cross-section is the query universe's membership **valid at `t`** (survivorship-free: an instrument removed between `t` and `d` still counts at `t`; one added after `t` does not), with membership rows and inputs **as known at the cut-off of `d`** (the window rule of §4.7.1). This never uses a row known after that cut-off, and it never back-fills today's members into past cross-sections. For `screen(...)`, `by =` keys and `member.*`, the value valid at `t` is used under the same cut-off.

**Lookup axis:** `of(id: STRING, x)` — §4.6.9.

**Scalar (element-wise).** Math: `abs`, `sign`, `sqrt`, `exp`, `log` (natural), `log10`, `ceil`, `floor`, `round(x [, digits = 0])` (half away from zero), `mod(a, b)` (sign of dividend), `pow(a, b)` (≡ `^`), `clip(x, lo, hi)`, `least(a, b, …)`, `greatest(a, b, …)`. Null handling: `coalesce(a, b, …)`, `if_else(cond, a, b)` (`a`/`b` may be `null`), `is_null(x)`. String (no regex): `lower(s)`, `upper(s)`, `len(s)` → I64, `contains(s, sub)`, `starts_with(s, p)`, `ends_with(s, p)` → Bool, `concat(a, b, …)` → Utf8. Date: `year(d)`, `quarter(d)`, `month(d)`, `day(d)`, `weekday(d)` (1 = Monday … 7 = Sunday) → I64, `days_between(a, b)` → I64 (`b − a`), `eval_date()` → Date (the evaluation date `d`).

**Un-namespaced names — final decision (A1):** the pre-A1 names are **kept permanently as aliases (not deprecated) only where they denote exactly one axis**, and are canonicalised to the namespaced form in the AST (identical `query_hash`):
`lag→ts.lag`, `diff→ts.diff`, `pct_change→ts.pct_change`, `ret→ts.ret`, `cumret→ts.cumret`, `ewm→ts.ewm`, `rolling_mean(x, n)→ts.avg(x, nB)`, `rolling_std→ts.std`, `rolling_sum→ts.sum`, `rolling_min→ts.min`, `rolling_max→ts.max` (all with `nB`), `rank→xs.rank`, `pct_rank→xs.pct_rank`, `zscore→xs.zscore`, `demean→xs.demean`, `winsorize→xs.winsorize`, `bucket→xs.bucket`, `neutralize→xs.neutralize`.
The pre-A1 bare aggregates **`avg`, `sum`, `median`, `count`, `min`, `max`, `wavg` are axis-ambiguous and are rejected** with `E220 AmbiguousReductionAxis`, whose hint names both spellings (e.g. `ts.avg(x, <window>)` or `xs.avg(x)`). Rule: a bare name is accepted iff the registry gives it exactly one `alias_of`. *(This replaces the pre-A1 bare aggregate form; it is a grammar change, not a relaxed criterion.)*

#### 4.6.5 Per-Field Parameters & Metadata Accessors *(A1)*

- **Override rule:** a field call `f(p = v, …)` overrides the query-level `dates`/`freq`/`fill` stage and the `as_of … currency` option **for that item only**; field-specific params (`period`, `offset`, `fiscal`, `year_end`, `review`, `stat`, `source`) are as in §4.5/§4.6.7. Unknown params `E222`, wrong value types `E223`, repeated params `E125`.
- `dates = drange | dbound` — the item's own evaluation dates (a single bound = one date); `freq = FREQ` — samples the item on its own calendar inside its dates; `fill = none | prev | prev(n)` — carry the last non-null value forward up to `n` evaluation steps (bare `prev` ≡ `prev(260)`; *(A1-r2, M1-2)* `1 ≤ n ≤ 7,830`, else `E109`; the same bound applies to the stage-level `fill`), rows filled are flagged in `_quality` (`filled`); `currency = "ISO"` — converts with `fx.close` at the value's observation date as known by the same cut-off (else `CurrencyConversionUnavailable`); `scale = k|m|bn|tn` — divides by 1e3/1e6/1e9/1e12 and records `squant.scale` in that column's Arrow field metadata (presentation only).
- **Inside a `ts.*` reducer**, an argument's own `dates` bounds the observations available to the window; its `freq` is ignored (reducers always use the base weekday calendar; `explain` notes it).
- **Metadata accessors** `x.META` apply only to a field reference (with or without params), never to an arbitrary expression (`E231`), and only if the field lists that `MetaKind` (`E231`): `.date` (Date — observation date of the supplying row), `.known_at` (Timestamp ns UTC — `known_at`/`known_at_ns` of the supplying row), `.period_end` (Date — `Actual`/`Estimate` fields), `.vintage_id` (Utf8 — bitemporal datasets), `.currency` (Utf8 — fields with a currency). The accessor returns the metadata of **the same row that supplied the value at `d`** (after `fill`), so `.known_at ≤ eval_ts(d)` (rolling) / `≤ as_of` (fixed) by construction.

#### 4.6.6 Grouped Output (`group by`) *(A1)*

- `group by k1 [, k2 …]` collapses each evaluation date's universe (after `where`) to **one row per distinct key tuple per date**. Keys must be `Utf8`, `I64`, `Bool` or `Date` (`E225`; bucket F64 values with `xs.bucket` or `round`). A null key forms its own group. ≤ 8 keys.
- Every `select` item of a grouped query must be an `xs.*` aggregate (possibly of transforms, `xs.avg(xs.zscore(x))`), a constant, or a key alias (`E224`); aggregates inside a grouped query take no `by=` (`E241`). `order` may reference keys and items. `shape wide` with `group by` fails `E226`.
- Output columns: `date`, then key columns (alias, else the canonical expression text), then items, then `_quality`. No `figi` column.

#### 4.6.7 Fiscal Periods, Calendarisation & Estimates *(A1)*

- **Actuals (`fa.*`):** `period = FY | FQ | LTM` (default `LTM`); exactly one of `offset = SINT | SINT..SINT` (`0` = latest period known at `d`, negative = earlier; range ≤ 40 periods; `offset > 0` → `E322`) or `fiscal = FISCAL | FISCAL..FISCAL` (absolute issuer-labelled period; `2023Q3` requires `period = FQ`, `FY2022` requires `period = FY`, else `E223`; both given → `E230`). `period = NTM|BF1|BF2` on `fa.*` → `E229`.
- **Multi-period output:** an `offset`/`fiscal` range returns **one row per period** with extra key columns `fiscal_year` (I64), `fiscal_period` (Utf8) and `period_end` (Date) after `figi`. Requires `shape long` (`E227`). All multi-period items of one query must have the same period spec (`E228`); a multi-period item inside a `ts.*`/`xs.*` argument fails `E244`. Periods not yet reported at `d` appear with a null value and `_quality = 'not_yet_reported'` (never fabricated).
- **Calendarisation:** `year_end = "fiscal" | "MM-DD"` (default `"fiscal"`; pre-A1 `calendarize = true` ≡ `"12-31"`). A calendarised year `Y` ending `MM-DD` = sum of the four fiscal quarters whose `period_end` falls in `(Y−1-MM-DD, Y-MM-DD]` for flow metrics, the last quarter with `period_end ≤ Y-MM-DD` for stock metrics; fewer quarters → null with `_quality = 'calendarize_insufficient'`. Labels become `FY<Y>` on the calendar basis.
- **Estimates (`est.*`, dataset `estimates_pit`, optional):** params `stat = mean | median | high | low | count | std` (default `mean`), `source = consensus | guidance` (default `consensus`), `period = FY | FQ | NTM | BF1 | BF2` (default `FY`; `NTM` ≡ `BF1`), exactly one of `offset = INT | INT..INT` (forward index, `1..5` for `FY`, `1..8` for `FQ`; `≤ 0` → `E223`) or `fiscal = FISCAL | range`, plus the common params.
  - **FY1/FQ1 at `d`:** the earliest period of the requested kind that has an `estimates_pit` row known by the cut-off and **no** `fundamentals_pit` actual known by the cut-off; if `fundamentals_pit` is absent, the earliest with `period_end ≥ d`, flagged `_quality = 'fy1_period_end_rule'`. `offset = k` = the k-th such period.
  - *(A1-r2, M1-3)* **When an actual "exists".** An actual exists for (entity, period) at `d` iff `fundamentals_pit` holds **at least one row, of any `metric`,** with the entity's `open_data_id`, that `fiscal_year`, a matching `fiscal_period` (`'FY'` for `period = FY`; `'Q1'`…`'Q4'` for `FQ`), and `known_at ≤` the cut-off. The test reads the whole dataset with only these predicates. It never depends on which other fields, metrics or items the query selects, on projection pushdown, or on the estimate's own `metric`. So the FY1 choice for an entity at `d` is the same in every query (invariance criterion, §7).
  - **Blended `BFn`:** `w = clamp(days(period_end(FYn) − d) / 365, 0, 1)`; `BFn = w·FYn + (1 − w)·FY(n+1)`. Only `stat ∈ {mean, median}` (`E242`); a missing component → null, `_quality = 'blend_incomplete'`.
  - Value = the chosen `stat` column of the **latest snapshot** per (entity, metric, fiscal_year, fiscal_period, source) known by the cut-off. Revision series are ordinary `ts.*` over the field (`ts.pct_change(est.eps(offset = 1), 3)`).
  - No row is ever synthesised; `stat = count` of an absent snapshot is null, not 0.

#### 4.6.8 Universes *(A1 additions)*

Membership is evaluated per evaluation date (pre-A1 rule); every new universe is dataset-gated (`DatasetUnavailable { dataset }` when absent) and limited to 20,000 members per date at run time (`E420 UniverseTooLarge`, hint: add `screen(...)` or narrow `all(...)` kwargs).

| Constructor | Dataset | Members at `d` | Carried attributes |
|---|---|---|---|
| `holdings("ODI:<holder>" [, at = dbound])` | `holdings_pit` | positions of the disclosure with the greatest `report_date ≤ (at ?? d)` among rows visible at the cut-off (latest `vintage_id` per `report_date`) | `member.weight` (given `weight`, else `market_value / Σ market_value` of that disclosure, else null with `_quality = 'weight_unavailable'`), `member.quantity`, `member.market_value` |
| `holdings("PORT:<name>" [, at = dbound])` ≡ `portfolio("<name>")` (no `at`) | `portfolios` | positions in force at *(A1-r2, M1-1; was `(at ?? d)`, a look-ahead under `rolling`)* `least(at ?? d, d)` under `pit rolling`, `(at ?? d)` under `pit fixed`: ledger cumulative quantity ≠ 0 (or model snapshot rows) with `effective_date ≤` that date | `member.weight` (snapshot weight, else `quantity·px.close(raw)` share of the total), `member.quantity`; rows carry `_quality = 'unversioned_user_data'`. *(A1-r2, M1-5)* A position with no `px.close(raw)` visible at the cut-off gets `weight = null` and `_quality` `weight_unavailable`. The other weights are **renormalised** over the priced positions only (they sum to 1), and every row of that date also carries `weights_partial`. |
| `peers("FIGI:<anchor>" [, scheme = "sector"])` | `entity_map` | instruments with the anchor's `sector` and `asset_class` as known at the cut-off, anchor excluded; null anchor sector → empty | — |
| `peers("FIGI:<anchor>", scheme = "curated:<id>")` | `peers` | `peer_figi` rows for the anchor and scheme `<id>` valid at `d` | `member.rank` |
| `all(asset_class = …, country = …, mic = …, currency = …, sector = …)` (≥ 1 kwarg) | `entity_map` | instruments valid at `d` whose attributes match every kwarg (value or set) | — |
| `listing(u, mic = "<MIC>")` | `entity_map` | for each member of `u`: instruments sharing its non-null `open_data_id`, valid at `d`, listed on `mic`; a member with null `open_data_id` is kept iff its own `mic` matches | — |
| `primary(u)` | `entity_map`, `raw_ohlcv` | per `open_data_id`, the instrument with the highest median `px.turnover` over the 63 weekdays ending `d` (ties: FIGI ascending); members with null `open_data_id` map to themselves | — |

- A holder literal other than `ODI:`/`PORT:` fails `E240`; `at` after `as_of` fails `E320`/`E323`.
- `member.*` is legal only when the query's top-level `uexpr` is a single `holdings`/`portfolio`/`peers` term, optionally wrapped in `screen(...)` (`E232` otherwise, including after set operations); the output of such a query always includes `weight` (holdings/portfolio) after `figi`.
- `listing`/`primary` currently act as identity mappings in production because SPEC-0029 C6 keeps `open_data_id` null until SPEC-0025 CS-10; `explain` reports the number of unmapped members.

#### 4.6.9 Benchmark Lookup *(A1)*

- `of(id, x)` evaluates `x` for the single instrument `id` (a `"FIGI:…"` literal; anything else `E235`) at each evaluation date and broadcasts the value to every row of that date. `x` may contain `ts.*` and scalar functions but no `xs.*` (`E238`) and no `member.*` (`E232`). The looked-up instrument need not be in the universe. ≤ 16 distinct `of` instruments per query.
- The name `of` is used instead of `ref(...)` because `ref.*` is already the reference-data field namespace.
- Typical: `ts.beta(px.return, of("FIGI:<BENCH>", px.return), 252B)`.

#### 4.6.10 Output Options (`options` stage) *(A1)*

Presentation only — no effect on values, PIT or `data_fingerprint`; part of the AST and `query_hash`.

- `nulls = keep` (default) | `drop_empty_rows` (drop rows where every item is null) | `drop_any`.
- `sort = date_id` (default: date, then FIGI or group keys, ascending) | `id_date`. With an `order` stage, rows are date-major and ordered by `order` within each date; `sort = id_date` together with `order` fails `E239`.
- `date_format = date` (default, `date` column Date32) | `timestamp` (`date` column = `eval_ts(d)` as Timestamp ns UTC).
- `scale = none` (default) | `k | m | bn | tn` — applied to every item that is a bare field reference with `unit ∈ {currency, shares}` and no per-field `scale`; other items untouched.
- `addcols = none` (default) | `meta` — for each bare field item `name`, adds every legal metadata accessor as `name__date`, `name__known_at`, `name__period_end`, `name__vintage_id`, `name__currency` (Rule **D5** provenance).

#### 4.6.11 Reference Queries *(A1: 12 parity queries added to the 12 pre-A1 reference queries)*

`<A>`, `<B>`, `<C>`, `<BENCH>`, `<FUND>` and `<LEI>` are bound to synthetic identifiers in `tests/fixtures/query/ids.toml`; `T` = `2026-12-04T21:00:00Z`. *(A1-r2)* Every query compiles against the all-datasets-present probe plus the saved universe `excluded` = `ids("FIGI:<C>")`.

*(A1-r2, M1-4)* **The twelve pre-A1 reference queries are frozen as written here** (the pre-A1 Spec never listed them; this text is taken verbatim from `tests/fixtures/query/reference_queries.toml` on PR #82, which is the contract for the goldens):

- **Q01** `universe ids("FIGI:<A>") | select close = px.close | dates 2024-01-01..2024-12-31 | as_of 2024-12-31T21:00:00Z adjust total_return`
- **Q02** `universe members("IDX:IBOV") | select c = px.close, v = px.volume, r = px.return | as_of T adjust split_adjusted`
- **Q03** `universe screen(members("IDX:IBOV"), mkt.market_cap > 1e9) | select close = px.close, roe_z = zscore(qual.roe, by = ref.sector) | dates 2020-01-01..2024-12-31 freq M | as_of 2024-12-31T21:00:00Z adjust total_return`
- **Q04** `universe members("IDX:IBOV") | where val.pe > 0 | select pe = val.pe, pb = val.pb, ev = val.ev_ebitda | order pe asc | limit 20 | as_of T adjust raw`
- **Q05** `universe ids("FIGI:<A>") | select cpi = macro("BR_IPCA"), cpi_p = macro("BR_IPCA", include_preliminary = true) | dates -2Y..0D freq M | as_of T pit fixed`
- **Q06** `universe ids("FIGI:<A>", "FIGI:<B>") | select rev = fa.revenue, rev_fy = fa.revenue(period = FY, offset = -1), ni = fa.net_income(period = FQ) | as_of T`
- **Q07** `universe ids("FIGI:<A>") | select r21 = ret(21), m20 = rolling_mean(px.close, 20), sd = rolling_std(px.return, 63), cr = cumret(), lg = lag(px.close, 1), d = diff(px.close, 5), e = ewm(px.return, 10) | dates -1Y..0D | as_of T adjust total_return`
- **Q08** `universe members("IDX:IBOV") | select rk = rank(val.pe), pr = pct_rank(val.pe), dm = demean(px.return), w = winsorize(val.pe, 0.05), b = bucket(mkt.market_cap, 5), n = neutralize(px.return, by = ref.sector) | as_of T adjust raw`
- **Q09** `universe (members("IDX:IBOV") + watchlist("core")) - saved("excluded") | select c = px.close | as_of T adjust raw`
- **Q10** `universe ids("FIGI:<A>", "LEI:<LEI>") | select k = kpi("net_debt", review = "any"), dv = ca.dividend_cash, sp = ca.split_ratio | dates -1Y..0D | as_of T`
- **Q11** `universe ids("FIGI:<A>", "FIGI:<B>") | select c = px.close | dates -3M..0D freq W fill prev(5) | shape wide | as_of T pit fixed adjust split_adjusted`
- **Q12** `universe ids("FIGI:<A>") | select name = ref.name, cur = ref.currency, usdbrl = fx.close("USDBRL"), c = px.close | as_of T adjust raw currency "USD"`

A1 parity queries:


- **Q13** `universe screen(members("IDX:IBOV"), z > 2) | let z = xs.zscore(ts.last(px.close, 5B), by = ref.sector) | select z, pe = val.pe | as_of T adjust split_adjusted`
- **Q14** `universe members("IDX:IBOV") | select eps = fa.eps_diluted(period = FQ, offset = -8..0) | as_of T | shape long`
- **Q15** `universe ids("FIGI:<A>") | select rev = fa.revenue(period = FY, fiscal = FY2019..FY2023, year_end = "12-31"), filed = fa.revenue(period = FY, fiscal = FY2019..FY2023, year_end = "12-31").known_at | as_of T`
- **Q16** `universe members("IDX:IBOV") | select eps_ntm = est.eps(period = NTM, stat = median), rev3 = ts.pct_change(est.eps(period = FY, offset = 1), 3) | dates -12M..0D freq M | as_of T`
- **Q17** `universe holdings("ODI:<FUND>") | group by ref.sector | select w = xs.sum(member.weight), n = xs.count(member.weight) | dates -1Y..0D freq Q | as_of T`
- **Q18** `universe portfolio("core_br") | select q = member.quantity, close_usd = px.close(currency = "USD", fill = prev) | as_of T adjust raw`
- **Q19** `universe peers("FIGI:<A>", scheme = "sector") & all(country = "BR", asset_class = "equity") | select mcap = mkt.market_cap(currency = "USD", scale = bn) | order mcap desc | limit 10 | as_of T adjust raw`
- **Q20** `universe primary(members("IDX:IBOV")) | select b = ts.beta(px.return, of("FIGI:<BENCH>", px.return), 252B), r2 = ts.rsq(px.return, of("FIGI:<BENCH>", px.return), 252B) | dates -3Y..0D freq M | as_of T adjust total_return`
- **Q21** `universe members("IDX:IBOV") | select vol = rolling(px.return, 63B, std), c = ts.corr(px.return, of("FIGI:<BENCH>", px.return), 126B), sk = ts.skew(px.return, 1Y), q05 = ts.quantile(px.return, 0.05, 1Y) | dates -2Y..0D freq M | as_of T adjust total_return`
- **Q22** `universe screen(all(asset_class = "equity", country = ("BR", "US")), mkt.market_cap(currency = "USD") between 2bn and 10bn and ref.currency in ("BRL", "USD") and contains(lower(ref.name), "energia")) | select name = ref.name, cap = mkt.market_cap(currency = "USD") | options nulls = drop_any, scale = m | as_of T adjust raw`
- **Q23** `universe members("IDX:IBOV") | group by s = ref.sector, b = xs.bucket(mkt.market_cap, 5) | select pe_med = xs.median(val.pe), pe_q90 = xs.quantile(val.pe, 0.9), n = xs.count(val.pe) | dates -1Y..0D freq Q | as_of T adjust raw`
- **Q24** `universe members("IDX:IBOV") | select c = px.close(dates = -1M..0D, fill = prev), c_known = px.close.known_at, eps_v = fa.eps_diluted(period = FY).vintage_id, y = year(eval_date()), up = ts.last(px.close, 5B) / ts.first(px.close, 5B) - 1 | options addcols = meta, date_format = timestamp | as_of T adjust split_adjusted`

#### 4.6.12 Limits & Error Codes

- Limits (compile-time `QueryError::QueryTooLarge`): ≤ 64 select items, ≤ 32 `let` bindings, ≤ 20,000 universe instruments, estimated output ≤ 50,000,000 cells. *(A1)* Also: ≤ 8 group keys; ≤ 16 arguments per call; ≤ 12 named params per field call; ≤ 1,000 literals per `in` list; string literals ≤ 256 bytes; period ranges ≤ 40 periods; ≤ 16 distinct `of` instruments; `let`-expanded AST ≤ 20,000 nodes and depth ≤ 64. *(A1-r2, M1-4; was listed here as `QueryTooLarge`)* Windows longer than `30Y` / `7830B` fail **`E121 InvalidDuration`**, not `QueryTooLarge`. Multi-period items multiply the row estimate by the period count. `QueryTooLarge` and `E420` carry a rewrite hint (add `group by`, `limit`, a narrower `screen`, or a shorter `dates`).
- *(A1-r2, M1-2)* **Range and robustness rules (binding on M1).**
  - **Representable instants.** `as_of`, every `DATE`/`TIMESTAMP` literal, every resolved relative or per-field bound, every calendar date and every `eval_ts(d)` MUST be representable as `i64` nanoseconds since the Unix epoch (1677-09-21T00:12:43.145224192Z … 2262-04-11T23:47:16.854775807Z). Otherwise compilation fails with `E127 DateOutOfRange` and the span of the literal or stage that produced the value.
  - **An error path never widens a knowledge cut-off.** No conversion may saturate, default or clamp a cut-off upward (e.g. to `i64::MAX`). Any value that cannot be computed exactly is a compile error.
  - **Nesting depth.** The parser itself enforces depth ≤ 64 for parentheses, unary chains, calls and universe terms, and fails `E400 QueryTooLarge` at the 65th level, before recursing further. So no input ≤ 16 KiB can exhaust the stack, whatever typeck would later reject.
  - **Bounded counts, with checked arithmetic.** `fill prev(n)` and stage `fill`: `1 ≤ n ≤ 7,830`; `ts.lag`/`diff`/`pct_change`/`ret` `n` and `ts.ewm` `halflife`: `1 ≤ n ≤ 7,830`; `offset` ranges: ≤ 40 periods and `|offset| ≤ 400`; `limit`: `1 ≤ n ≤ 20,000`; `xs.top`/`xs.bottom` `n`: `1 ≤ n ≤ 20,000`; `xs.bucket` `n`: `2 ≤ n ≤ 1,000`. A violation fails `E109 InvalidInteger` (`E121` for windows). Every date, step and window computation uses checked arithmetic, and overflow is the same error.
  - **Integer literals.** A digits-only literal (no `.`, exponent or magnitude) above `i64::MAX` fails `E122 InvalidNumericLiteral`; it never becomes a float. Literals with `.`, an exponent or a magnitude are `F64` as before.
  - **Never panic.** `compile` returns `Ok` or a `QueryError` for every input ≤ 16 KiB (UTF-8 or not). It never panics, aborts or overflows the stack (§7 fuzz criterion).
  - *(A1-r3, MF-7)* **`let` expansion is bounded before it grows.** Because `let` is a macro (§4.6.3), 32 bindings that each use the previous one twice would expand to about 2³² nodes. The compiler therefore computes, before materialising any expansion, each binding's expanded node count and depth in dependency order (`size(let_i)` = its own nodes with every reference to `let_j` counted as `size(let_j)`; depth likewise), with checked `u64` arithmetic, and the same for every stage that references bindings. If any count exceeds 20,000 nodes or depth 64 — or the arithmetic overflows — compilation fails **`E400 QueryTooLarge`** with the span of the first binding or reference that crosses the cap, and nothing is expanded. Expansion runs only after the check passes, so its time and memory are bounded by the caps.
  - *(A1-r3, MF-7)* **The AST-JSON path has the same bounds.** Sandboxed code reaches the host through `query.compile` with canonical AST JSON (§4.8), not text, so the parser's checks never see it. The AST-JSON reader (`squant.query.ast.v1` → `QueryAst`, M1, in `src/query/ast.rs`) applies, in this order, before any recursive work: (1) byte length ≤ **256 KiB**; (2) an iterative pre-scan of the bytes (no recursion; string contents skipped) that counts JSON nesting depth and JSON values and fails at the first crossing of **depth `D_max`** or **200,000 values**, where `D_max` is the JSON nesting of the deepest canonical AST of depth 64, computed from the schema and frozen by the M1 implementer in the PR body; (1)–(2) fail **`E421 AstInputTooLarge`** with the byte offset as span. (3) `serde_json` deserialization: its recursion limit (128) stays enabled if `D_max ≤ 128`; otherwise it is disabled (`unbounded_depth`) only because (2) already bounds the depth, and deserialization runs on a thread whose stack is sized for `D_max` (recorded). A schema mismatch fails `E405 InvalidAst` as before. (4) On the resulting `QueryAst`, the parser's own depth ≤ 64 and node ≤ 20,000 checks (`E400`), then the `let` check above. The host-service request payload cap (1 MiB, SPEC-0009 §4.6) applies before all of this.
- Errors carry byte span + stable code (`E1xx` syntax, `E2xx` type, `E3xx` PIT, `E4xx` dataset/resource) for UI and AI-assistant consumption, and *(A1)* an optional `hint: String` (≤ 512 bytes, no literal values — Rule S5). *(A1)* Code allocation: pre-A1 variants use `E100–E119`, `E200–E219`, `E300–E319` (`E301`–`E303` fixed in §4.7), `E400–E419`; A1 variants use `E120–E139`, `E220–E259`, `E320–E339`, `E420–E439`. Codes are never reused or renumbered.

*(A1-r2, M1-4)* **Pre-A1 codes, frozen as allocated by PR #82** (the pre-A1 Spec reserved the ranges but listed no codes; code → variant → meaning, never renumbered):

| Code | Variant | Meaning |
|---|---|---|
| `E100` | `UnexpectedToken` | a token that the grammar does not allow at this position |
| `E101` | `UnexpectedEnd` | the query ended where more input was required |
| `E102` | `InvalidCharacter` | a character that starts no SQQ token |
| `E103` | `UnterminatedString` | a string literal without its closing quote or with a bad escape |
| `E104` | `QueryTextTooLong` | query text larger than 16 KiB |
| `E105` | `InvalidTimestamp` | malformed RFC 3339 timestamp, or a date where a timestamp is required |
| `E106` | `InvalidDate` | malformed or impossible calendar date |
| `E107` | `MissingUniverse` | the query has no `universe` stage |
| `E108` | `MissingSelect` | the query has no `select` item |
| `E109` | `InvalidInteger` | an integer that is negative, fractional or out of range where a count is required (*(A1-r2)* incl. the bounds of §4.6.12) |
| `E200` | `TypeMismatch` | operand or argument of the wrong type |
| `E201` | `NonCanonicalIdentifier` | identifier literal without a canonical prefix (bare ticker) |
| `E202` | `InvalidIdentifier` | canonical identifier literal whose body fails validation |
| `E203` | `ArityMismatch` | wrong number of positional arguments |
| `E204` | `NotAField` | parameters or a call applied to something that is not a field or function |
| `E301` | `MissingAsOf` | no `as_of` stage and no `as_of=` argument (§4.7) |
| `E302` | `ConflictingAsOf` | `as_of` stage and `as_of=` argument disagree (§4.7) |
| `E303` | `MissingAdjustment` | adjustment-sensitive field without an explicit adjustment mode (§4.7) |
| `E304` | `FieldNotPointInTimeSafe` | field whose dataset carries no `known_at` column |
| `E305` | `AsOfAboveCeiling` | `as_of` later than the job's `as_of_ceiling` |
| `E400` | `QueryTooLarge` | a compile-time size limit is exceeded (*(A1-r2)* incl. parser depth) |
| `E401` | `DatasetUnavailable` | a needed optional dataset is absent from the store |
| `E402` | `CurrencyConversionUnavailable` | currency conversion needs `entity_map` FX instruments |
| `E403` | `SavedUniverseUnavailable` | `saved(...)` names a universe the host did not provide |
| `E404` | `CatalogUnavailable` | the embedded field catalog failed to load |
| `E405` | `InvalidAst` | canonical AST JSON that does not match `squant.query.ast.v1` |

A1 codes:

| Code | Variant *(A1)* | Trigger |
|---|---|---|
| `E120` | `DuplicateStage` | a single-occurrence stage repeated |
| `E121` | `InvalidDuration` | zero/oversized duration, `B` where calendar units required, or vice versa |
| `E122` | `InvalidNumericLiteral` | unknown magnitude suffix, `nan` |
| `E123` | `InvalidFiscalLiteral` | `2023Q5`, `FY99` |
| `E124` | `InvalidRange` | mixed bound kinds, `lo > hi` |
| `E125` | `DuplicateParameter` | same param/option twice |
| `E126` | `InvalidOption` | unknown `options` key or value |
| `E127` *(A1-r2, new)* | `DateOutOfRange` | a date, timestamp, resolved bound, calendar date or `eval_ts` not representable as `i64` nanoseconds since the epoch |
| `E220` | `AmbiguousReductionAxis` | bare `avg`/`sum`/`median`/`count`/`min`/`max`/`wavg` |
| `E221` | `UnknownFunction` | name absent from catalog/registry (hint: nearest names) |
| `E222` | `UnknownParameter` | param not declared for the field/function |
| `E223` | `ParameterTypeMismatch` | wrong value kind (e.g. `fiscal = 2023Q3` with `period = FY`, `offset = 0` on `est.*`) |
| `E224` | `NonAggregateInGroup` | non-aggregate item under `group by` |
| `E225` | `InvalidGroupKey` | F64 or Timestamp key |
| `E226` | `GroupShapeUnsupported` | `group by` with `shape wide` |
| `E227` | `MultiPeriodRequiresLong` | period range with `shape wide` |
| `E228` | `IncompatiblePeriodSets` | two multi-period items with different specs |
| `E229` | `PeriodRequiresEstimates` | `NTM`/`BF1`/`BF2` on an `Actual` field |
| `E230` | `ConflictingPeriodParams` | `offset` and `fiscal` together |
| `E231` | `MetaNotApplicable` | accessor on an expression or a field lacking that `MetaKind` |
| `E232` | `MemberAttributeUnavailable` | `member.*` without a single carrying universe, or inside `of` |
| `E233` | `LetCycle` | cyclic `let` bindings |
| `E234` | `InvalidWindow` | window on a cumulative/series transform, or `all` where not allowed |
| `E235` | `LookupRequiresInstrument` | `of` id not a `FIGI:` literal |
| `E236` | `InListTypeMismatch` | mixed or mismatched `in` literal types |
| `E237` | `ScaleNotApplicable` | `scale` on a unit other than currency/shares |
| `E238` | `CrossSectionInsideLookup` | `xs.*` inside `of` |
| `E239` | `SortConflictsWithOrder` | `sort = id_date` with `order` |
| `E240` | `InvalidHolderId` | `holdings` literal not `ODI:`/`PORT:` |
| `E241` | `ByInsideGroup` | `by=` on an aggregate under `group by` |
| `E242` | `BlendedStatUnsupported` | blended period with `stat ∉ {mean, median}` |
| `E243` | `CurrencyNotApplicable` | per-field `currency` on a non-monetary field |
| `E244` | `MultiPeriodNotAllowedHere` | period range inside a function argument |
| `E245` *(A1-r2, frozen from PR #82)* | `ConflictingItemCalendars` | one select item mixes fields with different per-field `dates`/`freq` |
| `E320` | `RelativeDateAfterAsOf` | a relative bound resolves after `date(as_of)` |
| `E321` | `WallClockForbidden` | `today`, `now` |
| `E322` | `ForwardOffsetOnActuals` | `offset > 0` on `fa.*` |
| `E323` | `DateAfterAsOf` | absolute per-field `dates` bound or `holdings(at=)` after `date(as_of)` |
| `E420` | `UniverseTooLarge` | > 20,000 members at an evaluation date (run time) |
| `E421` *(A1-r3, MF-7, new; next free slot of the A1 `E420–E439` range — no code renumbered)* | `AstInputTooLarge` | canonical AST JSON larger than 256 KiB, nested deeper than `D_max`, or with more than 200,000 JSON values (§4.6.12) |

### 4.7 Point-in-Time Semantics (Rule D3, `src/query/pit.rs`)

- **`as_of` is mandatory.** Text without an `as_of` stage and without the `as_of=` kwarg fails `E301`; if both are given they must be equal (`E302`). `as_of` must not exceed the running job's `as_of_ceiling` (SPEC-0009 §4.6). *(A1-r3, SPEC-0009 MF-3i)* The `query.compile` host service (M2, `src/control/**`) takes that ceiling from `HostCallContext.as_of_ceiling`, never from the payload, and fails `E305` itself; the check in the Python SDK is a convenience, not the guarantee. *(A1-r4, R4-5)* The interactive control op `query.run` (§4.9; SQQ Builder Run preview, SPEC-0018 `screen_preview`/`sample_data`) has no job of its own to take a ceiling from: its ceiling is `min(the query's as_of, the op's dispatch instant)` (SPEC-0016 §4.1.1, "Interactive query"), the compile uses it, and the job that executes the SQL is submitted with it, so an `as_of` later than the dispatch instant fails `E305`.
- **Adjustment is mandatory** whenever any `adjustment_sensitive` field is used (`E303`), mirroring `sq.prices`.
- **Evaluation calendar:** weekday calendar from `dates`/`freq` (`M` = last weekday of month, etc.); `eval_ts(d) = min(as_of, d + 1 day 00:00:00Z − 1 ns)`. The planner materialises the calendar as an Arrow input table (`date`, `eval_ts_ns`).
- **`pit rolling` (default):** every value at date `d` uses only rows with `known_at <= eval_ts(d)` (fundamentals: latest `vintage` per period filed by then; macro: SPEC-0003 PIT predicate; corporate actions: announced and gone ex by then; membership/entity: valid at `d` and known by then; *(A1)* OHLCV: `known_at_ns <= eval_ts(d)`). Price **levels** at `d` are therefore as-traded at `d`; return-type fields (`px.return`, `ts.ret`, `ts.cumret`) apply the requested adjustment mode event-by-event.
- **`pit fixed`:** all rows filtered by `known_at <= as_of`; adjustment-sensitive series are back-adjusted relative to `as_of` (chart view). `fixed` can never return rows known after `as_of`.
- **Adjustment parity:** SQL factor schedules MUST reproduce `sentinel_core::build_adjustment_schedule` / `compute_adjusted_ohlcv` (visibility, ex-date UTC convention, split vs total-return factors) — verified by a parity test.
- Fundamentals `LTM` = sum of last four fiscal quarters known by `eval_ts(d)`, falling back to the latest `FY` only when quarters are unavailable (flagged in a `_quality` column).
- *(A1-r2, M1-5)* **Bar versions.** When `raw_ohlcv` holds several versions of one bar (`figi`, `timestamp_ns`), a lookup uses the version with the **greatest `known_at_ns ≤` the lookup's cut-off**. Scans must not de-duplicate versions before that per-lookup choice. A later correction known by the cut-off replaces the first print, and one known after it never does. `px.*` at date `d` uses the last bar of day `d` (UTC date of `timestamp_ns`) among the bars visible at the cut-off.
- *(A1-r2, M1-5; settles PR #82 `open_risks`)* **Other rules frozen from the M1 review:**
  - **Validity intervals.** `entity_map`, `index_membership_pit` and `peers` rows are valid on `[valid_from, valid_to)` (`valid_to` null = open). For each (key, `valid_from`), the version with the greatest `known_at ≤` cut-off is used. At `d`, the row with the greatest `valid_from ≤ d` among those wins.
  - **Fundamentals inside a `ts.*` window.** At observation `t`, the period is the one current at `t` (first filed by `eval_ts(t)`), and its value is the latest vintage known by the cut-off of `d`.
  - **`xs.neutralize(x, by = (k1, k2…))`** uses the combined key (one dummy per distinct tuple).
  - **`primary(u)`** chooses only among the members of `u` for each `open_data_id`.
  - **Per-field `dates`/`freq`/`fill`** inside `screen(...)` predicates and in items of a grouped query fail `E222 UnknownParameter`.
  - **`addcols = meta`** columns follow their item directly.
  - **Call-style fields** `macro(...)` and `kpi(...)` are single-segment field ids. They are exempt from the namespaced field-id pattern of §4.5.1.
  - **Adjustment, two PIT-stricter cases** (accepted, and asserted by the M2 parity test): a cash event adjusts only once its previous-close bar is itself known by the cut-off; an event that `sentinel_core` would reject yields null adjusted values instead of an error.
  - **Compile-time universe estimate** (for `QueryTooLarge` only): index/watchlist/holdings 1,000, peers 200, `all()` 20,000 members. `E420` stays a run-time count.
- *(A1)* **No clock:** `src/query/**` and `src/catalog/**` never read the system clock; the only time anchors are `as_of` and the evaluation calendar.

#### 4.7.1 PIT Semantics of A1 Constructs *(A1)*

"Cut-off" = `eval_ts(d)` under `pit rolling`, `as_of` under `pit fixed`. **Invariant for every row:** no value, membership, weight, metadata or `_quality` flag at `d` depends on a row with `known_at` (or `known_at_ns`) greater than the cut-off.

| Construct | `pit rolling` | `pit fixed` | Gate |
|---|---|---|---|
| Relative dates (`-1Y`, `0D`, `-20B`) | resolved against `date(as_of)` at compile time; per-date cut-off still applies | same | — |
| `ts.*` window reducers, `rolling`, pair stats | each observation `t ∈ (d − w, d]` takes its value **as known at `eval_ts(d)`**; adjustment-sensitive levels in the window are back-adjusted relative to `d` with events known by `eval_ts(d)` under the query `adjust` (`raw` = none); *(A1-r2)* an `xs.*` inside the window ranges over the membership valid at `t`, as known at `eval_ts(d)` (§4.6.4) | each observation as known at `as_of` (*(A1-r2)* `xs.*` inside: membership valid at `t`, known by `as_of`); levels back-adjusted relative to `as_of` | — |
| `ts.lag/diff/pct_change/ret/cumret/ewm/cum*` | pre-A1 rule (values as known at each step's own `eval_ts`; returns event-by-event) | as known at `as_of` | — |
| `xs.*`, `group by` | membership and inputs at `d` with the rolling cut-off | same with `as_of` | — |
| Per-field `dates`/`freq`/`fill` | each item date `t` uses `eval_ts(t)`; `fill` carries only values already visible at `eval_ts(t)` | cut-off `as_of` | — |
| Per-field `currency` | `fx.close` at the value's date, visible at the same cut-off | same | `entity_map` + FX bars |
| Metadata accessors | metadata of the supplying row (`.known_at ≤ eval_ts(d)`) | `.known_at ≤ as_of` | — |
| `fa.*` `fiscal`/`offset` ranges, `year_end` | latest vintage per period with `known_at ≤ eval_ts(d)`; unfiled periods null + `not_yet_reported` | latest vintage `≤ as_of` | `fundamentals_pit` |
| `est.*` (incl. FY1 choice and `BFn`) | latest consensus snapshot `≤ eval_ts(d)`; FY1 uses actuals known `≤ eval_ts(d)` | latest snapshot `≤ as_of` (a revision series is then flat by construction) | `estimates_pit` |
| `holdings("ODI:…")` | disclosure with max `report_date ≤ (at ?? d)` among rows `≤ eval_ts(d)` | rows `≤ as_of`, `report_date ≤ (at ?? d)` | `holdings_pit` |
| `holdings("PORT:…")` / `portfolio` | *(A1-r2, M1-1; was `effective_date ≤ (at ?? d)`, which let a trade dated after `d` affect `d` when `at > d`)* rows with `effective_date ≤ least(at ?? d, d)` (`known_at := eval_ts(effective_date)`); unversioned → `_quality` flag | rows with `effective_date ≤ (at ?? d)`, where `at ≤ date(as_of)` (`E323`) and `d ≤ date(as_of)` | `portfolios` |
| `peers` (`sector` / `curated`) | anchor attributes and candidate rows valid at `d`, known `≤ eval_ts(d)` | known `≤ as_of` | `entity_map` / `peers` |
| `all(...)`, `listing`, `primary` | `entity_map` valid at `d`, known `≤ eval_ts(d)`; `primary` turnover from bars `known_at_ns ≤ eval_ts(d)` | cut-off `as_of` | `entity_map` (+ `raw_ohlcv`) |
| `of(id, x)` | `x`'s own rule for `id` at `d` | same | `x`'s datasets |
| `eval_date()` | `d` | `d` | — |
| `options` | no PIT effect | no PIT effect | — |

### 4.8 Compilation & Execution (`src/query/{planner,sqlgen,explain}.rs`, `python/squant/src/squant/query/`)

```rust
pub struct CompileInput<'a> { pub ast: &'a QueryAst, pub datasets: &'a DatasetProbe, pub parquet_root: &'a std::path::Path }
pub struct CompiledQuery {
    pub sql: String,                       // DuckDB dialect, deterministic text
    pub params: Vec<SqlParam>,             // every user value is a bound parameter (A1: incl. resolved relative dates)
    pub inputs: Vec<InputTable>,           // e.g. evaluation calendar, explicit id list, (A1) portfolio rows (Arrow)
    pub output_schema: arrow_schema::Schema,
    pub query_hash: [u8; 32],
    pub datasets: Vec<DatasetId>,
}
pub fn compile(input: CompileInput<'_>) -> Result<CompiledQuery, QueryError>;
pub fn explain(compiled: &CompiledQuery) -> String; // SQL + PIT predicates + datasets + cutoffs (Rule D5 provenance); (A1) + resolved relative dates, let expansion, alias canonicalisation
```

- *(A1-r2, M1-4)* **`shape wide`.** Its output columns depend on data, so the compiled SQL is always the long form. `CompiledQuery.output_schema` is the **long** schema, and its schema metadata carries `squant.shape = "wide"`. The M2 executor pivots the Arrow result (one column per `figi` × item, named `<item>__<figi>`, in `figi` order), and the returned table's schema is the pivoted one.
- **Pushdown:** projection (only referenced columns), `figi IN (…)` and `year` partition predicates are emitted so DuckDB prunes Parquet files; *(A1)* `ts.*` windows extend the scanned `year` range backwards by the largest window only; host-provided canonical paths are single-quoted literals with `'` doubled; identifiers come only from the catalog (no user string ever reaches SQL text).
- **Execution:** the Python SDK sends the AST to host service `query.compile` (SPEC-0009 §4.7), runs the returned SQL on the worker's read-only DuckDB connection (*(A1-r4)* locked down as SPEC-0009 §4.3 states — external access off except the Parquet root and scratch, configuration locked — and never returned to user code; *(A1.1, i3)* opened as `duckdb.connect(<production DuckDB file>, read_only=True)`, the production file being its main database, never attached to `:memory:`), and returns a `pyarrow.Table` whose schema metadata carries `squant.query_hash`, `squant.as_of`, `squant.pit`, `squant.adjustment`, `squant.catalog_version` and `squant.data_fingerprint` (SHA-256 of sorted scanned file paths + sizes), *(A1.1, P-1)* and `squant.max_known_at`: the greatest knowledge instant (`known_at`, or `known_at_ns` for `raw_ohlcv`) among the rows that the query's cut-offs admitted, as an RFC 3339 UTC string (≤ 64 bytes), absent when no row was admitted; it is computed by the generated SQL alongside the result (one extra aggregate per scan), never from data after `as_of`. Results > 1,000 rows leave the worker only as Arrow (Rules **S3/D4**). *(A1)* For `portfolios`, the SDK materialises the input table through `squant.portfolio` before execution and includes those files' paths + sizes in `data_fingerprint`.
- **Python surface (`squant.query`, re-exported at top level):**
  ```python
  def query(q: str | Q, *, as_of: datetime | date | str | None = None,
            adjustment: Literal["raw", "split_adjusted", "total_return"] | None = None,
            pit: Literal["rolling", "fixed"] = "rolling", shape: Literal["long", "wide"] = "long") -> pa.Table: ...
  def explain(q: str | Q, **same_kwargs) -> str: ...
  class Q:  # fluent builder producing the same AST
      def __init__(self, universe: U): ...
      def where(self, e: Expr) -> "Q": ...
      def select(self, *items: Expr, **named: Expr) -> "Q": ...
      def let(self, **bindings: Expr) -> "Q": ...
      def dates(self, start, end=None, *, freq="D", fill="none") -> "Q": ...
      def order(self, e: Expr, desc: bool = False) -> "Q": ...
      def limit(self, n: int) -> "Q": ...
      def group_by(self, *keys: Expr, **named: Expr) -> "Q": ...           # (A1)
      def options(self, **opts: str) -> "Q": ...                           # (A1) nulls, sort, date_format, scale, addcols
  # sq.f.<namespace>.<field>, sq.fn.<function>, sq.U.ids/members/watchlist/saved/screen, sq.screen(...), sq.timeseries(...)
  # (A1) sq.fn.ts.<reducer>, sq.fn.xs.<function>, sq.fn.rolling, sq.fn.of; field calls sq.f.px.close(dates=("-1M", "0D"), fill="prev", currency="USD");
  #      metadata Expr.known_at / .period_end / .vintage_id / .currency / .date; Expr.isin_(...), Expr.between(lo, hi);
  #      sq.U.holdings / portfolio / peers / all / listing / primary; sq.lit.dur("3M"), sq.lit.fiscal("FY2022"), sq.lit.rel("-1Y");
  #      sq.fn.registry() -> dict ("squant.functions.v1")
  ```
  *(A1-r1, D3)* The `as_of` kwarg is converted to one UTC instant by SPEC-0009 §4.3's rule (aware `datetime` → itself; `date` `d` → `d` 23:59:59.999999999Z; naive `datetime` → `TypeError`; `str` parsed as RFC 3339 with offset, or as a date) before the AST is built; the compiler (M1) is unchanged.
  `sq.screen(universe, where, *, as_of, select=..., order=..., limit=...)` and `sq.timeseries(ids, fields, start, end, *, as_of, adjustment, freq)` are thin wrappers over `Q`. `sq.universe.save(name, U)` writes `universes/<name>.sqq` inside the active project (`saved(...)`).

### 4.9 Host Composition & Control Plane (`src/control/**`, `apps/desktop/src-tauri/src/squant/**`)

```rust
pub struct SquantHostConfig {
    pub squant_home: std::path::PathBuf,
    pub projects_root: std::path::PathBuf,       // (A1-r2) default <Documents>/SQuant Projects; never inside squant_home nor containing it (SPEC-0009 §4.8)
    pub data: ReadOnlyDataPaths,                 // filled by the host from sentinel-storage `read_only_descriptors()`
    pub llm_gateway_endpoint: Option<String>,    // reserved for SPEC-0018 (local IPC endpoint name); (A2) always None — the runtime reaches llm.* over its host channel
}
pub struct ReadOnlyDataPaths { pub duckdb_path: std::path::PathBuf, pub parquet_root: std::path::PathBuf }

pub type ControlFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, SQuantError>> + Send>>;
pub type ArrowFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, SQuantError>> + Send>>;
pub trait ControlHandler: Send + Sync + 'static {
    fn handle(&self, op: &str, payload_json: String) -> ControlFuture;          // payload <= 256 KiB
    fn handle_arrow(&self, op: &str, payload_json: String) -> ArrowFuture;      // Arrow IPC stream bytes
}
pub struct ControlRouter { /* prefix -> handler */ }
impl ControlRouter {
    pub fn register(&mut self, prefix: &'static str, handler: std::sync::Arc<dyn ControlHandler>) -> Result<(), SQuantError>; // `^[a-z]+\.$`, unique
}
pub trait WatchlistSource: Send + Sync + 'static { fn members(&self, name: &str) -> Result<Vec<String /* FIGI */>, SQuantError>; }
pub fn build_router(pool: &WorkerPool, cfg: &SquantHostConfig, watchlists: std::sync::Arc<dyn WatchlistSource>) -> Result<ControlRouter, SQuantError>;
```

- Ops registered here: `query.compile`, `query.explain`, `query.run` (Arrow), `catalog.fields`, `catalog.datasets`, `catalog.watchlist`, and *(A1)* `catalog.functions` (payload `{}`; response = the `squant.functions.v1` JSON of §4.5.2, served from the `OnceLock` cache without touching the pool). Host services registered on the pool: `query` and `catalog`. *(A1)* `QueryError` → `SQuantError` conversion lives in `src/control/**` (M2), so M1's `query`/`catalog` modules do not reference SPEC-0009 types.
- *(A2, M3; replaces the next bullet's construction duty)* **SQuant runtime (`src/runtime/**`, binary `sentinel-squant-runtime`).** Started by `sentinel-host` at host boot when the boot hint is `true` (at least one approved schedule is enabled), otherwise on the first `squant.*` op (owner decision Q3, 2026-12-09; ADR-0003 §4.5 start rule). It recomputes the hint at start and after every applied schedule change, project deletion or record re-approval, and sends it with `squant.runtime.boot_hint`. A schedule is *approved* when it is in a tag-verified `ProjectPolicy` record, and *enabled* when its record field `enabled` is `true`. When the last enabled schedule is disabled, the hint becomes `false` and the running runtime keeps running until the host exits. At start it first calls `sentinel_squant::sys::harden_current_process()` (SPEC-0009 A3), then reads `K_pair` from stdin, runs the `SHP1` handshake on stdio as `squant_runtime`, fetches `SquantHostConfig` (`squant.runtime.config`), installs a `RecordTagSource` over the channel (`squant.record_tag`) before any `WorkerPool`, then builds `WorkerPool` and `build_router` with a `WatchlistSource` over the channel (`squant.watchlist.members`), lazily on the first forwarded call. It long-polls `squant.work.next` (at most one poll outstanding, `max` = free capacity ≤ 8) and runs each forwarded call `{ work_id, kind, caller_role, caller_instance, op, payload_json }` through the router, answering with `squant.work.result` (a `squant.call_arrow` result goes to the spool of ADR-0003 §5.3: Arrow IPC stream file under `<squant_home>/state/spool/<caller_instance>/` (read-denied to every sandboxed profile by SPEC-0009 §4.8), user-only, ≤ 512 MiB per result, ≤ 4 unreleased results and ≤ 1 GiB per caller instance, `BUSY` beyond, deleted on release, after 60 s, on caller disconnect and at start), publishes the router's events with `squant.event.publish`, and exits within 5 s of stdin EOF (the host's lifetime). Logs carry op names, sizes and outcomes, never payloads.
- **Desktop (`src-tauri/src/squant/`):** *(A2, M3: the desktop constructs **no** `WorkerPool`, router or notebook manager; the three commands below forward to `sentinel-host` over the desktop's `SHP1` channel of SPEC-0006 A4.1 — `squant_control` → `squant.call`, `squant_arrow` → `squant.call_arrow` then read the spool file (length and SHA-256 checked) into a `tauri::ipc::Response` and `squant.spool_release`, `squant_events` → `HostEvent::SquantEvent` of the Desktop audience; the text from here to the end of this bullet describes M3 before A2 and holds for the runtime)* constructs `WorkerPool` and the router **lazily on the first SQuant command** *(A1-r1, I8: and nothing else — the notebook manager (`JupyterManager`) is constructed only by SPEC-0016's `studio::register`, which owns the `KernelPolicyResolver` it needs; pre-A1 this line also built `MarimoManager`)* (zero cost at app start), implements `WatchlistSource` over `sentinel-storage` state (read-only), and exports via `tauri-specta`:
  - `squant_control(op: String, payload_json: String) -> Result<String, IpcError>`
  - `squant_arrow(op: String, payload_json: String) -> Result<tauri::ipc::Response, IpcError>` *(Arrow IPC bytes; Rule S3)*
  - `squant_events(channel: tauri::ipc::Channel<SquantEventDto>) -> Result<u64, IpcError>` and `squant_events_close(id: u64) -> Result<(), IpcError>`, where `SquantEventDto { topic: String, payload_json: String }` (job progress/logs, provisioning, schedule ticks; payload ≤ 64 KiB).
- New ops/topics in Wave 6 require no binding regeneration (stringly-routed `op`/`topic`, each validated by serde inside the crate).
- *(A1-r2, R2-18)* **`uv` sidecar.** The release installer ships the pinned `uv` (SPEC-0009 §4.5) as a Tauri external binary through the overlay `tauri.squant-release.conf.json` (§2). *(A1-r3; was "CI places")* The release builder runs SPEC-0009's `python/squant/scripts/fetch_uv_sidecar.py`, which places the hash-checked binary at `src-tauri/binaries/uv-<target-triple>[.exe]` (SPEC-0009 §6.1 increment 3), before `tauri build --config src-tauri/tauri.squant-release.conf.json`. A release built without the overlay, or without the sidecar, is not a Sentinel release. When constructing `UvProvisioner`, the host passes the candidates of SPEC-0009 §4.5 in this order: the sidecar next to the Sentinel executable, then `<squant_home>/tools/uv/0.13.13/uv[.exe]`. `UvBinary::locate` verifies each against `python/squant/uv-runtime.toml`. In this PR, before the sidecar ships, the licences of the crates linked into the pinned `uv` binary are audited from `uv`'s `Cargo.lock` at tag `0.13.13`. Any GPL, AGPL or LGPL finding blocks the sidecar. `LICENSE-MIT` (MIT elected from `MIT OR Apache-2.0`) and the audited notices go into the installer's third-party notices.
- CSP: *(A1-r2; was "`frame-src http://127.0.0.1:*` is appended … by this Spec")* this Spec changes **no** CSP. ~~The Studio iframe needs the cross-spec request D-CSP-1 below, which is applied by SPEC-0020.~~ *(A2)* The Studio iframe lives in the SQuant app, whose CSP SPEC-0016 owns (§4.18 there); D-CSP-1 below is **withdrawn for the main window** and kept as the record.
- *(A1-r2, R2-06/R2-07/R2-10/R2-11, N8/N12; A1-r3: status)* **D-CSP-1 — cross-spec amendment request to SPEC-0020. Status:** *(A2)* **withdrawn for the main window (ADR-0003 §4.4, cross-spec request X-16-A2-2); never applied.** The notebook frames moved to the SQuant app, whose own CSP carries the same `frame-src http://127.0.0.1:*` (SPEC-0016 §4.18), so the main window keeps the A4.1 string with no `frame-src` at all. The analysis below (why the port cannot be narrowed, compensating controls, residual) now applies to the SQuant window. *(Was: "owner-approved 2026-12-09 (owner, 2026-12-09 (SQuant thread)); awaiting application by the named follow-up PR"; before that "PROPOSED, pending owner sign-off".)* It is still a cross-spec request: SPEC-0020's approved A4.1 text, its exact-match test and `tauri.conf.json` change only through the SPEC-0020 amendment and follow-up PR below.
  - **Base** *(A1-r3; re-read on `origin/main` after PR #73 and PR #85)*. SPEC-0020 Amendment **A4.1** is approved and on `main`: `app.security.csp` is the A4.1 string, which adds two `sha256-` hashes to `style-src` for the Perspective viewer's `<style>` elements (`apps/desktop/src-tauri/tauri.conf.json`; constant `CSP_A4` in `apps/desktop/src/__tests__/window-chrome-config.test.ts`). `devCsp` (SPEC-0020 Q3) is that string with `style-src 'self' 'unsafe-inline'` and **no** hashes, per A4.1's note: "Under CSP3, a hash or nonce in a directive makes `'unsafe-inline'` in that same directive ignored … So `devCsp` keeps the owner's Q3 form, `style-src 'self' 'unsafe-inline'`, with **no** hashes." D-CSP-1 does not restate either string.
  - **Delta (one directive, independent of the rest of each string).** Insert the single directive `frame-src http://127.0.0.1:*` immediately after `worker-src 'self'` in the A4.1 `csp` **as it stands on `main` at the time of application** (and any later approved revision), and insert the same directive at the same place in `devCsp`. Change nothing else: in particular `devCsp` stays hash-free and `csp` keeps its hashes. The applied PR proves this by checking that removing `frame-src http://127.0.0.1:*; ` from each new string gives exactly the string on `main` before the PR.
  - *Illustration only (not normative; the hashes are elided here, the real string carries them):* `… connect-src 'self' ipc: http://ipc.localhost; worker-src 'self'; frame-src http://127.0.0.1:*; object-src 'none'; base-uri 'none'; frame-ancestors 'none'`.
  - **Why it is needed.** Without `frame-src`, frames fall back to `default-src 'self'` and the loopback notebook iframe is blocked. `connect-src` is untouched, so the main document still cannot open a connection to `127.0.0.1` (ADR-0002 §8.3).
  - **Why the port cannot be narrowed.** `app.security.csp` is static: it is read from `tauri.conf.json` and embedded at build time. Each notebook server gets an OS-assigned port per launch (SPEC-0009 §4.9.2 — *(A1-r3)* the exclusive bind by the Rust host that closes the port-squatting race). CSP source expressions have no port ranges. So the only static forms are `:*` or a fixed list of ports. A fixed list (e.g. ≤ 10 slot ports for the 4 + 6 server caps) would require binding pre-chosen ports that any other local program may already hold. That trades a race-free bind for a fail-closed availability problem, and it still lets the frame navigate to the other listed ports. It is not proposed. SPEC-0016 spike S-M3-7 records whether a per-window runtime narrowing is possible on WebView2; if it is, an Architect amendment narrows `frame-src`.
  - **Compensating controls** (each owned elsewhere): token, `Host`, `Origin` and no-CORS checks on every Sentinel server (SPEC-0009 §4.9.3); the IP-literal source (no DNS rebinding of the CSP source); iframe `sandbox` without `allow-popups`/`allow-top-navigation` and `allow="clipboard-write"` only (SPEC-0016 §4.3.3); no `remote` Tauri capability (S-M3-3); the exact-origin, per-frame-nonce bridge; the **heartbeat guard**, which hides the frame within 1.5 s of losing a valid heartbeat; and the reload guard, which blanks it within 5 s of a reload without a valid `bridge.ready` (SPEC-0016 §4.3.3).
  - **Residual (recorded in SPEC-0009 §4.9.8).** Script inside a notebook frame can navigate that frame to any `127.0.0.1` port. A foreign local page can then be **visible in the panel for at most 1.5 s**, can keep running its own script, hidden, in its own origin with no access to Sentinel until it is blanked (≤ 5 s after its `load`; with no `load`, it stays hidden until the session closes), and can start a download, which is never auto-opened (S-M3-7).
  - **Files that change together** (one PR; *(A1-r3)* the owner has approved and SPEC-0020 M2 — PR #73 — is merged):
    1. `apps/desktop/src-tauri/tauri.conf.json`: `app.security.csp` and `app.security.devCsp`, each with the one directive inserted;
    2. `apps/desktop/src/__tests__/window-chrome-config.test.ts`: only the expected CSP constant `CSP_A4` gains the directive (`DEV_CSP_Q3` is derived from it by replacing the hashed `style-src`, so it gains it too and stays hash-free), and the test titles that name A4;
    3. the SPEC-0020 text, edited by the Architect **first**, in a docs PR: a new SPEC-0020 amendment "A5 — Studio `frame-src` (D-CSP-1)" that updates the §2 M2 `tauri.conf.json` item, §4.2 ("exactly the A4.1 string" → "the A4.1 + A5 string"), the §6 `WINDOW_CHROME_CONFIG_OK` exact-match string, the §7 M2 criteria that quote the A4.1 string (the `WINDOW_CHROME_CONFIG_OK` line and the built-binary check, whose pass condition becomes the A4.1 + A5 string), and Q3's `devCsp` text (A5 directive added, still no hashes).
  - *(A2: void — no SPEC-0020 amendment and no follow-up PR. SPEC-0020 A5 becomes the tombstone "A5 — withdrawn by ADR-0003: the main window gets no `frame-src`" (cross-spec request X-16-A2-2); the SQuant window's CSP is SPEC-0016 §4.18, owned by SPEC-0016 M1.1 and M3. The text below is the record.)* **Who applies it, and when.** The Architect writes the SPEC-0020 amendment in a docs PR (*(A1-r3)* the owner's approval of 2026-12-09 is that sign-off). The Tech Lead assigns the implementation as a narrow SPEC-0020 follow-up PR, `fix/spec-0020-a5-studio-frame-src`, whose closed list is exactly files 1–2. That PR re-runs `WINDOW_CHROME_CONFIG_OK`, the vitest file and the built-binary check (with an iframe to a `127.0.0.1` fixture page loading without violations; *(A1-r3)* the fixture page is a local, uncommitted harness recorded in the PR body, since no closed list owns a fixture path for it). It lands before SPEC-0016 M3 merges; **SPEC-0016 M3 merges only after it is on `main`.** This Spec (SPEC-0015) carries no part of it. If A4 is revised again, D-CSP-1 is re-stated against the revised string (still exactly one added directive).

### 4.10 Desktop Client & Registry Hooks (`apps/desktop/src/ipc/squant/`, `apps/desktop/src/registry/bootstrap.ts`) *(A1 paths)*

```ts
export interface SquantEvent { readonly topic: string; readonly payload: unknown }
export interface SquantClient {
  control<TRes>(op: string, payload: unknown): Promise<TRes>;
  arrow(op: string, payload: unknown): Promise<ArrayBuffer>;
  events(onEvent: (e: SquantEvent) => void): Promise<() => Promise<void>>;
}
export function createSquantClient(): SquantClient;                         // over tauri-specta bindings
export function createMockSquantClient(fixtures: Readonly<Record<string, unknown>>): SquantClient; // tests
```

- *(A2)* The interface above is unchanged. From M3 the desktop implementation reaches the runtime only through the proxy commands of §4.9 (no in-process router); `apps/squant` has its own implementation of the same interface (`apps/squant/src/ipc/**`, SPEC-0016 §4.18) over its own Tauri commands.
- *(A1)* The client lives in `apps/desktop/src/ipc/squant/index.ts` (+ private siblings under `ipc/squant/`), exempt from `static-invariants.test.ts` like the rest of `src/ipc/`. It is **not** re-exported by `src/ipc/index.ts` (the DataHub bootstrap module stays untouched) and is imported directly by the SQuant widget pack (`../../ipc/squant` from `src/widgets/squant/*`).
- *(A1)* SQuant widget registrations are discovered by the **existing** `import.meta.glob("../widgets/*/index.ts", { eager: true })` through the SPEC-0016-owned pack `apps/desktop/src/widgets/squant/index.ts`; `bootstrap.ts` gains no glob and its existing glob lines remain byte-identical (the invariant test asserts them).
- `findWidget` falls back to the registration whose `codes` include `".*"` when a code starting with `.` has no exact match — the only `bootstrap.ts` change. Existing `src/__tests__/**` keep passing unchanged.

### 4.11 Security (Rules S1, S5, D3)

- Workers keep SPEC-0009 defaults: `NetworkPolicy::Denied`, read-only production data, `squant_scratch` for writes. The query layer adds no network, no secrets and no write path.
- *(A1-r4, R4-3/R4-4; was "Raw `duckdb.connect` by user code remains possible (read-only)" — a user-created connection is not read-only, SPEC-0009 §4.3)* Raw reads by user code — its own `duckdb` connections, `pyarrow.parquet`/`dataset`, `pandas.read_*`, `polars.read_*`/`scan_*`, direct file opens — remain possible and are **not** PIT-guaranteed; SPEC-0016's publish lint flags each of them (as far as a static lint can see) and marks the app `pit = "unverified"`. *(A1.1, i4)* The examples here are not the list: SPEC-0016 §4.4 is the authoritative raw-reader list. All SQuant APIs are PIT-guaranteed, including `sq.scratch()`, which exposes production data only through ceiling-filtered relations (SPEC-0009 §4.10).
- Logs never include query literal values (may contain user data); only `query_hash` and error codes. *(A1)* Error hints never echo literal values; the function registry contains no user data.

### 4.12 Python Dependency License Audit (pre-installed layers — Rule S6)

No model weights are bundled or downloaded by any SQuant layer (Weights column = N/A). Versions are lower bounds pinned exactly in `uv.lock`; the audit runs on the resolved environment, including transitive packages and bundled native-library notices.

*(A1)* The notebook engine moves from Marimo to embedded Jupyter (separate SPEC-0009/0016 amendment). The three rows marked *superseded* below are no longer audited by this Spec; the replacement packages and any reviewed exceptions they need are defined and audited by the SPEC-0009 Jupyter amendment, not here.

| Package | Layer (owner) | Code license | Weights license | Notes |
|---|---|---|---|---|
| `pyarrow` | core (0009) | Apache-2.0 | N/A | |
| `duckdb` | core (0009) | MIT | N/A | |
| `numpy` | core (0009) | BSD-3-Clause (+0BSD, MIT, Zlib, CC0 parts) | N/A | ⚠ wheels bundle OpenBLAS (BSD-3) and gfortran runtime (GPL-3.0 WITH GCC-exception-3.1); any bundled `libquadmath` (LGPL-2.1+) → human decision (see report) |
| ~~`marimo`~~ *(A1: superseded by the SPEC-0009 Jupyter amendment)* | core (0009) | Apache-2.0 | N/A | transitive: click, jedi, parso, markdown, pymdown-extensions, pygments, tomlkit, pyyaml, uvicorn, h11, starlette, anyio, sniffio, idna, python-multipart, websockets, psutil, itsdangerous, narwhals, packaging, msgspec, typing-extensions — all MIT/BSD/Apache-2.0 |
| ↳ ~~`docutils`~~ *(A1: superseded with `marimo`)* | core (marimo dep) | Public domain / BSD-2-Clause (package); GPL-3.0 classifier covers editor-support files | N/A | ⚠ reviewed exception: audit MUST confirm no GPL file is present in the installed wheel RECORD |
| ↳ ~~`pyzmq` (as a marimo dep)~~ *(A1: superseded with `marimo`; any Jupyter use is audited by the SPEC-0009 amendment)* | core (marimo dep) | BSD-3-Clause | N/A | ⚠ wheel bundles `libzmq` (MPL-2.0, file-level copyleft, unmodified) → reviewed exception, human approval (mirrors the approved Rust MPL-2.0 exceptions) |
| `pandas` | data (0015) | BSD-3-Clause | N/A | transitive: python-dateutil, six, tzdata (Apache-2.0) |
| `polars` | data (0015) | MIT | N/A | |
| `plotly` | viz (0017) | MIT | N/A | |
| `altair` | viz (0017) | BSD-3-Clause | N/A | transitive: jinja2, markupsafe, jsonschema, referencing, rpds-py, attrs (MIT/BSD) |
| `anywidget` | viz (0017) | MIT | N/A | transitive: ipywidgets, ipython, traitlets, comm, widgetsnbextension, jupyterlab-widgets, prompt-toolkit, stack-data, decorator, matplotlib-inline, wcwidth, pexpect/ptyprocess (ISC), colorama, psygnal — all BSD/MIT/ISC. *(A1-r1)* `ipywidgets` itself is owned by SPEC-0009's `notebook` layer *(A1.1 review fix: was `jupyter`)*; it appears here only as a transitive dependency |
| `bqplot` *(A1-r1, I10)* | viz (this Spec declares; used by SPEC-0016/0017) | Apache-2.0 | N/A | 0.13.1 (SPEC-0009 §4.12.1 audit); transitive `bqscales` 0.3.7 (Apache-2.0), `traittypes` (BSD-3-Clause); ships a prebuilt lab extension (server-env allowlist, SPEC-0009 §4.9.3) |
| `ipydatagrid` *(A1-r1, I10)* | viz (this Spec declares; used by SPEC-0016 `sq.ui.Grid`) | BSD-3-Clause | N/A | 1.4.0; transitive `py2vega` (BSD-3-Clause) → `gast` (BSD-3-Clause); ships a prebuilt lab extension (allowlisted) |
| `scipy` | analytics (0017) | BSD-3-Clause | N/A | ⚠ same bundled-runtime note as numpy (scipy-openblas BSD-2) |
| `statsmodels` | analytics (0017) | BSD-3-Clause | N/A | transitive: patsy (BSD-2), formulaic (MIT) |
| `scikit-learn` | analytics (0017) | BSD-3-Clause | N/A | transitive: joblib, threadpoolctl (BSD-3) |
| `skfolio` | analytics (0017) | BSD-3-Clause | N/A | transitive: cvxpy-base (Apache-2.0), clarabel (Apache-2.0), qdldl (Apache-2.0), sparsediffpy (Apache-2.0), cffi (MIT-0), pycparser (BSD-3) |
| `arch` | analytics (0017) | NCSA (OSI-permissive) | N/A | allowlist entry required |
| ~~`nbformat`~~ *(A1-r1: superseded — `nbformat` and `ipython` are in SPEC-0009 A2's `core` layer, §4.12.1 there; the `studio` layer adds nothing for them)* | studio (0016) | BSD-3-Clause | N/A | `.ipynb` import/export; transitive: fastjsonschema, jupyter-core, platformdirs, traitlets (BSD/MIT); Windows: pywin32 (PSF) |
| *(none)* | ai (0018) | — | N/A | assistant uses host services only |
| `pytest`, `pytest-benchmark` | dev group only (not shipped) | MIT, BSD-2-Clause | N/A | |

> **`perspective-python` — Dropped by owner decision 2026-12-09** *(A1-r3; owner, 2026-12-09 (SQuant thread); was "Deferred — owner decision pending")*; re-adding it requires an Architect amendment with the conditions below. *(A1-r2, R2-12/R2-14/R2-16)* It is **not** in `viz` or in any other pre-installed layer, and its former row is removed. Notebook grids use `ipydatagrid`. Re-adding it requires an Architect amendment with: the lab extension on the server allowlist (SPEC-0009 §4.9.3), a licence audit of the bundled JS/WASM (including bundles outside `share/jupyter/**`, such as `perspective/widget/static/*.js`), the recorded licence election (for example, for its `MIT OR Apache-2.0 OR LGPL-2.1-or-later` Rust crate `r-efi`), and — if it bundles exactly `leb128` 0.0.5 and `buffer-pipe` 0.0.3 unmodified — the PR #57 Tech Lead precedent may be cited. The desktop app's own `@perspective-dev/*` npm packages (SPEC-0020 shared engine) are unaffected.

**Excluded (MUST NOT appear in any layer):** `vectorbt` (Apache-2.0 + Commons Clause — not permissive, forbids selling), `riskfolio-lib` (hard-depends on `vectorbt`), `backtrader` (GPL-3.0), `ecos` (GPL-3.0; cvxpy-base does not require it), `quantstats` (pulls `yfinance` web scraping), `zipline-reloaded`/`bcolz-zipline` (unmaintained native stack), `hypothesis` (MPL-2.0, avoidable), any package with GPL/AGPL/LGPL metadata. `license-allowlist.toml` lists only: permissive SPDX ids (MIT, MIT-0, BSD-2/3-Clause, 0BSD, Apache-2.0, ISC, Zlib, PSF-2.0, NCSA, CC0-1.0, Unlicense-dual) plus the reviewed ⚠ exceptions in force — those of this table not marked superseded, and those approved by the SPEC-0009 Jupyter amendment *(A1)* — each with a written justification and package-version pin.

---

## 5. Performance & RAM Budget

Fixture: deterministic synthetic store (seed `20261207`) — 5,000 instruments × 1 year daily + 500 instruments × 10 years daily OHLCV (≈ 2.5 M rows), 2,000 corporate actions, 40,000 fundamentals vintages, 200 macro series with revisions, 3 index-membership histories. *(A1)* Plus 20,000 `estimates_pit` snapshots (500 entities × 2 fiscal years × ~20 revisions), 60 `holdings_pit` disclosures × 200 positions, a 5,000-row `entity_map` with sectors, and one 300-row portfolio ledger fixture (materialised through a test double of `squant.portfolio`).

- **Compile** (text → `CompiledQuery`, 20-stage query): **p95 < 2 ms** (`benches/query_bench.rs`); *(A1)* the bench query includes `group by`, two `ts.*` reducers, one pair statistic, one `of(...)`, per-field params and an `options` stage. `query.compile` host-service round trip **p95 < 3 ms**. *(A1)* `catalog.functions` host round trip **p95 < 3 ms** (cached).
- **Cold first query** in a freshly spawned worker (imports + DuckDB read-only open + dataset probe), excluding SPEC-0009 cold spawn: **< 400 ms**.
- **Warm single-instrument time series** (10 y daily close, `total_return`): **p95 < 60 ms** end-to-end in the worker.
- **Warm cross-sectional screen** (5,000 instruments, 8 fields incl. 3 fundamentals, single date, `pit rolling`): **p95 < 250 ms**.
- **Warm panel** (500 instruments × 10 y daily, 3 fields + `xs.zscore(..., by=ref.sector)`): **p95 < 1,500 ms**; worker **peak RSS < 450 MB** (inside SPEC-0009's 512 MB default).
- *(A1)* **Warm rolling pair statistic** (500 instruments × 5 y, `ts.beta(px.return, of(…, px.return), 252B)`, monthly calendar): **p95 < 1,200 ms**, peak RSS < 450 MB.
- *(A1)* **Warm grouped screen** (5,000 instruments, `group by ref.sector`, 6 aggregates, single date): **p95 < 300 ms**.
- **Arrow result transfer** worker → host → WebView for 100,000 rows: **< 8.33 ms** per hop (inherits SPEC-0006/0009 budgets).
- **Desktop startup:** zero added cost before the first SQuant command (lazy construction verified by test).
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`. *(A1)* Each milestone runs the subset listed in §8; the full list applies to M3.

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-squant
cargo test -p sentinel-desktop squant
cargo bench -p sentinel-squant --bench query_bench
cargo deny check
python3 tools/check_deps.py
uv sync --project python/squant --frozen --all-extras
uv run --project python/squant --frozen python -m pytest python/squant/tests
uv run --project python/squant --frozen python -m squant._runtime.license_audit --env python/squant/.venv --allowlist python/squant/license-allowlist.toml
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 tools/sentinel_progress.py --local
git diff main -- Cargo.lock
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
```

*(A1)* `git diff main -- Cargo.lock` output is pasted into the PR body; `Cargo.lock` is no longer reverted by the last command.

---

## 7. Binary Acceptance Criteria

*(A1)* Each criterion carries the milestone(s) that must satisfy it: **[M1]**, **[M2]**, **[M3]**, or **[all]** (every milestone PR).

- [ ] **[all]** `python3 tools/check_deps.py` exits `0`: `sentinel-squant` still depends ONLY on `sentinel-core` (no DB driver, no HTTP client); `sentinel-desktop` gains no forbidden edge.
- [ ] **[M2]** `build.rs` + `lib.rs` compile with and without empty `src/{studio,analytics,assistant}/mod.rs` present (test creates them in a temp copy), and `build_router` calls each module's frozen `register` only under its cfg.
- [ ] **[M2]** *(A1-r1)* `squant.__getattr__` resolves exactly `studio`, `apps`, `ui`, `backtest`, `portfolio`, `risk`, `factors`, `viz`, `ai` (a temp `squant/ui/__init__.py` fixture is importable as `sq.ui`; an absent one raises the documented `AttributeError`); `pyproject.toml`'s `viz` group contains `bqplot`, `ipydatagrid` (and, resolved, `bqscales`, `traittypes`, `py2vega`, `gast`) at the §4.12 licences, *(A1-r2)* and `perspective-python` is not resolvable from `uv.lock`; `sq.query(..., as_of=<naive datetime>)` raises `TypeError` and `as_of=date(d)` equals `as_of=d 23:59:59.999999999Z`.
- [ ] **[M1]** Parser/typeck tests: every grammar production of §4.6.1 *(A1: including every A1 production)* round-trips text → AST → canonical JSON → AST; bare tickers fail `NonCanonicalIdentifier`; each error carries a stable code and byte span. **[M2]** The Python builder and the text form of the 24 reference queries (12 pre-A1 + Q13–Q24) produce byte-identical canonical AST JSON and identical `query_hash`.
- [ ] **[M1]** Golden tests: the 24 reference queries *(A1: was 12)* compile to SQL byte-identical to `tests/fixtures/query/golden/*.sql`; a fuzz/property test over 10,000 random literal strings proves no user string appears in SQL text (all bound parameters).
- [ ] **[M2]** **Look-ahead suite (offline fixtures, MUST all pass):** (a) fundamentals restatement — revenue filed 2023-05-10 = 100, restated 2024-02-20 = 90: `rolling` returns 100 at 2023-12-29 and 90 at 2024-03-28; `fixed` with `as_of` 2023-12-31 returns 100 everywhere; (b) split announced 2024-06-01 (ex 2024-06-10) is invisible to a screen evaluated 2024-05-31; (c) index member added with `known_at` 2024-03-01 / `valid_from` 2024-03-15 is absent at 2024-02-29 and a removed member is present before its removal (survivorship-bias-free); (d) ALFRED CPI vintage leak test of SPEC-0003 returns 0 rows through `sq.query`; (e) `as_of` beyond the job ceiling raises.
- [ ] **[M2]** *(A1)* **Look-ahead suite, A1 additions (MUST all pass):** (f) **estimate revision** — FY2025 consensus EPS mean 2.00 known 2024-10-01, revised to 1.80 known 2024-11-15: `rolling` returns 2.00 at 2024-10-31 and 1.80 at 2024-11-29; `ts.diff(est.eps(fiscal = FY2025), 1)` on a monthly calendar is 0 at 2024-10-31 and −0.20 at 2024-11-29; `fixed` with `as_of` 2024-11-01 returns 2.00 at every date; an FY2024 actual known 2025-02-20 moves FY1 from FY2024 to FY2025 only from the first evaluation date ≥ 2025-02-20; (g) **holdings change with filing lag** — disclosure for `report_date` 2024-03-31 (A 60 % / B 40 %, known 2024-05-15) replacing the 2023-12-31 disclosure (A 50 % / C 50 %): at 2024-04-30 the universe is {A, C} with weights 0.5/0.5, at 2024-05-31 it is {A, B} with 0.6/0.4; `fixed` with `as_of` 2024-05-01 never contains B; a later restatement (new `vintage_id`, known 2024-07-01) of the March disclosure changes no row dated before 2024-07-01; (h) **portfolio** — a ledger BUY with `trade_date` 2024-06-12 is absent at 2024-06-11 and present at 2024-06-12, with `_quality = 'unversioned_user_data'`; (i) **curated peers** — a peer row with `known_at` 2024-04-02 / `valid_from` 2024-03-01 is absent at 2024-03-29; (j) **deletion invariance** — for each of Q13–Q24 and each evaluation date `d`, deleting every fixture row with `known_at`/`known_at_ns` > `eval_ts(d)` (rolling) or > `as_of` (fixed) leaves the output rows dated `≤ d` byte-identical; *(A1-r2, M1-1)* (k) **portfolio `at` under rolling** — a ledger with a BUY of A effective 2024-03-15 and a BUY of B effective 2024-06-12, queried as `holdings("PORT:<name>", at = 2024-06-30)` with `dates 2024-04-01..2024-06-30 freq M` and `as_of` 2024-07-01: B is absent at 2024-04-30 and 2024-05-31 and present at 2024-06-28; A is present at all three dates; (l) **FY1 invariance (numeric)** — `est.eps(period = FY, offset = 1)` returns identical values and FY1 labels per (entity, date) whether the query selects only it or also `fa.revenue`, `fa.eps_diluted(period = FQ)` and `px.close`, including on a fixture where the only actual filed for the fiscal year is a `shares_outstanding` row.
- [ ] **[M1]** Missing `as_of` → `E301`; conflicting `as_of` → `E302`; adjustment-sensitive field without `adjust` → `E303`; `kpi(...)` on a dataset without `known_at` → `FieldNotPointInTimeSafe`; absent optional dataset → `DatasetUnavailable` (no empty fabricated result).
- [ ] **[M2]** Adjustment parity test: SQL `split_adjusted` and `total_return` closes on a fixture with splits, reverse splits, dividends and JCP equal `sentinel_core::compute_adjusted_ohlcv` within `1e-10` relative error, including events announced after `as_of` (excluded). *(A1)* The reference values are produced by an M1 Rust test from `sentinel_core` and committed under `tests/fixtures/query/` (byte-compared), so the M2 pytest never re-implements the reference; the same fixture covers `ts.*` window back-adjustment relative to `d` (§4.7.1).
- [ ] **[M2]** Pushdown "poison partition" test: an unreadable Parquet file placed in a partition the query must prune (other year / asset class) does not cause a failure, proving partition pruning; `explain` output lists the pushed `figi` filter and the `known_at` cutoffs.
- [ ] **[M2]** Every result table carries the six `squant.*` schema-metadata keys *(A1.1, P-1: and `squant.max_known_at` when a row was admitted — on a fixture it equals the greatest `known_at` among the admitted rows and is ≤ `as_of`; absent for an empty result)*; re-running the same query on the same fixture yields an identical `data_fingerprint` and bit-identical data.
- [ ] **[M2]** Cross-sectional functions (`xs.rank`, `xs.zscore`, `xs.winsorize`, `xs.neutralize`, `xs.bucket`) match reference NumPy/pandas implementations on fixture data within `1e-12` absolute; `LTM` falls back to `FY` only with a `_quality` flag.
- [ ] **[M2]** *(A1)* Every `ts.*` reducer, `rolling`, pair statistic (`ts.corr/cov/beta/alpha/rsq`), `ts.skew/kurt/quantile/cagr`, every `xs.*` aggregate and `xs.quantile/skew/kurt/corr/cov/top/bottom` matches a pandas/NumPy reference on fixture data within `1e-10` relative (`1e-12` absolute near zero), including the `min_obs` null rule; `BF1`/`BF2` match the §4.6.7 formula; `group by` output equals pandas `groupby` per date (row count, keys, values).
- [ ] **[M2]** *(A1)* Per-field params: an item with `dates = -1M..0D` produces rows only on its own dates (null elsewhere); `fill = prev` sets `_quality = 'filled'`; `currency = "USD"` equals the manual `fx.close` product; `options` (`nulls`, `sort`, `date_format`, `scale`, `addcols = meta`) change only presentation — `data_fingerprint` and the unscaled values are identical with and without them; metadata accessors satisfy `.known_at ≤ eval_ts(d)` on every row.
- [ ] **[M1]** *(A1)* Literals & dates: a table test covers `5m` = 5e6 vs `5M` (5 months), `10bn`, `2k`, `1.5e3k`, `2023Q3`, `FY2022`, `2023Q5` → `E123`, `nan` → `E122`, `today`/`now` → `E321`; relative-date resolution for `as_of` 2024-03-31T21:00:00Z gives `-1M` = 2024-02-29, `-1Y` = 2023-03-31, `-3B` = 2024-03-26, `0D` = 2024-03-31, `+1D` → `E320`; `rg -n "SystemTime::now|Timestamp::now|Zoned::now|Instant::now|chrono" crates/sentinel-squant/src/query crates/sentinel-squant/src/catalog` returns no match.
- [ ] **[M1]** *(A1-r2, M1-2)* **No panic on any input.** A seeded fuzz test (fixed seed, ≥ 20,000 cases, run on a thread with a 256 KiB stack) feeds grammar-aware mutations of the 24 reference queries and random byte strings ≤ 16 KiB (incl. 10,000 nested `(`, `-`, calls and universe terms; huge integers; dates at the i64-ns edges) to `parse` + `compile`. Every case returns `Ok` or a `QueryError` with a span inside the input. No panic, abort or stack overflow occurs, and the test runs under `cargo test` without `#[ignore]`.
- [ ] **[M1]** *(A1-r3, MF-7)* **Bounded `let` expansion and AST JSON.** (a) A ≤ 16 KiB query with 32 chained bindings `let a1 = a0 + a0 | let a2 = a1 + a1 | …` (and the same chain built as AST JSON) fails `E400` with the span of the binding that crosses 20,000 nodes, in < 50 ms and with < 16 MiB peak allocation (counting allocator in the test; *(A1.1, P-6)* the allocation bound and the error are asserted in default `cargo test`, the 50 ms bound by an `#[ignore]` test run serially — `cargo test -p sentinel-squant -- --ignored --test-threads=1` — or the `query_bench` target, median of ≥ 7 runs, literal output in the PR); a chain whose expansion is exactly 20,000 nodes compiles. (b) AST JSON nested 10,000 levels (arrays, objects, and a valid-shaped AST chain), a 300 KiB AST JSON and one with 200,001 values each fail `E421` on a thread with a 256 KiB stack, with no stack overflow; a schema-valid AST JSON of depth 65 *(A1-r4, errata #54/#62)* whose JSON nesting is ≤ `D_max`, read on the recorded `D_max`-sized deserialization thread, fails `E400` (*(A1.1)* if the schema admits no depth-65 AST whose JSON nesting is ≤ `D_max` — every AST level adding the same JSON nesting — that case instead fails `E421` and the PR records why); a schema-invalid one fails `E405`. (c) The fuzz criterion below also feeds ≥ 5,000 mutated AST JSON documents (from the 24 reference ASTs plus deep and wide generators) to the AST-JSON reader + `compile`, with the same no-panic rule. `D_max` and the deserialization stack size are recorded in the PR body.
- [ ] **[M1]** *(A1-r2, M1-2)* **Range rules.** `as_of 2262-04-12T00:00:00Z`, `as_of 1677-09-21T00:00:00Z`, `dates 1600-01-01..2024-01-01` and a relative bound resolving before 1677-09-22 each fail `E127` with the span of the offending literal or stage; `fill prev(7831)`, `limit 20001`, `ts.lag(px.close, 7831)` and `xs.bucket(x, 1001)` fail `E109`; a 30Y+1D window fails `E121`; `9223372036854775808` fails `E122` while `9.3e18` is accepted as `F64`; 65 nested parentheses fail `E400` from the parser; `rg -n "unwrap_or\(i64::(MAX|MIN)\)|saturating_(add|sub|mul)" crates/sentinel-squant/src/query` returns no match.
- [ ] **[M1]** *(A1-r2, M1-2)* **Structural cut-off per scan.** For each of the 24 goldens, a test walks the planner's scan and lookup nodes (not the SQL text): every node that reads a dataset with a knowledge column carries exactly one cut-off predicate (`known_at`/`known_at_ns ≤` the frame's cut-off, or `≤ as_of` for the outer scan bound), and none is missing on any `LATERAL` lookup, window child frame or `of(...)` frame. A planner node without it fails the test with its dataset and frame name.
- [ ] **[M1]** *(A1-r2, M1-3)* **FY1 invariance (compile level).** The SQL fragment that decides FY1/FQ1 for `est.eps(offset = 1)` is byte-identical across three queries that differ only in the other items they select (none, `fa.revenue`, `fa.eps_diluted(period = FQ)` + `px.close`), and its `fundamentals_pit` predicate references no `metric`.
- [ ] **[M1]** *(A1)* Axis & aliases: each of the 18 aliases of §4.6.4 yields the same canonical AST and `query_hash` as its namespaced target; each of `avg`, `sum`, `median`, `count`, `min`, `max`, `wavg` fails `E220` with a hint naming both `ts.` and `xs.` spellings; `rolling(x, 63B, std)` ≡ `ts.std(x, 63B)`.
- [ ] **[M1]** *(A1)* Typing: one failing fixture query per A1 error code `E120`–`E244`, `E320`–`E323` returns exactly that code and a span inside the offending token(s); `let` bindings resolve inside `screen(...)` with `xs.*` ranging over the screen's base universe (golden SQL); `of` with an `ODI:` literal fails `E235`.
- [ ] **[M1]** *(A1)* Dataset gating: with a probe lacking each of `estimates_pit`, `holdings_pit`, `peers`, `portfolios`, `entity_map`, `fundamentals_pit`, every construct of §4.6.7–§4.6.8 that needs it fails `DatasetUnavailable { dataset }` naming that dataset; with all datasets present the same queries compile to golden SQL.
- [ ] **[M1]** *(A1)* Function registry: `functions_registry_json()` is byte-identical across two runs and to `tests/fixtures/query/functions.v1.json`, ≤ 256 KiB, and validates against the §4.5.2 shape; the set of names the type checker accepts (functions, universe constructors, stages, options, accessors) equals the registry's set (bidirectional test); every entry has a non-empty `doc`, a `pit` line and ≥ 1 example, and every example compiles against the all-datasets-present probe.
- [ ] **[M2]** *(A1-r3, MF-7, SPEC-0009 MF-3i)* Through host service `query.compile` from a worker: the doubling `let` chain and the 10,000-deep AST JSON raise a Python `ValueError` carrying `E400`/`E421`, the host process's peak RSS grows < 32 MiB and the call returns in < 200 ms (*(A1.1, P-6)* the time bound measured as in criterion (a) of the bounded-compile criterion above, not asserted in default `cargo test`); an AST whose `as_of` exceeds `HostCallContext.as_of_ceiling` fails `E305` even when the worker sends no ceiling of its own. *(A1-r4, R4-5)* `query.run` with an `as_of` one day after the injected clock fails `E305` and runs no job.
- [ ] **[M2]** *(A1)* `catalog.functions` through the router returns the registry JSON byte-identical to `functions_registry_json()`; `sq.fn.registry()` returns the same document.
- [ ] **[M3]** *(A1-r1)* No code under `apps/desktop/src-tauri/src/squant/**` names `JupyterManager` (grep) *(A2: nor `WorkerPool`, nor any `sentinel_squant` item; the runtime is the only composition root)*. *(A1-r2; the CSP half of this criterion moves with D-CSP-1 to the SPEC-0020 follow-up PR of §4.9, where `csp` and `devCsp` must equal exactly `main`'s strings with the one directive inserted, and `connect-src` contains no `127.0.0.1`)* `apps/desktop/src-tauri/tauri.conf.json` is not in this PR's diff.
- [ ] **[M3]** *(A1-r2, R2-18)* `uv` sidecar: `tauri.squant-release.conf.json` contains exactly `{"bundle": {"externalBin": ["binaries/uv"]}}` *(A2: exactly `{"bundle": {"externalBin": ["binaries/uv", "binaries/sentinel-squant-runtime", "binaries/sentinel-squant-app"]}}`)*; `cargo check -p sentinel-desktop` and `npm --prefix apps/desktop run build` pass with `src-tauri/binaries/` empty; a host test constructs `UvProvisioner` with the candidate order of §4.9 and, given a fixture sidecar whose hash differs from the pin, falls through to `<squant_home>/tools/uv/0.13.13/` and otherwise reports the documented error; the PR body records the `uv` 0.13.13 dependency licence audit with zero GPL/AGPL/LGPL findings.
- [ ] **[M3]** *(A2)* **Runtime.** `sentinel-squant-runtime` started by a test host over stdio: it refuses to run without a valid `K_pair` handshake (wrong key, wrong role, second `Hello`, no `Auth` within 5 s → exit non-zero); `install_record_tag_source` is called before any `WorkerPool` (a test source that records the order); every `read_record` obtains its tag through `squant.record_tag` on the channel (fake host) and fails with `PolicyKeyUnavailable` when the fake host answers `VAULT_LOCKED`; `catalog.watchlist` is served through `squant.watchlist.members`; a forwarded `query.run` from caller `squant` with an `as_of` one day after the injected clock fails `E305`; a 100,000-row `query.run` result is an Arrow IPC stream file in the spool (byte-identical to the batches, no JSON), released on `squant.spool_release`, deleted after 60 s if not released, and a fifth unreleased result returns `BUSY`; with a fixture project whose verified record holds one schedule with `enabled = true` the runtime sends `boot_hint { start_at_boot: true }`, after that schedule is set to `enabled = false` (or its record is tampered) it sends `false` and keeps running; a worker's `open()` of a spool file raises `PermissionError`; the process exits within 5 s of stdin EOF; no log line contains a payload (canary string in a query literal); on Linux, `open("/proc/<runtime pid>/environ")` from a same-user test process fails with `EACCES` (non-dumpable); the runtime sends no frame kind other than `ControlReq` (a frame-trace test over a full call, an Arrow call, an event and an `llm.stream`) and receives only `ControlResp`, `LlmStreamEvent` and `Error`.
- [ ] **[M3]** *(A2)* **No pool in the desktop.** `python3 tools/check_deps.py` passes with `sentinel-desktop` no longer allowed to depend on `sentinel-squant` (new self-test case rejects that edge); `rg -n "WorkerPool|build_router|JupyterManager" apps/desktop/src-tauri/src` finds nothing.
- [ ] **[M3]** Desktop tests: SQuant runtime is NOT constructed before the first `squant_*` command *(A2: no `squant.*` op is sent to the host, so the host starts no runtime)*; `squant_control("catalog.fields")` returns the catalog; *(A1)* `squant_control("catalog.functions")` returns the registry; `squant_arrow("query.run")` returns Arrow IPC bytes for a 100,000-row fixture result *(A2: read from the spool file named by `squant.call_arrow`, with its length and SHA-256 checked)* and JSON is never used for it; unknown op prefixes fail with `IpcError::Squant { code: "unknown_op", .. }`; `bindings.ts` is regenerated and in sync.
- [ ] **[M3]** `squant-bootstrap.test.ts` proves *(A1)* a `../widgets/squant/index.ts` module in the widget `ModuleMap` is discovered by the existing pack glob when present and ignored when absent, that `apps/desktop/src/ipc/squant/index.ts` is never picked as the DataHub module, and that `.VOLARB` resolves to a `".*"` registration when no exact match exists; all pre-existing `src/__tests__/**` — including `static-invariants.test.ts`, byte-unchanged — pass.
- [ ] **[M2]** License audit exits `0` on the fully resolved `--all-extras` environment: zero GPL/AGPL/LGPL packages; only the documented ⚠ exceptions in force (§4.12 rows not superseded, plus those approved by the SPEC-0009 Jupyter amendment) *(A1: was "only the three documented ⚠ exceptions")* appear, each pinned; none of the Excluded packages is resolvable from `uv.lock`.
- [ ] **[M1–M3]** §5 budgets met on the fixture (compile and registry budgets in M1; worker budgets in M2; transfer-to-WebView and startup budgets in M3); benchmark output recorded.
- [ ] **[all]** Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, locks across `.await` in production Rust; zero `console.log` in `apps/desktop/src/ipc/squant/**` *(A1 path)*; zero `print(` in `python/squant/src/squant/{query,universe,fields,entities}/**` (structured logging only).
- [ ] **[all]** *(A1, replaces the pre-A1 "do not commit `Cargo.lock`" hygiene)* `git diff main -- Cargo.lock` adds only packages newly introduced by this PR's `Cargo.toml` change (no version change or removal of any pre-existing package), and the PR body contains that diff verbatim.
- [ ] **[all]** All commands in Section 6 (the milestone subset of §8) exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] **[all]** `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`) — and *(A1)* zero files outside the milestone's subset in §8 — and zero files under the Wave 6 reserved paths.
- [ ] **[all]** Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. Implementation Milestones *(A1)*

Each milestone is one PR from its own worktree/branch, reviewed and merged independently. Every PR commits its own `Cargo.lock` delta (§2) and runs the listed command subset.

| | **M1 — pure-Rust compiler, catalog, function registry** | **M2 — Python SDK & worker execution** | **M3 — desktop host & typed client** *(A2: SQuant runtime & proxies)* |
|---|---|---|---|
| **Branch** | `feat/spec-0015-m1-query-compiler` | `feat/spec-0015-m2-sdk-execution` | `feat/spec-0015-m3-host-wiring` |
| **Needs merged** | nothing beyond `main` today (`sentinel-core` only) | SPEC-0009 **M1** *(A1-r3: milestone named)* (worker pool, host services, read-only handles, `_runtime`) and M1; SPEC-0009 M2 depends on this milestone (its `viz` layer) | M2; *(A2)* SPEC-0026 M3 (SQuant processes) (runtime spawn, `squant_runtime` channel, `squant.call*`, `squant.record_tag` for `SquantRuntime`; X-15-A2-1, X-16-A2-1); SPEC-0006 A4.1 (the desktop's host client); the ADR-0003 §12.2/§12.4 governance text applied |
| **Paths** | `crates/sentinel-squant/Cargo.toml` (M1 deps of §4.2 + `[[bench]] query_bench`), `Cargo.lock` (delta), `src/lib.rs` (`pub mod query; pub mod catalog;` only), `src/query/**`, `src/catalog/**`, `tests/query_*.rs`, `tests/catalog_*.rs`, `tests/fixtures/query/**`, `benches/query_bench.rs` | remaining `Cargo.toml` deps + `[[bench]]` stubs, `Cargo.lock` (delta), `build.rs`, `src/lib.rs` (`pub mod control;` + cfg-gated Wave 6 modules), `src/control/**`, `tests/control_*.rs`, `benches/{studio,backtest}_bench.rs`, all `python/squant/**` paths of §2 | all `apps/desktop/**` paths of §2 *(A2: the `SHP1` proxy)*; *(A2)* `src/runtime/**`, `src/bin/sentinel-squant-runtime.rs`, `tests/runtime_*.rs`, the `[[bin]]` line, `check_deps.py` (narrow). *(A1.1, TL-1, placeholder for SPEC-0009 X-09-A2-3; A2: rewritten)* The composition root is the runtime (`src/runtime/**`), which implements `sentinel_squant::RecordTagSource` over its host channel (op `squant.record_tag`, role `squant_runtime`, SPEC-0009 §4.8.1 as amended by A3) and calls `install_record_tag_source` before it builds any `WorkerPool`; the desktop holds no tag source. The reserved vault entry stays a SPEC-0027 request (X-09-A2-3 item 1) |
| **Commands (§6 subset)** | `cargo check`, `cargo clippy`, `cargo test -p sentinel-squant`, `cargo bench -p sentinel-squant --bench query_bench`, `cargo deny check`, `python3 tools/check_deps.py`, `sentinel_progress.py --local`, `git diff main -- Cargo.lock` | M1 set + `uv sync …`, `pytest`, license audit | full §6 list |
| **§7 criteria** | those tagged **[M1]** and **[all]** | **[M2]** and **[all]** | **[M3]** and **[all]** |

- **M1 may start before SPEC-0009 merges**: it has no runtime coupling — no `WorkerPool`, `SQuantError`, host service, Python or DuckDB; `QueryError` is self-contained and `DatasetProbe` is a plain struct built by tests. Its overlap with SPEC-0009 is limited to distinct lines of `crates/sentinel-squant/Cargo.toml`, `src/lib.rs` and `Cargo.lock`; whichever PR merges second rebases (no semantic conflict). SPEC-0009 creates nothing under `src/{query,catalog,control}/**`.
- **A1 features by milestone.** *M1 (grammar, typeck, sqlgen, registry, golden SQL — no data needed):* everything in §4.6 — `ts.*`/`xs.*`/`rolling`, aliases and `E220`, literals/relative dates, per-field params, metadata accessors, `in`/`between`, string/date/math functions, `group by`, `let` in `screen`, fiscal references/ranges/calendarisation, `est.*` and `BFn`, all new universes, `of`, pair statistics, `options`, error codes, `squant.functions.v1`. *M2 (execution over synthetic fixtures):* numeric parity, look-ahead (a)–(j), `catalog.functions` op, Python builder parity, `portfolios` materialisation via `squant.portfolio`. *M3:* desktop exposure of `catalog.functions` through `squant_control`.
- **Dataset-gated in production** (fully specified and tested on synthetic fixtures; `DatasetUnavailable` on a real store until a writer exists): `est.*` (`estimates_pit` — no writer Spec yet), `holdings("ODI:…")` (`holdings_pit` — no writer Spec yet), `peers(scheme = "curated:…")` (`peers` — no writer Spec yet), `holdings("PORT:…")`/`portfolio` (`portfolios` — until SPEC-0017's `squant.portfolio` is installed), `fa.*` fiscal features, `all`, `listing`, `primary`, `peers(scheme = "sector")`, per-field `currency` (`fundamentals_pit` / `entity_map` — SPEC-0029 writers).
- *(A1-r1)* **Merge gates.** None of M1–M3 relies on the `AGENTS.md` rules ADR-0002 changes, so none waits for that governance PR (ADR-0002 §9). M2 needs CI increment 1 of SPEC-0009 §6.1 (uv/pytest/licence/advisory jobs) on `main`. *(A1-r2)* M3 carries no CSP edit (D-CSP-1 is applied by SPEC-0020, §4.9) and therefore waits for no sign-off. M3's `uv` sidecar needs, for release builds only, the fetch script of SPEC-0009 §6.1 increment 3 (*(A1-r3)* owned by SPEC-0009 M1, which M3 depends on through M2); M3 itself merges without the binary, because its checks run with `binaries/` empty. *(A1-r3; A1-r4, R4-6 wording)* "CI increment 1 on `main`" means the CI chore merged (it has: `squant-python` is in `ci.yml`). No CI job is a required check: the gate commands are run locally by the implementer with literal output in the PR and re-run locally by the Tech Lead before merge, and `ci.yml` runs only when the Tech Lead dispatches it on the self-hosted WSL runner.
- **Wave 6 unblocking:** SPEC-0016/0017/0018 Rust/Python registration hooks land with M2; desktop hooks (typed client, `.*` fallback) land with M3. *(A2)* SPEC-0016 M1.1 (the SQuant app shell, demo-only) does not need M3; SPEC-0016 M2 does. SPEC-0016's SQQ Builder/Reference and SPEC-0018 may consume the registry JSON fixture from M1 for their own tests before M2/M3 merge.
