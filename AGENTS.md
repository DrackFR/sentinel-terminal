# Sentinel — Operational Constitution

Tool-agnostic engineering constitution for **Sentinel**, a high-density desktop financial research terminal with an embedded quantitative runtime (**Sentinel BQuant**) and **Obsidian & Brushed Silver** design system. All AI agents (Claude Code, Codex, Antigravity, MCP agents) and human contributors MUST follow this document.

## 1. Frozen Tech Stack

Do not introduce alternative runtimes, UI frameworks, or databases outside this baseline without a human-approved architectural ADR:

- **Core & Concurrency:** Rust (Cargo Workspace, Tokio async runtime, `sonic-rs` SIMD JSON).
- **Desktop Shell & UI:** Tauri 2 + TypeScript WebView frontend (`tauri-specta` typed IPC).
- **High-Density Rendering:** FINOS Perspective (WASM Web Worker) for grids/heatmaps/pivots; TradingView Lightweight Charts (Canvas) for 2D charts; isolated WebGL for 3D/graphs.
- **Storage & Analytics:** DuckDB (in-process OLAP) + immutable Apache Parquet + Apache Arrow IPC (optional Apache DataFusion over Arrow); SQLite + AES-256-GCM encrypted vault for local state and BYOK credentials; optional QuestDB for continuous tick/orderbook recording.
- **Quantitative Runtime (BQuant):** Persistent Python worker pool managed by `uv`, exchanging data via Apache Arrow IPC / shared memory; Marimo reactive notebooks + `.CMD` declarative widgets.
- **Document KPI Extraction:** IBM Docling (MIT) + PaddleOCR-VL-1.6 (Apache-2.0) with audit trail.

## 2. Closed Workspace Map

No agent may create top-level crates or directories outside this map unless explicitly authorized by an approved Spec:

- `crates/sentinel-core/` — Canonical bitemporal schemas, corporate actions model, entity graph IDs, DataHub contracts, and 82-command registry (`#[sentinel_cmd]`).
- `crates/sentinel-storage/` — DuckDB + Parquet analytical persistence, SQLite transactional state, AES-256-GCM BYOK vault, and look-ahead bias guards.
- `crates/sentinel-providers/` — External data connectors (TET trait), GCRA/Token Bucket rate limiter, WebSocket manager (`sonic-rs`), and per-provider `provider.toml` manifests.
- `crates/sentinel-squant/` — Rust-supervised `uv` Python worker pool, Arrow IPC / shared-memory bridge, read-only storage access, and `as_of_date` enforcement.
- `crates/sentinel-host/` — Out-of-process composition host (ADR-0001, SPEC-0026): the only process that links providers and storage together; sole holder of the unlocked BYOK vault; ingests on demand, persists through the storage single-writer seam and reports to the desktop over authenticated local IPC (`SHP1`, Named Pipes / Unix sockets, never TCP). No crate depends on it.
- `crates/sentinel-llm/` — Multi-provider LLM gateway (BYOK).
- `crates/sentinel-extract/` — Auditable document KPI extraction (Docling + PaddleOCR-VL) with provenance trail.
- `crates/sentinel-mcp/` — Native MCP server (stdio transport).
- `apps/desktop/` — Tauri 2 shell, WebView UI, Obsidian & Brushed Silver theme tokens, command bar, and Perspective/Lightweight Charts views.
- `tools/` — Deterministic repository tooling, including `tools/sentinel_progress.py` (`docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`).

## 3. Non-Negotiable Engineering Rules (S1–S6)

Every rule must be enforced via compiler checks, lints, or CI gates:

- **S1 — Unidirectional Layer Hierarchy:** Cargo workspace and CI dependency-graph checks forbid inverted dependencies. `apps/desktop` (UI layer) NEVER imports `sentinel-providers` or direct HTTP clients; `sentinel-storage` contains zero domain logic; `sentinel-core` imports zero internal workspace crates and zero UI/HTTP dependencies.
- **S2 — Zero UI / Main-Thread Blocking:** All network I/O, disk I/O, and DuckDB/SQLite queries execute asynchronously (`tokio::spawn` / `spawn_blocking`). Strict Clippy denies `.unwrap()`, `.expect()`, and holding locks across `.await` in production crates.
- **S3 — Typed IPC & Zero Heavy JSON:** Control commands use `tauri-specta` for strict Rust↔TypeScript typing. Time series and tabular payloads exceeding **1,000 rows** MUST travel exclusively via binary **Apache Arrow IPC** (never JSON); custom lints block JSON serialization on analytical types.
- **S4 — Single DataHub & Unified Cache:** Panels only subscribe to canonical DataHub topics (e.g., `market:quote:<FIGI>`, `macro:pit:<SERIES>`) and NEVER maintain parallel local caches or direct vendor fetches.
- **S5 — Structured Telemetry & Zero Secret Leaks:** Lints forbid `println!`, `dbg!`, and `console.log` in production code. Use structured logging with mandatory credential redaction and pre-commit secret scanning. BYOK keys never enter Git or logs.
- **S6 — License, MSRV & Security Hygiene:** CI (`cargo-deny`) blocks GPL/AGPL/LGPL dependencies and known vulnerabilities, validates pinned MSRV, and requires auditing code and ML model-weight licenses separately.
  - **Personal-use data sources (owner decision, 2026-12-09):** Unofficial/personal-use sources (e.g. audit P-65: Yahoo, TradingView, ForexFactory) are allowed for personal local use only; they MUST declare `use_class = "personal_use"` in `provider.toml`, remain **off by default** behind a single setting (`personal_use_sources_enabled` in `host.toml`; zero network calls when off), show a clear "Personal use" label wherever their data appears, and NEVER be enabled or shipped in a distributed build.
    - **Amendment (owner decision, 2026-12-10):** personal-use sources are now **on by default** (a fresh profile with no `host.toml` line has them on, debug and release); SET still turns them off by writing `false`.

## 4. Single Data-Flow Rules (D1–D5)

- **D1 — Canonical Identity at Boundary:** Convert all raw vendor tickers to canonical IDs (OpenData.org, OpenFIGI, GLEIF LEI) at ingestion before storage or broadcast.
- **D2 — Single Pub/Sub Flow:** Producers publish through `DataHub` under explicit `TopicPolicy`; UI views are read-only subscribers.
- **D3 — Bitemporal & Raw-Price Separation:** Persist macro observations with `(observation_date, known_at, vintage_id)` and store raw OHLCV separately from dated corporate action events and adjustment factors.
  - **`known_at` must never be earlier than the moment the value became public** (no look-ahead). `as_of` is a full UTC instant, so a time-of-day error is look-ahead.
  - **A local wall-clock publication time** is interpreted in the source's IANA timezone and converted with `jiff` (DST-aware, `.later()` on ambiguity). It is never read as UTC. Examples: EDGAR is `America/New_York`; CVM, BCB and IBGE are `America/Sao_Paulo`.
  - **A date-only publication field** maps to the **start of the next day in the source's timezone**, because the time of day is unknown. When the source timezone is unknown, use the end of that day in UTC−12 (`D+1 12:00Z`). Midnight UTC of the date is forbidden.
  - **`vintage_id` must identify one publication uniquely within a series.** A version number that repeats across different filings is not enough.
  - First-capture time (`captured_at`) is an allowed upper bound when the source publishes no time at all.
- **D4 — Binary Analytical Transport:** Move analytical batches (>1,000 rows) across Rust↔UI and Rust↔BQuant strictly via Apache Arrow IPC or shared memory.
- **D5 — Explicit Freshness & Provenance:** Tag every live/delayed surface with freshness badges (`A`, `L`, `S`/`STALE`, `*`); tag every AI-extracted KPI with document hash, literal quote, page number, and review state (`auto_extracted` vs. `human_verified`).

## 5. Mandatory Multi-Agent Workflow (SDD + Worktrees)

1. **Context Loading:** Before acting, read `/AGENTS.md`, the target subsystem's `AGENTS.md`, and the active `specs/SPEC-XXXX.md`. Consult `docs/architecture/*` only on demand.
2. **Spec-Driven Development (SDD):** Never write production code without an approved atomic specification (`specs/SPEC-XXXX.md` based on `specs/TEMPLATE.md`).
3. **Role Separation:**
   - **Architect:** Read-only on code; writes only governance docs and `specs/SPEC-XXXX.md`.
   - **Implementer:** Executes one Spec inside an isolated **Git Worktree** on a dedicated branch (`feat/`, `fix/`, `perf/`).
   - **Reviewer & Perf Auditor:** Clean-context review of `git diff`, benchmark outputs, and Spec compliance (S1–S6, D1–D5, hot-path `.clone()`, blocking calls, secret leaks).
   - **Human Engineer:** Final stage-gate sign-off before merging to `main`.
4. **Ownership Boundary Enforcement:** Implementers MUST NOT edit files outside the active Spec's closed `Scope & Ownership Boundary`, and MUST NOT modify `AGENTS.md`, `CLAUDE.md`, or reference benchmarks unilaterally.
5. **No Formatter Churn:** Never run repo-wide auto-formatters or modify formatting outside lines touched by your diff.
6. **Honest Verification & Structured Handoffs:** NEVER check off test/benchmark boxes without literal command output from the current run. Pass context across agents strictly via `.sentinel/handoff-template.json` schema (no raw chat dumps).

## 6. Commit Convention

Use imperative lowercase prefixes matching `<type>(<scope>): <summary>`:
- `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `chore`

## 7. Standard Local Verification Commands

Run all applicable checks before opening a PR or completing a handoff:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
python3 tools/sentinel_progress.py --local
```
