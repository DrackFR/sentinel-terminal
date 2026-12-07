# SPEC-0011: Workspace Expansion (BQuant → SQuant, LLM/Extract/MCP Skeletons, S1 Rows) & Wave 3 Core Pre-Flight Contracts

- **Spec ID:** `SPEC-0011`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 kickoff (Sequential — 1 Agent)`. `SPEC-0006` ∥ `SPEC-0007` branch from `main` only **after** this Spec is merged.
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: Claude Opus 5.5 (high effort), clean context, never the implementing session)*
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003`, `SPEC-0004`, `SPEC-0005` (all merged); `SPEC-0019` (progress dashboard 2.0, merged as PR #3)
- **Blocks:** `SPEC-0006` (A1), `SPEC-0007` (A1, §4.0), `SPEC-0009` A1 (crate move), `SPEC-0012`, `SPEC-0013`, `SPEC-0014` (crate skeletons + S1 rows)
- **Target Subsystem(s):** `crates/sentinel-core` (+ nested `sentinel-cmd-macro`), `crates/sentinel-squant` (moved from `crates/sentinel-bquant`), `crates/sentinel-llm`, `crates/sentinel-extract`, `crates/sentinel-mcp` (new skeletons), root `Cargo.toml`, `tools/check_deps.py`, `apps/desktop` (catalog/parser rename, registry/shell identity hook, `src-tauri` crate rename only)
- **Branch / Worktree Convention:** `feat/spec-0011-workspace-expansion`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-core/AGENTS.md`, `apps/desktop/AGENTS.md`

> **Pre-flight context (2026-12-07, Architect — audited against `main` @ `dc4fe9e`, after SPEC-0019 PR #3 merged):** this Spec gathers every cross-cutting change that the Wave 3 parallel pair (`SPEC-0006` ∥ `SPEC-0007`) and the Wave 4–6 crates need from protected shared paths. It runs alone, so the parallel Specs keep disjoint boundaries and never edit `crates/sentinel-core/**`, root `Cargo.toml`, `tools/**`, `src/registry/**` or `src/shell/**`.
>
> **Inputs.** (a) The human-owner decision to rename our quantitative module **BQuant → SQuant** (SPEC-0009 A1). (b) The `SPEC-0006` readiness audit (freshness policy, topic table, payload/schema builders, object-safe sink, re-exports, identity hook). (c) The `SPEC-0007` readiness audit (venue-native keys, PERP/PM topics, stream payloads, funding normalization, envelope validation, recorder partitioning and frozen segment schemas). (d) Cheap SPEC-0002 / SPEC-0005 reviewer debt.
>
> **Reconciliation decisions (binding; §4.6 lists every audit request and the delivered name):**
> - **R1 — Payload names follow SPEC-0007 §4.0, which is already binding for its implementer.** The SPEC-0006 audit's proposed `TradePrint` and `PredictionBookDelta` are **not** created. Trades of every asset class use `TradeTick`. Prediction-market books use `OrderBookSnapshot` / `OrderBookDelta` keyed by `InstrumentKey::Venue`. The status-only variant is `Status(StreamStatusUpdate)`; its badge still travels in `envelope.freshness`.
> - **R2 — DataHub frame schemas.** `orderbook_delta_arrow_schema()` renames its `figi` column to `instrument_key` (no consumer exists outside core). The audit's `trade_print_arrow_schema()` / `prediction_book_arrow_schema()` become `trade_tick_arrow_schema()` and `orderbook_snapshot_arrow_schema()` (shared by FIGI and venue instruments), plus `perp_stats_arrow_schema()` and `stream_status_arrow_schema()`. The recorder's `stream_*` schemas are separate and frozen exactly as SPEC-0007 §4.0.4.
> - **R3 — `MarketId` is kept** as a validated type and re-exported, but no topic uses it any more (`PredictionBook` is now keyed by `VenueInstrumentKey`).
> - **R4 — Identity DTOs stay in SPEC-0006.** `IdentityQueryDto` / `ResolvedIdentityDto` are specta wire types and core has no specta; core gains nothing for them. This Spec freezes only the **TypeScript** shapes (`registry/contracts.ts`) and the no-undo plumbing (`registry/bootstrap.ts`, `shell/**`).
> - **R5 — Freshness is per topic.** Core adds `FreshnessPolicy` inside `TopicPolicy` and the shared 30 s silence constant. `FreshnessBadge::from_age`, `LIVE_MAX` and `DELAYED_SHORT_MAX` are byte-for-byte unchanged (SPEC-0014 and the TS `classifyFreshness` depend on them).
> - **R6 — Command status promotion** moves to a single Architect-owned table, `crates/sentinel-core/src/command_status.rs` (§4.4.9).
> - **R7 — No new external dependency anywhere.** Every addition uses crates already in `sentinel-core` (`arrow-array`, `arrow-schema`, `jiff`, `serde`, `thiserror`, `toml`). SPEC-0007 needs no new provider dependency (SPEC-0007 A1 lists the pre-declared set), so `crates/sentinel-providers/Cargo.toml` only gets a comment edit.
> - **R8 — Lockfile.** The rename and the three skeletons change only workspace-member entries of `Cargo.lock`; the external package set stays identical (§7). The implementer never commits `Cargo.lock` (process note below). Because CI runs `--locked` (SPEC-0001 A3), the Architect pushes **one** lockfile-sync commit to the PR branch before review; its diff must pass `LOCK_EXTERNAL_SET_UNCHANGED_OK`.
> - **R9 — Dashboard.** The merged SPEC-0019 generator (`tools/sentinel_progress.py` → `tools/dashboard/**`) still hard-codes `"BQuant & AI Cockpit"` / `"BQuantAiCockpit"` in `tools/dashboard/legacy.py`. After this Spec it logs 8 **non-fatal** registry anomalies (`declared in domain 'SQuantAiCockpit', expected 'BQuantAiCockpit'`). Domain totals stay `[12,18,10,14,10,10,8]`, so the CI `CATALOG_OK` assertion and `python3 -m unittest discover -s tools/tests` keep passing. The Architect updates the dashboard table in a separate one-line commit. This Spec MUST NOT touch `tools/sentinel_progress.py`, `tools/dashboard/**` or `tools/tests/**`.
>
> **GitHub process (human owner, 2026-12-07):**
> - Create the worktree on `feat/spec-0011-workspace-expansion` from an up-to-date `main`.
> - Push the branch and open a **draft PR** before the first substantive commit lands.
> - Commit **and push** often; small, reviewable commits (suggested order: crate move → skeletons → `check_deps.py` → core contracts → desktop).
> - CI runs on the PR. Reviews happen on the PR diff. The merge goes through the PR after the human stage-gate.
> - **Never commit `Cargo.lock`** (see R8) and never commit `docs/progress.*`.
> - Never run repo-wide formatters (`cargo fmt --all`, `prettier` on the tree). Format only the files you edit.

---

## 1. Goal

Expand the closed workspace for Waves 3–6 and freeze the Wave 3 core contracts in one sequential change:

- rename our quantitative module crate `sentinel-bquant` → **`sentinel-squant`** and the `BQuantAiCockpit` command domain → **`SQuantAiCockpit`** ("SQuant & AI Cockpit"), with catalog parity intact on both the Rust and the TypeScript side;
- scaffold the empty `sentinel-llm`, `sentinel-extract` and `sentinel-mcp` crates as workspace members;
- encode their Rule S1 layer rows in `tools/check_deps.py`, with self-test cases that prove each forbidden edge is rejected;
- add to `sentinel-core` the venue-native instrument keys, PERP/PM topics, stream payloads, envelope validation, per-topic freshness policy, canonical Arrow schemas and builders, recorder partitioning and the object-safe `DataHubSink` that SPEC-0006 and SPEC-0007 consume;
- land the desktop identity-resolution hook so a live identity resolution never creates an undo entry.

When complete, `main` has 9 workspace members, `check_deps.py` passes on the real graph and on 30 synthetic self-test cases, the 82 commands are intact, `cargo deny check` is unchanged, and every SPEC-0006/SPEC-0007 "consumed from SPEC-0011" item exists on `main` with the exact signature given in §4.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths listed below, inside an isolated Git Worktree. Touching any unlisted file is a blocking violation.

### Authorized Paths (Closed List)

**Workspace root**
- `Cargo.toml` *(only `[workspace] members` and the internal entries of `[workspace.dependencies]`; §4.1, §4.2)*

**Crate move (`git mv`, history preserved)**
- `crates/sentinel-bquant/**` → `crates/sentinel-squant/**` *(the whole directory, in one `git mv`)*
  - `crates/sentinel-squant/AGENTS.md`: moved **byte-identical**; its text is edited later by the Architect only.
  - `crates/sentinel-squant/Cargo.toml`: package `name` and `description` only.
  - `crates/sentinel-squant/src/lib.rs`: crate doc heading, `CRATE_ID` literal, doc text.

**New skeleton crates**
- `crates/sentinel-llm/Cargo.toml`, `crates/sentinel-llm/src/lib.rs`
- `crates/sentinel-extract/Cargo.toml`, `crates/sentinel-extract/src/lib.rs`
- `crates/sentinel-mcp/Cargo.toml`, `crates/sentinel-mcp/src/lib.rs`, `crates/sentinel-mcp/src/main.rs`, `crates/sentinel-mcp/tests/bin_smoke.rs`

**Core (`sentinel-core`)**
- `crates/sentinel-core/src/datahub.rs`
- `crates/sentinel-core/src/freshness.rs`
- `crates/sentinel-core/src/error.rs` *(one new variant, §4.4.7)*
- `crates/sentinel-core/src/commands.rs`
- `crates/sentinel-core/src/registry.rs`
- `crates/sentinel-core/src/command_status.rs` *(new)*
- `crates/sentinel-core/src/corporate_actions.rs` *(the `as_of_day` floor fix and its regression test only)*
- `crates/sentinel-core/src/lib.rs`
- `crates/sentinel-core/sentinel-cmd-macro/src/lib.rs` *(the 8 `QNT…JRNL` domain rows only)*
- `crates/sentinel-core/benches/core_bench.rs` *(new bench functions only; existing ones unchanged)*

**Comment / literal-only rename edits outside the moved crate**
- `crates/sentinel-storage/Cargo.toml` *(the S1 comment line only)*
- `crates/sentinel-providers/Cargo.toml` *(the S1 comment line only; no dependency change)*
- `crates/sentinel-providers/tests/wiring.rs` *(the `banned` list literal only, §4.1)*

**Tooling**
- `tools/check_deps.py`

**Desktop**
- `apps/desktop/src-tauri/Cargo.toml` *(the `sentinel-bquant` dependency line and the S1 comment only)*
- `apps/desktop/src-tauri/src/lib.rs` *(`sentinel_squant::CRATE_ID` and the `health_snapshot` test literal only)*
- `apps/desktop/src/command-bar/catalog.ts`, `apps/desktop/src/command-bar/parser.ts` *(rename only, §4.1)*
- `apps/desktop/src/registry/contracts.ts`, `apps/desktop/src/registry/bootstrap.ts`
- `apps/desktop/src/shell/Shell.ts`, `apps/desktop/src/shell/layout.ts`, `apps/desktop/src/shell/PanelView.ts`
- `apps/desktop/src/__tests__/catalog-parity.test.ts` *(the single token `"BQ"` → `"SQ"` in the `abbrev` array; nothing else)*
- `apps/desktop/src/__tests__/identity-hook.test.ts` *(new)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, every `crates/*/AGENTS.md` and `apps/*/AGENTS.md` **content** *(the only allowed operation is the byte-identical `git mv` of `crates/sentinel-bquant/AGENTS.md`)*
- `Cargo.lock` *(never committed by the implementer; R8)*, `deny.toml`, `rust-toolchain.toml`, `.github/**`
- `crates/sentinel-core/Cargo.toml`, `crates/sentinel-core/sentinel-cmd-macro/Cargo.toml` *(no new dependency)*
- every other file under `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**` (including `src/stream/**`, owned by SPEC-0007)
- `apps/desktop/src/ipc/**` *(SPEC-0006)*, every other file under `apps/desktop/src-tauri/**` *(SPEC-0006)*, `apps/desktop/{package.json,package-lock.json,tsconfig.json,index.html}`, `apps/desktop/src/{main.ts,styles,telemetry,widgets}/**`, every other file under `apps/desktop/src/__tests__/**`, `apps/desktop/src/command-bar/**` except the two files above, `apps/desktop/src/registry/mock-datahub.ts`, `apps/desktop/src/shell/FreshnessBadge.ts`
- `tools/sentinel_progress.py`, `tools/dashboard/**`, `tools/tests/**` *(SPEC-0019, merged; dashboard label fix is an Architect edit, R9)*
- `python/**`, `docs/**`, `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

Each item below is routed to its owner. None may be implemented here.

- **DataHub broker, watchdog, ring buffer, `SNF1` frames, tauri-specta bindings, `src/ipc/**`** — `SPEC-0006`. This Spec adds no `tauri-specta`/`specta` dependency; it only makes `check_deps.py` allow them for the desktop (§4.3).
- **Streaming connectors, WebSocket supervisor and recorder** — `SPEC-0007` (`crates/sentinel-providers/src/stream/**`).
- **Gap G1 (human ADR):** the out-of-process host / composition-root process (a new top-level path outside the closed workspace map) and the cross-process ingest protocol into the desktop DataHub, including bridging vault secrets into `SecretString` / `KalshiCredentials` and injecting `RecorderConfig::parquet_root`. Without it, SPEC-0007 producers never reach the desktop, because S1 forbids the desktop from linking providers. `DataHubSink` + `SinkPublisher` (§4.4.3) are the core seams G1 will use.
- **Storage amendments (SPEC-0003 A2 lineage):**
  - `AnalyticalStore::query_corporate_actions(&self, figi: &Figi, as_of: jiff::Timestamp) -> Result<Vec<CorporateActionEvent>, StorageError>`, reading the existing corporate-actions Parquet with `known_at <= as_of`. Until it lands, SPEC-0006 `fetch_ohlcv_arrow` returns `IpcError::AdjustmentUnavailable` for `SplitAdjusted`/`TotalReturn`.
  - *(optional)* `StateStore::list_secret_metadata(&self) -> Result<Vec<SecretMetadata>, StorageError>`, readable without unlocking the vault (no ciphertext read). Without it, `list_byok_metadata` returns `VaultLocked` in Wave 3.
  - *(future)* an instrument / vendor-ticker mapping table in SQLite and a `sentinel_core::EntityResolver` implementation (e.g. `StateStore` behind `Arc<dyn EntityResolver + Send + Sync>`). In Wave 3 only canonical FIGI input resolves, and no FIGI is ever invented.
  - **SA-5** (requested by SPEC-0014): a read-only API over the `stream_*` datasets under `parquet_root`, using the §4.4.6 schemas and filtering `received_at_ns <= as_of` (e.g. `query_prediction_book(key, as_of, depth)`). Storage never writes `stream_*` datasets.
- **Providers amendment (later):** the SPEC-0004 reviewer follow-ups (token-bucket tolerance `cell.of(1) * capacity`, a per-call maximum `Retry-After` wait, FRED query path filtering with `is_visible_as_of`, 503 + `Retry-After` applying a block) and optional POST support in `HttpGateway`.
- **Architect governance edits (implementers may not make them):**
  - `/AGENTS.md`: BQuant → SQuant wording, the closed workspace map (§2) gains `crates/sentinel-squant`, `sentinel-llm`, `sentinel-extract`, `sentinel-mcp`; D1 and S4 record that `VenueInstrumentKey` is the sanctioned canonical key for PERP/PM.
  - `crates/sentinel-providers/AGENTS.md`: the same D1 note, plus "Hyperliquid snapshot resync comes from WebSocket `l2Book` full snapshots (its info API is POST-only)".
  - `crates/sentinel-squant/AGENTS.md` text, `/CLAUDE.md` subsystem list (`crates/sentinel-bquant/AGENTS.md` → `crates/sentinel-squant/AGENTS.md`).
  - Spec headers: confirm that only Opus 5.5 / Gemini 4 Neon routing remains in the `SPEC-0005` and `SPEC-0009` headers (`SPEC-0006` and `SPEC-0007` are already done).
  - *(Applied 2026-12-07 in the spec set; listed for traceability.)* `SPEC-0006` A2: 11 topic forms, the broker calls `MarketTickEnvelope::validate()` and tracks `sequence` per `(topic, source_provider)`, the ring buffer uses the §4.4.5 builders, and the watchdog's `data_age` / `silence` are defined (§4.4.1 note).
  - *(Applied 2026-12-07 in the spec set; listed for traceability.)* `SPEC-0007` A2: a healthy but quiet stream publishes `Status(StreamState::Live)` keepalives (at most one per topic per 10 s) so the DataHub silence clock does not fire (§4.4.3), and a periodic local `BookSnapshot` carries the venue time of the newest frame on its connection.
  - The dashboard domain label (R9) and any command-status promotion (§4.4.9).
- **Frozen desktop contract gap (SPEC-0005 A2):** `WidgetMountContext` has only `canonicalFigi?: string`. A future widget Spec must request `instrumentKey?: string` for PERP/PM widgets through a `contracts.ts` amendment. Mapping `FreshnessMeta.updatedAtUtc` from `envelope.received_at_ns` and `sourceProvider` from `source_provider` is SPEC-0006's job.
- **Any new external crate, any `deny.toml` change, any command-status promotion, any Python package.**

---

## 4. Contracts & Types

### 4.1 BQuant → SQuant Rename (our module only)

Mentions of Bloomberg's product in `docs/architecture/**` are untouched (Architect, separately). `BQuantError`, `bquant_scratch` and the `bq.` Python API do not exist in code on `main`; the rule "rename everywhere" applies to any occurrence and is proven by the §6 grep gate.

| Path | Exact change |
|---|---|
| `crates/sentinel-bquant/` | `git mv crates/sentinel-bquant crates/sentinel-squant` (one command; `AGENTS.md` moves byte-identical, `R100`). |
| `crates/sentinel-squant/Cargo.toml` | `name = "sentinel-squant"`; `description = "Sentinel SQuant: Rust-supervised uv Python worker pool and Arrow IPC bridge."` The S1 comment line reads: depends ONLY on `sentinel-core`; never on providers, storage, llm, extract, mcp, tauri, HTTP clients or DB drivers. |
| `crates/sentinel-squant/src/lib.rs` | `//! # sentinel-squant`; `pub const CRATE_ID: &str = "sentinel-squant";`; doc text "Sentinel SQuant". The `depends_only_on_core` test stays. |
| `Cargo.toml` (root) | `members`: `"crates/sentinel-squant"` replaces `"crates/sentinel-bquant"`; `[workspace.dependencies]`: `sentinel-squant = { path = "crates/sentinel-squant" }` replaces the bquant line (plus §4.2 entries). |
| `crates/sentinel-core/src/commands.rs` | `Domain::BQuantAiCockpit` → `Domain::SQuantAiCockpit`; `name()` → `"SQuant & AI Cockpit"`; `ident()` → `"SQuantAiCockpit"`; `use Domain::{SQuantAiCockpit as SQ, …}` and the 8 `entry(…, BQ, …)` rows → `SQ`; comment `// 7. SQuant & AI Cockpit (8)`; `ParsedCommand::Dot` doc → "SQuant `.CMD` widget command". |
| `crates/sentinel-core/sentinel-cmd-macro/src/lib.rs` | the 8 rows `("QNT" … "JRNL", "BQuantAiCockpit")` → `"SQuantAiCockpit"`. The macro therefore rejects `domain = "BQuantAiCockpit"` by construction. |
| `crates/sentinel-core/src/registry.rs` | the 8 `#[sentinel_cmd(code = "QNT"…"JRNL", domain = "SQuantAiCockpit", status = "Planned")]` attributes; module doc updated for §4.4.9. |
| `crates/sentinel-core/src/lib.rs` | the mismatching-domain `compile_fail` doc example uses `domain = "SQuantAiCockpit"`. |
| `crates/sentinel-storage/Cargo.toml`, `crates/sentinel-providers/Cargo.toml` | S1 comment: `bquant` → `squant` (and list `llm`, `extract`, `mcp` among the forbidden). |
| `crates/sentinel-providers/tests/wiring.rs` | `banned` = `["sentinel-storage", "sentinel-squant", "sentinel-mcp", "sentinel-extract", "sentinel-llm", "tauri", "chrono"]`. |
| `apps/desktop/src-tauri/Cargo.toml` | `sentinel-squant.workspace = true`; comment: the UI layer may depend on core, storage and squant only, never on providers, llm, extract, mcp or direct HTTP/WS clients. |
| `apps/desktop/src-tauri/src/lib.rs` | `sentinel_squant::CRATE_ID`; test literal `["sentinel-core", "sentinel-storage", "sentinel-squant"]`. Nothing else (SPEC-0006 owns this file afterwards). |
| `apps/desktop/src/command-bar/catalog.ts` | `DOMAINS[6] = "SQuant & AI Cockpit"`; QNT row title `"SQuant Studio"`, keywords `"jupyter notebook marimo python quant squant query backtest"`; WIDGETS row title `"SQuant apps"` (keywords unchanged). |
| `apps/desktop/src/command-bar/parser.ts` | header comment: `` `.CMD` (SQuant) ``. |
| `apps/desktop/src/__tests__/catalog-parity.test.ts` | `abbrev` array: `"BQ"` → `"SQ"` (follows the Rust import alias). |

### 4.2 Skeleton Crates

Each skeleton inherits `version`, `edition`, `rust-version` and `publish` from the workspace, sets `[lints] workspace = true`, and depends **only** on `sentinel-core` (the minimal S1-legal edge; the owning Spec adds its other allowed edges). No external dependency. Root `[workspace.dependencies]` gains internal path entries for every internal crate so later Specs can use `{ workspace = true }` without editing the root manifest:

```toml
sentinel-core = { path = "crates/sentinel-core" }
sentinel-storage = { path = "crates/sentinel-storage" }
sentinel-providers = { path = "crates/sentinel-providers" }
sentinel-squant = { path = "crates/sentinel-squant" }
sentinel-llm = { path = "crates/sentinel-llm" }
sentinel-extract = { path = "crates/sentinel-extract" }
sentinel-mcp = { path = "crates/sentinel-mcp" }
```

| Crate | Owner Spec | Targets | S1 comment in `Cargo.toml` |
|---|---|---|---|
| `crates/sentinel-llm` | SPEC-0012 | lib | may depend on core, providers; never storage, squant, extract, mcp, desktop, tauri, DB drivers |
| `crates/sentinel-extract` | SPEC-0013 | lib | may depend on core, storage, providers, llm, squant; never desktop, mcp, tauri/UI crates |
| `crates/sentinel-mcp` | SPEC-0014 | lib + `[[bin]] name = "sentinel-mcp", path = "src/main.rs"` | may depend on core, storage; never providers, squant, llm, extract, desktop, UI crates, HTTP clients or servers |

`src/lib.rs` of each skeleton (shown for `sentinel-llm`; the other two differ only in names and doc text):

```rust
//! # sentinel-llm
//!
//! Multi-provider LLM gateway (BYOK). `SPEC-0011` only scaffolds the crate boundary;
//! `SPEC-0012` fills it. Rule S1 edges are audited by `tools/check_deps.py`.
#![forbid(unsafe_code)]

/// Stable identifier of this layer.
pub const CRATE_ID: &str = "sentinel-llm";

/// Name of the upstream layer this crate builds on (compile-time proof of the S1 edge).
pub const UPSTREAM: &str = sentinel_core::CRATE_ID;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_links_core() {
        assert_eq!(super::CRATE_ID, "sentinel-llm");
        assert_eq!(super::UPSTREAM, "sentinel-core");
    }
}
```

`crates/sentinel-mcp/src/main.rs` prints nothing (Rule S5: no `println!`):

```rust
//! `sentinel-mcp` stdio server binary. Skeleton: `SPEC-0014` implements the server.
#![forbid(unsafe_code)]

fn main() -> Result<(), std::convert::Infallible> {
    Ok(())
}
```

`crates/sentinel-mcp/tests/bin_smoke.rs` runs `env!("CARGO_BIN_EXE_sentinel-mcp")` with `std::process::Command::output()` and asserts exit status success, empty stdout and empty stderr.

### 4.3 `tools/check_deps.py` — Rule S1 Rows

Python 3 stdlib only. The module docstring table is updated to the 9 rows below.

```python
WORKSPACE_CRATES = frozenset({
    "sentinel-core", "sentinel-cmd-macro", "sentinel-storage", "sentinel-providers",
    "sentinel-squant", "sentinel-llm", "sentinel-extract", "sentinel-mcp", "sentinel-desktop",
})
HTTP_CLIENTS = frozenset({"reqwest", "hyper", "ureq"})
HTTP_SERVERS = frozenset({"axum", "actix-web", "warp", "tiny_http", "poem", "salvo"})
WS_CLIENTS = frozenset({"tokio-tungstenite", "tungstenite"})
DB_DRIVERS = frozenset({"duckdb", "rusqlite"})
UI_CRATES = frozenset({"tauri", "tauri-build", "tauri-specta", "wry", "tao"})

RULES: dict[str, Rule] = {
    "sentinel-core": Rule(frozenset({"sentinel-cmd-macro"}), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-cmd-macro": Rule(frozenset(), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-storage": Rule(frozenset({"sentinel-core"}), UI_CRATES | HTTP_CLIENTS),
    "sentinel-providers": Rule(frozenset({"sentinel-core"}), UI_CRATES),
    "sentinel-squant": Rule(frozenset({"sentinel-core"}), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-llm": Rule(frozenset({"sentinel-core", "sentinel-providers"}), UI_CRATES | DB_DRIVERS),
    "sentinel-extract": Rule(
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm", "sentinel-squant"}),
        UI_CRATES,
    ),
    "sentinel-mcp": Rule(frozenset({"sentinel-core", "sentinel-storage"}), UI_CRATES | HTTP_CLIENTS | HTTP_SERVERS),
    "sentinel-desktop": Rule(
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-squant"}),
        HTTP_CLIENTS | WS_CLIENTS,
    ),
}
```

- **Internal edges are closed-world:** `forbidden_internal(crate) = WORKSPACE_CRATES − allowed − {crate}` (unchanged), so the desktop forbids `sentinel-providers`, `sentinel-llm`, `sentinel-extract` and `sentinel-mcp` directly and transitively. `UI_CRATES` stay **allowed** for the desktop, so SPEC-0006's `tauri-specta`, `specta` and `specta-typescript` pass.
- **`WS_CLIENTS` on the desktop** makes SPEC-0006 §7 ("zero `tokio-tungstenite`") verifiable by the gate. The pre-flight audit found no tungstenite crate in the desktop graph (`cargo tree -p sentinel-desktop -i …`); the real-workspace run is the arbiter, and a failure there is reported, never worked around by weakening the row.
- **Closed-map self-test helper:** `_fake_metadata(graph, extra_members=())` accepts extra names to mark as workspace members even when they have no `RULES` entry, so case 29 can prove that a leftover `sentinel-bquant` member fails `check_direct` with "not a recognised workspace member (closed map)".
- **`TRANSITIVE_OK` tightened (SPEC-0002 review debt):** the node-level exemption is replaced by an **edge-level** rule. In the transitive pass, an edge `X → sentinel-cmd-macro` is legal only when `X` is `sentinel-core`; every other edge into the macro crate is reported as `[transitive] <member> reaches sentinel-cmd-macro via <path> (only sentinel-core may)`. The check inspects edges, not first-visit parents, so a second path is never masked.
- The real-workspace run prints `CHECK_DEPS_OK 9 workspace members satisfy Rule S1 (direct + transitive)`. A member that is missing from `RULES` (e.g. a leftover `sentinel-bquant`) still fails as "not a recognised workspace member (closed map)".

**Self-test (`--self-test`) — exactly these 30 cases**, printing `CHECK_DEPS_SELF_TEST_OK 30 cases`. The `clean` graph is: core→[cmd-macro]; cmd-macro→[]; storage→[core]; providers→[core, reqwest]; squant→[core]; llm→[core, providers]; extract→[core, storage, providers, llm, squant]; mcp→[core, storage]; desktop→[core, storage, squant, tauri, tauri-specta, specta, specta-typescript]; reqwest→[hyper]; hyper, tauri, tauri-specta, specta, specta-typescript→[].

| # | Case | Expect violation |
|---|---|---|
| 1 | clean graph passes | no |
| 2 | core → storage inversion | yes |
| 3 | core → tauri | yes |
| 4 | core → macro allowed but core → storage still fails | yes |
| 5 | macro → core inversion | yes |
| 6 | macro → reqwest | yes |
| 7 | storage → macro (direct) | yes |
| 8 | desktop → providers | yes |
| 9 | desktop → reqwest | yes |
| 10 | desktop reaches providers transitively (storage → providers) | yes |
| 11 | squant reaches hyper transitively (squant → shim → hyper) | yes |
| 12 | providers → storage | yes |
| 13 | mcp → providers | yes |
| 14 | mcp → llm | yes |
| 15 | mcp → reqwest | yes |
| 16 | mcp reaches hyper transitively (mcp → shim → hyper) | yes |
| 17 | mcp → axum | yes |
| 18 | desktop → sentinel-mcp | yes |
| 19 | desktop → sentinel-llm | yes |
| 20 | squant → duckdb | yes |
| 21 | desktop → sentinel-extract | yes |
| 22 | desktop reaches sentinel-llm transitively (squant → llm) | yes |
| 23 | desktop → tokio-tungstenite | yes |
| 24 | llm → storage | yes |
| 25 | llm → rusqlite | yes |
| 26 | extract → tauri | yes |
| 27 | squant → storage | yes |
| 28 | storage reaches cmd-macro through a non-core shim (storage → shim → cmd-macro) | yes |
| 29 | legacy `sentinel-bquant` marked as a workspace member via `extra_members` (closed map) | yes |
| 30 | desktop with tauri-specta + specta + specta-typescript only (explicit allow) | no |

### 4.4 Core Contracts (`crates/sentinel-core`)

All items below are binding names consumed by SPEC-0006 and SPEC-0007 (whose §4.0 is reproduced exactly). Every new type derives at least `Debug, Clone, PartialEq`; identifier types also derive `Eq, Hash, PartialOrd, Ord`; fieldless enums derive `Copy, Eq, Hash`. No new type implements `serde::Serialize`/`Deserialize` (DataHub payloads travel as Arrow, Rule S3). No `.unwrap()`, `.expect()`, `panic!`, `println!` or `dbg!` in non-test code.

#### 4.4.1 Freshness (`src/freshness.rs`)

`FreshnessBadge::from_age`, `LIVE_MAX` (60 s, exclusive) and `DELAYED_SHORT_MAX` (20 min, inclusive) are unchanged.

```rust
impl FreshnessBadge {
    /// Stream-silence threshold shared by the SPEC-0006 watchdog and the SPEC-0007 supervisor.
    pub const STREAM_SILENCE_STALE_AFTER: Duration = Duration::from_secs(30);
    /// Live(0) < DelayedShort(1) < DelayedEod(2) < Stale(3).
    #[must_use] pub const fn severity(self) -> u8;
    /// The more severe of the two badges (ties keep `self`).
    #[must_use] pub const fn worst(self, other: Self) -> Self;
}

/// Per-topic freshness policy (Rule D5). Age semantics and stream-silence semantics are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FreshnessPolicy {
    pub live_max: Duration,                     // Live iff data_age < live_max
    pub delayed_short_max: Duration,            // DelayedShort iff live_max <= data_age <= delayed_short_max
    pub silence_stale_after: Option<Duration>,  // Stale iff silence > this (None = no silence rule)
    pub is_eod: bool,                           // always DelayedEod unless the silence rule fires
}

impl FreshnessPolicy {
    /// 60 s / 20 min / Some(30 s) / false.
    pub const STREAMING: Self;
    /// 60 s / 20 min / None / false.
    pub const POLLED: Self;
    /// 60 s / 20 min / None / true.
    pub const END_OF_DAY: Self;

    /// 1. `silence_stale_after = Some(l)` and `silence = Some(s)` with `s > l` → `Stale`.
    /// 2. Otherwise: `is_eod` → `DelayedEod`; `data_age < live_max` → `Live`;
    ///    `data_age <= delayed_short_max` → `DelayedShort`; else `Stale`.
    #[must_use]
    pub fn classify(&self, data_age: Duration, silence: Option<Duration>) -> FreshnessBadge;

    /// `live_max > 0`, `live_max <= delayed_short_max`, and `silence_stale_after != Some(0)`;
    /// otherwise `CoreError::InvalidTopicPolicy`.
    pub fn validate(&self) -> Result<(), CoreError>;
}
```

The three constants are written in terms of `FreshnessBadge::LIVE_MAX`, `DELAYED_SHORT_MAX` and `STREAM_SILENCE_STALE_AFTER`. Core only classifies the two durations. Their meaning in the DataHub is fixed by SPEC-0006 §4.2.4: `data_age` is the delivery delay of the last data payload (`received_at_ns − timestamp_ns`, floored at 0), and `silence` is the time since the last receipt of any envelope of the topic, `Status` included. **Invariant (tested):** for each of the three constants, whenever the silence rule does not fire, `classify(age, silence) == FreshnessBadge::from_age(age, is_eod)` at the ages `{0, 59, 60, 1200, 1201, 2_592_000}` s.

#### 4.4.2 Venue-Native Instrument Keys and Topics (`src/datahub.rs`)

```rust
/// Venue-native symbol: 1..=128 bytes of [A-Za-z0-9._:@/-], case preserved, no whitespace.
pub struct VenueSymbol(String);
impl VenueSymbol {
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError>;   // CoreError::InvalidIdentifier { kind: "VenueSymbol", .. }
    #[must_use] pub fn as_str(&self) -> &str;
}
impl fmt::Display for VenueSymbol { /* the symbol verbatim */ }

/// Canonical key for asset classes with no FIGI coverage (PERP, PM). This is the sanctioned
/// Rule D1 canonical identity for those classes; raw vendor tickers of FIGI-covered classes
/// are still rejected by the `market:*` topics.
pub struct VenueInstrumentKey { pub venue: ProviderId, pub symbol: VenueSymbol }
impl VenueInstrumentKey { #[must_use] pub const fn new(venue: ProviderId, symbol: VenueSymbol) -> Self; }
impl fmt::Display for VenueInstrumentKey { /* "<venue>:<symbol>" */ }
impl FromStr for VenueInstrumentKey { type Err = CoreError; /* split at the FIRST ':'; the symbol may contain ':' (Hyperliquid "dex:" names) */ }

pub enum InstrumentKey { Figi(Figi), Venue(VenueInstrumentKey) }
impl fmt::Display for InstrumentKey { /* Figi → the 12-char FIGI; Venue → "<venue>:<symbol>" */ }
impl FromStr for InstrumentKey { type Err = CoreError; /* contains ':' → Venue, else Figi::parse */ }
impl From<Figi> for InstrumentKey;
impl From<VenueInstrumentKey> for InstrumentKey;
```

`DataHubTopic` (11 forms; the 6 unchanged variants keep their exact strings):

| Variant | String form | Key |
|---|---|---|
| `MarketQuote(Figi)`, `MarketBook(Figi)`, `MarketTrade(Figi)` | `market:{quote,book,trade}:<FIGI>` | FIGI only (unchanged) |
| `MacroPit(SeriesId)` | `macro:pit:<SERIES>` | unchanged |
| `NewsStream(NewsChannel)` | `news:stream:<CHANNEL>` | unchanged |
| `ProviderHealth(ProviderId)` | `provider:health:<PROVIDER_ID>` | unchanged |
| `PredictionBook(VenueInstrumentKey)` | `prediction:book:<venue>:<symbol>` | **changed** (was `MarketId`) |
| `PredictionTrade(VenueInstrumentKey)` | `prediction:trade:<venue>:<symbol>` | new |
| `PerpBook(VenueInstrumentKey)` | `perp:book:<venue>:<symbol>` | new |
| `PerpTrade(VenueInstrumentKey)` | `perp:trade:<venue>:<symbol>` | new (liquidations included) |
| `PerpStats(VenueInstrumentKey)` | `perp:stats:<venue>:<symbol>` | new (mark/index/OI/funding) |

```rust
impl DataHubTopic {
    /// Perp* → Some(AssetClass::Perp); Prediction* → Some(AssetClass::Pm); every other topic → None.
    #[must_use] pub const fn asset_class(&self) -> Option<AssetClass>;
}
```

The existing core test string `prediction:book:KXFED-25DEC` becomes `prediction:book:kalshi:KXFED-25DEC`. `MarketId` stays a validated, re-exported type that no topic uses (R3).

#### 4.4.3 Payloads, Envelope Validation and the Object-Safe Sink (`src/datahub.rs`)

```rust
pub struct BookLevel { pub price: f64, pub size: f64 }                      // also Copy
pub struct OrderBookSnapshot {
    pub instrument: InstrumentKey,
    pub timestamp_ns: i64,          // venue event time, UTC ns
    pub sequence: u64,              // venue sequence (0 when the venue has none)
    pub bids: Vec<BookLevel>,       // best first (strictly descending price)
    pub asks: Vec<BookLevel>,       // best first (strictly ascending price)
}
// CHANGED: `figi: Figi` -> `instrument: InstrumentKey`; other fields unchanged (size == 0.0 removes).
pub struct OrderBookDelta { pub instrument: InstrumentKey, pub timestamp_ns: i64, pub sequence: u64,
                            pub side: BookSide, pub price: f64, pub size: f64 }
impl BookSide { #[must_use] pub const fn code(self) -> u8 }                // Bid 0, Ask 1
pub enum TradeSide { Buy, Sell, Unknown }                                   // aggressor side
impl TradeSide { #[must_use] pub const fn code(self) -> u8 }               // Buy 0, Sell 1, Unknown 2
pub struct TradeTick {
    pub instrument: InstrumentKey, pub timestamp_ns: i64,
    pub price: f64,                 // per base unit (perps) / probability 0..=1 (PM) / per share (EQ)
    pub size: f64,                  // base-asset units (perps) / contracts (PM) / shares (EQ)
    pub aggressor: TradeSide, pub is_liquidation: bool, pub trade_id: Option<String>,
}
pub struct FundingRate { pub raw_rate: f64, pub interval_secs: u32, pub rate_8h: f64, pub apr: f64,
                         pub next_funding_ns: Option<i64> }                 // also Copy
impl FundingRate {
    /// rate_8h = raw * 28_800 / interval_secs ; apr = raw * 31_536_000 / interval_secs (simple, 365 d).
    /// `CoreError::InvalidPayload` on interval_secs == 0 or a non-finite raw_rate.
    pub fn normalize(raw_rate: f64, interval_secs: u32, next_funding_ns: Option<i64>) -> Result<Self, CoreError>;
}
pub struct PerpStatsUpdate { pub instrument: VenueInstrumentKey, pub timestamp_ns: i64,
    pub mark_price: Option<f64>, pub index_price: Option<f64>,
    pub open_interest_base: Option<f64>, pub funding: Option<FundingRate> }
pub enum StreamState { Live, Stale, Resyncing, Closed }
impl StreamState { #[must_use] pub const fn code(self) -> u8 }             // Live 0, Stale 1, Resyncing 2, Closed 3
/// Status-only update. Its badge travels in `envelope.freshness`. A `Status` envelope counts as a
/// receipt for the DataHub silence clock but never changes the data age (SPEC-0006 §4.2.4); producers
/// send `Status(Live)` keepalives on quiet topics (SPEC-0007 §4.1).
pub struct StreamStatusUpdate { pub instrument: InstrumentKey, pub state: StreamState, pub silent_for_ms: u64 }

#[non_exhaustive]                   // consumers outside core keep a wildcard arm
pub enum MarketTickPayload {
    Quote(QuoteSnapshot),           // unchanged (FIGI-keyed)
    BookDelta(OrderBookDelta),
    BookSnapshot(OrderBookSnapshot),
    Trade(TradeTick),
    PerpStats(PerpStatsUpdate),
    Status(StreamStatusUpdate),
}
```

`MarketTickEnvelope` keeps its fields. Doc comments become binding: `sequence` is stamped **by the producer** per `(source_provider, topic)`, strictly increasing, never reset by a reconnect or resync; `received_at_ns` is the local capture instant (first capture, the stream analogue of `known_at`); venue event time lives in the payload's `timestamp_ns`.

```rust
impl MarketTickEnvelope {
    /// Topic family ↔ payload kind and topic key ↔ payload instrument (table below);
    /// mismatch → `CoreError::InvalidTopic(<topic Display>)`. Value checks → `CoreError::InvalidPayload`.
    pub fn validate(&self) -> Result<(), CoreError>;
}
```

| Topic | Accepted payloads (instrument must equal the topic key) |
|---|---|
| `MarketQuote(f)` | `Quote` (`figi == f`), `Status` (`Figi(f)`) |
| `MarketBook(f)` | `BookDelta`, `BookSnapshot`, `Status` — all `Figi(f)` |
| `MarketTrade(f)` | `Trade`, `Status` — `Figi(f)` |
| `PredictionBook(k)`, `PerpBook(k)` | `BookDelta`, `BookSnapshot`, `Status` — all `Venue(k)` |
| `PredictionTrade(k)`, `PerpTrade(k)` | `Trade`, `Status` — `Venue(k)` |
| `PerpStats(k)` | `PerpStats` (`instrument == k`), `Status` (`Venue(k)`) |
| `MacroPit`, `NewsStream`, `ProviderHealth` | none (no `MarketTickPayload` is valid on them) |

Value checks (`InvalidPayload`; the reason names the field, never a value): every `f64` and every `Some(f64)` is finite; book and trade sizes are `>= 0.0`; snapshot level sizes are `> 0.0`; snapshot bids are strictly descending and asks strictly ascending by price; on `Prediction*` topics every book/trade price is within `0.0..=1.0`. Sequence monotonicity is stateful and stays with the broker (SPEC-0006).

```rust
/// Object-safe, non-async producer port (`Arc<dyn DataHubSink>` is legal in a composition root).
/// Implementations MUST NOT block or await, MUST call `envelope.validate()`, and return
/// `CoreError::Provider` when the hub is closed or the topic ring rejects the envelope.
pub trait DataHubSink: Send + Sync {
    fn try_publish(&self, envelope: MarketTickEnvelope) -> Result<(), CoreError>;
}

/// Adapts a `dyn DataHubSink` to the generic `DataHubPublisher` (returns `std::future::Ready`),
/// so producers generic over `P: DataHubPublisher` (SPEC-0007) can run against a sink (gap G1).
#[derive(Clone)]
pub struct SinkPublisher(pub Arc<dyn DataHubSink>);
impl DataHubPublisher for SinkPublisher { /* std::future::ready(self.0.try_publish(envelope)) */ }
```

A compile-time item (`const _: Option<&dyn DataHubSink> = None;`) proves object safety. `DataHubPublisher` and `DataHubSubscriber` are unchanged.

#### 4.4.4 Topic Policy (`src/datahub.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopicPolicy {
    pub coalesce_window_ms: u16,
    pub ring_capacity: usize,
    /// On overflow drop the oldest entry. `false` on book topics means overflow forces a
    /// resync (SPEC-0006), never a silent coalesce.
    pub drop_oldest: bool,
    pub freshness: FreshnessPolicy,                 // NEW
}
impl TopicPolicy {
    /// ring_capacity > 0 and `freshness.validate()`.
    pub fn validate(&self) -> Result<(), CoreError>;
    /// The single default table shared by SPEC-0006, SPEC-0007 and SPEC-0014.
    #[must_use] pub fn for_topic(topic: &DataHubTopic) -> Self;
}
impl Default for TopicPolicy { /* == for_topic(MarketQuote): 16, 1024, true, STREAMING */ }
```

| Topic | `freshness` | `coalesce_window_ms` | `ring_capacity` | `drop_oldest` |
|---|---|---|---|---|
| `MarketQuote`, `MarketTrade` | `STREAMING` | 16 | 1024 | true |
| `MarketBook`, `PredictionBook`, `PerpBook` | `STREAMING` | 16 | 4096 | **false** |
| `PredictionTrade`, `PerpTrade` | `STREAMING` | 16 | 1024 | true |
| `PerpStats` | `STREAMING` | 16 | 256 | true |
| `MacroPit` | `END_OF_DAY` | 0 | 64 | true |
| `NewsStream` | `POLLED` | 0 | 256 | true |
| `ProviderHealth` | `POLLED` | 0 | 16 | true |

The SPEC-0002 test literal in `topic_policy_defaults_and_validation` gains `freshness: FreshnessPolicy::POLLED`.

#### 4.4.5 DataHub Frame Schemas and `AnalyticalBatch` Builders (`src/datahub.rs`)

Every time column is `Int64` UTC ns; `instrument_key` is `Utf8` holding `InstrumentKey` `Display`; columns are non-nullable unless marked `?`. `ohlcv_arrow_schema()`, `macro_pit_arrow_schema()` and `quote_snapshot_arrow_schema()` are unchanged.

| Function | Columns |
|---|---|
| `orderbook_delta_arrow_schema()` *(changed: `figi` → `instrument_key`)* | `instrument_key`, `timestamp_ns`, `sequence: UInt64`, `side: UInt8` (0 bid, 1 ask), `price: Float64`, `size: Float64` |
| `orderbook_snapshot_arrow_schema()` | `instrument_key`, `timestamp_ns`, `sequence: UInt64`, `side: UInt8`, `level: UInt16` (0 = best), `price: Float64`, `size: Float64` |
| `trade_tick_arrow_schema()` | `instrument_key`, `timestamp_ns`, `price: Float64`, `size: Float64`, `aggressor: UInt8` (0 buy, 1 sell, 2 unknown), `is_liquidation: Boolean`, `trade_id: Utf8?` |
| `perp_stats_arrow_schema()` | `instrument_key`, `timestamp_ns`, `mark_price: Float64?`, `index_price: Float64?`, `open_interest_base: Float64?`, `funding_raw_rate: Float64?`, `funding_interval_secs: UInt32?`, `funding_rate_8h: Float64?`, `funding_apr: Float64?`, `next_funding_ns: Int64?` |
| `stream_status_arrow_schema()` | `instrument_key`, `state: UInt8` (0 live, 1 stale, 2 resyncing, 3 closed), `silent_for_ms: UInt64` |

```rust
impl AnalyticalBatch {
    pub fn from_quotes(quotes: &[QuoteSnapshot]) -> Result<Self, CoreError>;
    pub fn from_book_deltas(deltas: &[OrderBookDelta]) -> Result<Self, CoreError>;
    /// Bids then asks, `level` 0 = best; > 65_535 levels per side → `CoreError::InvalidPayload`.
    pub fn from_book_snapshot(snapshot: &OrderBookSnapshot) -> Result<Self, CoreError>;
    pub fn from_trades(trades: &[TradeTick]) -> Result<Self, CoreError>;
    pub fn from_perp_stats(updates: &[PerpStatsUpdate]) -> Result<Self, CoreError>;
    pub fn from_stream_status(updates: &[StreamStatusUpdate]) -> Result<Self, CoreError>;
    /// Inverse of `from_ohlcv`: the batch's field names and types must equal `ohlcv_arrow_schema()`
    /// and no column may contain nulls, else `CoreError::Arrow`. Bit-exact round trip.
    pub fn to_ohlcv_bars(&self) -> Result<Vec<RawOhlcvBar>, CoreError>;
}
```

Builders pre-size every column, reuse one cached `SchemaRef` per schema (as `from_ohlcv` does), and format each `instrument_key` once per run of equal consecutive keys (no per-row `Display` for single-instrument batches). Each builder's output schema equals its schema function exactly. `AnalyticalBatch` stays non-serializable (compile-time guard unchanged).

#### 4.4.6 Recorder Partitioning and Frozen Segment Schemas (`src/datahub.rs`)

```rust
pub enum StreamDataset { BookSnapshots, BookDeltas, Trades, PerpStats }
impl StreamDataset {
    pub const ALL: [Self; 4];
    /// "stream_book_snapshots" | "stream_book_deltas" | "stream_trades" | "stream_perp_stats"
    #[must_use] pub const fn dir_name(self) -> &'static str;
    /// The matching `stream_*_arrow_schema()`.
    #[must_use] pub fn arrow_schema(self) -> Schema;
}
/// <parquet_root>/<dataset>/asset_class=<CODE>/venue=<provider_id>/date=<YYYY-MM-DD>  (UTC date,
/// rendered by `jiff::civil::Date`'s ISO 8601 `Display`). Exactly 4 components below the root;
/// `ProviderId` admits only [a-z0-9_-], so no component can be `..` or contain a separator.
#[must_use]
pub fn stream_partition_path(parquet_root: &Path, dataset: StreamDataset, asset_class: AssetClass,
                             venue: &ProviderId, utc_date: jiff::civil::Date) -> PathBuf;
```

`parquet_partition_path` (`asset_class=/region=/year=`) is unchanged; storage keeps using it and the recorder never does. Frozen segment schemas (exactly SPEC-0007 §4.0.4):

| Function | Columns |
|---|---|
| `stream_book_snapshot_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id: UInt64`, `sequence: UInt64`, `side: UInt8`, `level: UInt16`, `price: Float64`, `size: Float64` |
| `stream_book_delta_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id: UInt64` (base snapshot), `sequence: UInt64`, `side: UInt8`, `price: Float64`, `size: Float64` (0 removes) |
| `stream_trade_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `price: Float64`, `size: Float64`, `aggressor: UInt8`, `is_liquidation: Boolean`, `trade_id: Utf8?` |
| `stream_perp_stats_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `mark_price: Float64?`, `index_price: Float64?`, `open_interest_base: Float64?`, `funding_raw_rate: Float64?`, `funding_interval_secs: UInt32?`, `funding_rate_8h: Float64?`, `funding_apr: Float64?`, `next_funding_ns: Int64?` |

**Invariant (tested):** removing `received_at_ns` (and `snapshot_id` for the book schemas) from a `stream_*` schema yields exactly the matching §4.4.5 DataHub schema.

#### 4.4.7 Error (`src/error.rs`)

One new variant; no existing variant changes (no exhaustive `CoreError` match exists outside core):

```rust
/// A DataHub payload violated a value invariant (non-finite number, ordering, PM range, ...).
#[error("invalid datahub payload: {0}")]
InvalidPayload(String),
```

#### 4.4.8 `ParsedCommand::invoked_code` (`src/commands.rs`, TS parity)

`ParsedCommand::Security` and `ParsedCommand::Global` gain `invoked_code: String`: the command token exactly as typed, ASCII upper-cased, alias preserved (identical to the TS parser's `invokedCode`). Example: `AAPL OWN` → `command.code == "HDS"`, `invoked_code == "OWN"`. This lets SPEC-0006 `parse_and_resolve_command` return both `commandCode` and `invokedCode`. `Dot` and `Copilot` are unchanged.

#### 4.4.9 Command Status Table (`src/command_status.rs`, new)

```rust
//! Single Architect-owned command-status table. Implementers never edit it; after a widget or
//! backend Spec merges, the Architect promotes its commands here in one commit.
use crate::commands::CommandStatus;

/// Commands whose status differs from `Planned`, sorted by code, each code at most once.
/// Empty at SPEC-0011 and after Wave 3 (SPEC-0006/0007 promote nothing).
pub const PROMOTIONS: &[(&str, CommandStatus)] = &[];

/// Status of a canonical code (`Planned` when absent). Const, allocation-free.
#[must_use]
pub const fn status_of(code: &str) -> CommandStatus;
```

- `commands.rs` `entry()` takes its status from `crate::command_status::status_of(code)` instead of hard-coding `Planned`, so `CANONICAL_COMMANDS` reads the table.
- The `#[sentinel_cmd(status = "...")]` attribute literals in `registry.rs` stay, because the progress dashboard scans them and this Spec cannot touch the dashboard (R9). The existing test `registry_has_82_unique_codes_matching_the_catalog` turns any drift into a test failure.
- **Promotion procedure (documented in the `registry.rs` module doc):** one Architect commit that changes exactly two coupled lines, the `PROMOTIONS` row and the matching attribute literal. Once the dashboard reads `command_status.rs`, a later Architect amendment may drop the attribute's `status` and make it truly one line.
- Tests: every `PROMOTIONS` code is canonical, unique and sorted, and none is `Planned`; for all 82 codes, `REGISTERED[i].status == status_of(code).as_str()`. The SPEC-0001 test `every_command_starts_planned` becomes `every_command_status_comes_from_the_table`.

#### 4.4.10 Corporate-Action Cutoff Fix (`src/corporate_actions.rs`, SPEC-0002 review debt)

`build_schedule` computes `as_of_day` with flooring semantics: `secs = as_of_date.as_second() - i64::from(as_of_date.subsec_nanosecond() < 0)`, then `secs.div_euclid(86_400)`. `Timestamp::as_second()` truncates toward zero, so the old code mapped the last second before 1970-01-01 to day 0. Regression test: with `as_of = 1969-12-31T23:59:59.5Z`, an ex-date `1970-01-01` split is **not** applied; with `as_of = 1970-01-01T00:00:00Z` it is.

#### 4.4.11 Crate-Root Re-Exports (`src/lib.rs`)

`pub mod command_status;` is added. The `datahub` and `freshness` re-exports become exactly:

```rust
pub use datahub::{
    macro_pit_arrow_schema, ohlcv_arrow_schema, orderbook_delta_arrow_schema,
    orderbook_snapshot_arrow_schema, parquet_partition_path, perp_stats_arrow_schema,
    quote_snapshot_arrow_schema, stream_book_delta_arrow_schema, stream_book_snapshot_arrow_schema,
    stream_partition_path, stream_perp_stats_arrow_schema, stream_status_arrow_schema,
    stream_trade_arrow_schema, trade_tick_arrow_schema, AnalyticalBatch, AssetClass, BookLevel,
    BookSide, DataHubPublisher, DataHubSink, DataHubSubscriber, DataHubTopic, FundingRate,
    InstrumentKey, MarketId, MarketTickEnvelope, MarketTickPayload, NewsChannel, OrderBookDelta,
    OrderBookSnapshot, PerpStatsUpdate, QuoteSnapshot, SinkPublisher, StreamDataset, StreamState,
    StreamStatusUpdate, SubscriptionId, TopicPolicy, TradeSide, TradeTick, VenueInstrumentKey,
    VenueSymbol, ARROW_ONLY_ROW_THRESHOLD,
};
pub use freshness::{FreshnessBadge, FreshnessPolicy};
```

### 4.5 Desktop Identity-Resolution Hook (D1; no undo entry) and SPEC-0005 Follow-Ups

**`registry/contracts.ts` (additive only; existing shapes untouched):**

```ts
export interface IdentityQuery { readonly symbol: string; readonly exchange?: string; readonly assetClass?: string; }
export interface CanonicalIdentity {
  readonly figi: string;
  readonly symbolDisplay: string;
  readonly exchange?: string;
  readonly assetClass?: string;
  readonly resolution: 'canonical_input' | 'deterministic_verified';
}
export type ResolveIdentityFn = (query: IdentityQuery) => Promise<CanonicalIdentity | undefined>;
```

These names do not clash with `command-bar/dispatcher.ts` `ResolvedIdentity` (the synchronous mock-path resolver, unchanged).

**`registry/bootstrap.ts`:**

```ts
export function pickIdentityResolver(modules: ModuleMap): ResolveIdentityFn | undefined;
export interface Registry { /* existing fields */ resolveIdentity?: ResolveIdentityFn; }
```

- `pickIdentityResolver` reads the optional `resolveIdentity` export of `../ipc/index.ts`. An absent export is **silent**. A present non-function export logs one `log.warn("ipc module resolveIdentity export is not a function; identity resolution disabled", { module })` and is ignored.
- `buildRegistry` calls it **only** when a real DataHub was picked (`usingMockDataHub === false`) and sets the property only when defined (`exactOptionalPropertyTypes`). The existing `"registry bootstrapped"` log call and its fields are unchanged, so existing registry tests pass unchanged.
- **Widget-pack discovery (Architect A1, UI 2.0 — 2026-12-07).** Change the widget glob from `import.meta.glob("../widgets/index.ts", { eager: true })` to `import.meta.glob(["../widgets/index.ts", "../widgets/*/index.ts"], { eager: true })`. Parallel widget Specs (`SPEC-0008` `widgets/core/`, `SPEC-0021` `widgets/monitors/`, `SPEC-0022` `widgets/analytics/`, `SPEC-0023` `widgets/rms/`, `SPEC-0024` `widgets/port/`) then each own their own `index.ts` and never edit a shared file. `pickWidgetRegistrations` concatenates the `WIDGET_REGISTRATIONS` arrays of every matched module in ascending path order (deterministic). A code claimed by two registrations keeps the first one and logs one `log.warn("duplicate widget code ignored", { code, module })`. A module without a valid `WIDGET_REGISTRATIONS` array keeps the existing warning behaviour. No packs exist today, so the observable boot behaviour is unchanged.

**`shell/Shell.ts` — `executeInput` live path:**
- The signature stays synchronous: `executeInput(line: string): string | undefined`. The mock path (`mockIdentityResolver`) is unchanged.
- On the live path (`usingMockDataHub === false`), the panel opens **unresolved** through `layout.openPanel(...)`, which pushes the only undo entry. If the parsed line is a security command and `registry.resolveIdentity` is defined, the Shell starts a detached resolution with `{ symbol, exchange?, assetClass? }` from the parsed line. When it settles, the Shell calls `layout.applyResolvedIdentity(panelId, symbol, identity)`.
- A rejected promise or an `undefined` result changes nothing. Rejections are logged as `log.warn("identity resolution failed", { panel })`; the symbol and the command text are never logged (S5).
- A test seam `whenIdentityResolved(): Promise<void>` resolves once every in-flight resolution has settled.

**`shell/layout.ts`:**

```ts
export interface PanelIdentity { readonly symbol: string; readonly figi: string; readonly exchange?: string; readonly assetClass?: string; }
/** Applies a live resolution WITHOUT pushUndo(). No-op (false) if the panel is gone or its symbol changed. */
applyResolvedIdentity(panelId: string, expectedSymbol: string, identity: CanonicalIdentity): boolean;
```

- `applyResolvedIdentity` sets `symbol = identity.symbolDisplay`, `figi`, and `exchange`/`assetClass` from the identity, falling back to the panel's typed values when the identity omits them. For a non-`None` group it records the full identity in `groupSymbols` and propagates it to every member. It then calls `notify()`. It **never** calls `pushUndo()`.
- **`layout.ts:515` fix (SPEC-0005 reviewer):** the private `applyIdentity(panel, identity: PanelIdentity)` takes the full identity. It sets `symbol`, `figi`, `exchange` and `assetClass` exactly from it (deleting an absent optional field), so a navigated symbol no longer keeps the exchange and asset class of the originally typed line. Freshness resets to pending iff `symbol` or `figi` changed (D5, unchanged rule). `groupSymbols` stores `PanelIdentity`, and `propagate`, `setGroup`, `setSymbol` and `openPanel` pass full identities. `setSymbol(id, figi, symbol)` keeps its public signature (a navigation carries no exchange or asset class).

**`shell/PanelView.ts:152` fix (SPEC-0005 reviewer):** `unmountCurrent()` keeps the generation bump before `unmount()`, wraps `old?.unmount()` in `try/catch`, and on a throw logs `log.warn("widget unmount threw; remount continues", { panel, commandCode })` through `getLogger`. The error message is not logged. The remount then proceeds.

**New test file `src/__tests__/identity-hook.test.ts`** covers every bullet above (§7). No other existing test file changes, except the one-token parity edit (§4.1).

### 4.6 Audit Request Reconciliation (traceability)

| Requested by | Request | Delivered here |
|---|---|---|
| SPEC-0006 audit | `FreshnessPolicy { live_max, delayed_short_max, silence_stale_after, is_eod }` + `STREAMING`/`POLLED`/`END_OF_DAY` + `classify` | As requested (§4.4.1), plus `validate()` |
| SPEC-0006 audit | `FreshnessBadge::severity` / `worst` | As requested (§4.4.1) |
| SPEC-0006 audit | `TopicPolicy.freshness` + `TopicPolicy::for_topic` default table | As requested, extended to the 4 new PERP/PM topics (§4.4.4) |
| SPEC-0006 audit | `Trade(TradePrint)`, `PredictionBook(PredictionBookDelta)`, status-only `Status` | `Trade(TradeTick)`, `BookSnapshot`/`BookDelta` keyed by `InstrumentKey::Venue`, `Status(StreamStatusUpdate)` (R1) |
| SPEC-0006 audit | `trade_print_arrow_schema()`, `prediction_book_arrow_schema()` | `trade_tick_arrow_schema()`, `orderbook_snapshot_arrow_schema()` + renamed `orderbook_delta_arrow_schema()` (R2) |
| SPEC-0006 audit | `MarketTickPayload` `#[non_exhaustive]` | As requested |
| SPEC-0006 audit | `AnalyticalBatch::to_ohlcv_bars`, `from_quotes`, `from_book_deltas` (+ trade/prediction builders) | As requested, plus `from_book_snapshot`, `from_trades`, `from_perp_stats`, `from_stream_status` (§4.4.5) |
| SPEC-0006 audit | object-safe `DataHubSink` | As requested, plus the `SinkPublisher` adapter (§4.4.3) |
| SPEC-0006 audit | crate-root re-exports (`SubscriptionId`, `MarketId`, `NewsChannel`, `BookSide`, `ARROW_ONLY_ROW_THRESHOLD`, new types) | §4.4.11 |
| SPEC-0006 audit (optional) | `invoked_code` on `ParsedCommand::{Security, Global}` | Delivered (§4.4.8) |
| SPEC-0006 audit | identity hook shapes, bootstrap discovery, no-undo apply, `layout.ts:515`, `PanelView.ts:152` | §4.5 |
| SPEC-0006 audit | `check_deps.py` allows `tauri-specta`/`specta` for the desktop, forbids providers/llm/extract/mcp/HTTP | §4.3 (UI crates allowed; `WS_CLIENTS` added) |
| SPEC-0007 audit | `VenueSymbol`, `VenueInstrumentKey`, `InstrumentKey` | As requested (§4.4.2) |
| SPEC-0007 audit | `PredictionBook(VenueInstrumentKey)` + `PredictionTrade`/`PerpBook`/`PerpTrade`/`PerpStats` + `asset_class()` | As requested; `MarketId` kept unused (R3) |
| SPEC-0007 audit | `BookLevel`, `OrderBookSnapshot`, `OrderBookDelta.instrument`, `TradeSide`, `TradeTick`, `FundingRate::normalize`, `PerpStatsUpdate`, `StreamState`, `StreamStatusUpdate`, extended payload enum | As requested (§4.4.3) |
| SPEC-0007 audit | `MarketTickEnvelope::validate` + `sequence`/`received_at_ns` semantics | As requested, plus value checks (§4.4.3) |
| SPEC-0007 audit | `FreshnessBadge::STREAM_SILENCE_STALE_AFTER` | As requested (§4.4.1) |
| SPEC-0007 audit | `StreamDataset`, `stream_partition_path`, four frozen `stream_*` schemas | As requested (§4.4.6) |
| SPEC-0007 audit | `orderbook_delta_arrow_schema` `figi` column: rename or document | Renamed to `instrument_key` (R2) |
| Wave 3 inputs | `command_status.rs` promotion table | §4.4.9 |
| SPEC-0002 review | `as_second()` truncation; `TRANSITIVE_OK` exemption | §4.4.10; edge-level macro rule (§4.3) |
| Routed elsewhere | storage amendments, SA-5, G1, providers follow-ups, governance edits, spec-header routing | §3 |

### 4.7 Rule Compliance Summary

- **S1:** core still imports zero workspace crates and no UI/HTTP/DB crate; the 9-row gate proves every layer edge. **S2/S5:** no panics, prints or secret/user-text logging in new code; `sentinel-mcp` prints nothing. **S3/D4:** new payloads have Arrow schemas and no serde. **S4/D1:** `market:*` topics stay FIGI-only; PERP/PM use `VenueInstrumentKey`; no FIGI is ever synthesized on the live path. **D2:** `DataHubSink`/`SinkPublisher` keep one pub/sub flow. **D3:** the cutoff floor fix; `received_at_ns` is first capture. **D5:** per-topic `FreshnessPolicy`, `worst()` composition. **S6:** zero new external crates; `deny.toml` untouched.

---

## 5. Performance & RAM Budget

Benchmarks live in `crates/sentinel-core/benches/core_bench.rs` (Criterion 0.8, existing harness). New functions are added; the existing four are unchanged and MUST NOT regress by more than **`+10%`** against their `main` baseline (recorded in the handoff from the same machine):

| Bench (new) | Fixture | Ceiling (Criterion point estimate) |
|---|---|---|
| `analytical_batch_from_trades_100k` | 100,000 `TradeTick`, one venue key, 10% with `trade_id` | **< 5.0 ms** |
| `analytical_batch_from_book_deltas_100k` | 100,000 `OrderBookDelta`, one venue key | **< 5.0 ms** |
| `analytical_batch_to_ohlcv_bars_100k` | `from_ohlcv` of 100,000 bars, then `to_ohlcv_bars` only | **< 1.5 ms** |
| `envelope_validate_trade` | one `PerpTrade` envelope | **< 100 ns** |
| `envelope_validate_book_snapshot_2x50` | one `PerpBook` snapshot, 50 bids + 50 asks | **< 1.0 µs** |
| `instrument_key_parse_display` | `"hyperliquid:xyz:TSLA"` parse + `to_string` | **< 250 ns** |
| `freshness_policy_classify` | `STREAMING.classify` over the boundary ages | **< 20 ns** per call |

Existing gates that stay binding: `ohlcv_record_batch_100k` **< 2.0 ms**, `parse_command_input` **< 10 µs** p95 (now includes the `invoked_code` allocation), `compute_adjusted_ohlcv_100k_50ca` **< 5.0 ms** p95, `select_pit_series_50k` **< 3.0 ms** p95.

No hot-path heap growth: builders allocate only their pre-sized columns. `envelope.validate()` allocates only on the error path. Desktop changes are O(panels) per resolution (≤ 12 panels): N/A for benchmarking. `check_deps.py --self-test` must finish in **< 2 s** (synthetic graphs only, no cargo call).

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`; a worktree-local file that is never committed). Local commands run without `--locked`, because the lockfile sync is an Architect commit (R8). CI runs `--locked` after that sync.

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p sentinel-core
cargo test -p sentinel-mcp
cargo bench -p sentinel-core --no-run
cargo bench -p sentinel-core --bench core_bench
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
python3 -m unittest discover -s tools/tests
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import json,subprocess; m=json.loads(subprocess.run(['cargo','metadata','--no-deps','--format-version','1'],capture_output=True,text=True,check=True).stdout); ids=set(m['workspace_members']); names=sorted(p['name'] for p in m['packages'] if p['id'] in ids); exp=sorted(['sentinel-core','sentinel-cmd-macro','sentinel-storage','sentinel-providers','sentinel-squant','sentinel-llm','sentinel-extract','sentinel-mcp','sentinel-desktop']); assert names==exp, names; print('WORKSPACE_MEMBERS_OK', len(names))"
python3 -c "import re,subprocess; ext=lambda t: set(re.findall(r'name = \"([^\"]+)\"\nversion = \"([^\"]+)\"\nsource = ', t)); a=ext(subprocess.run(['git','show','origin/main:Cargo.lock'],capture_output=True,text=True,check=True).stdout); b=ext(open('Cargo.lock',encoding='utf-8').read()); assert a==b, sorted(a^b); print('LOCK_EXTERNAL_SET_UNCHANGED_OK', len(b))"
python3 -c "import subprocess; r=subprocess.run(['git','grep','-n','-i','bquant','--','.',':(exclude,glob)docs/**',':(exclude,glob)specs/**',':(exclude,glob)**/AGENTS.md',':(exclude)CLAUDE.md',':(exclude)Cargo.lock',':(exclude)tools/sentinel_progress.py',':(exclude,glob)tools/dashboard/**',':(exclude,glob)tools/tests/**'],capture_output=True,text=True); assert r.returncode==1 and not r.stdout, r.stdout; print('NO_BQUANT_OK')"
python3 -c "import subprocess; r=subprocess.run(['git','grep','-n','-w','BQ','--','crates','apps/desktop/src'],capture_output=True,text=True); assert r.returncode==1 and not r.stdout, r.stdout; print('NO_BQ_ALIAS_OK')"
python3 tools/sentinel_progress.py --local
python3 -c "import json; d=json.load(open('docs/progress.json')); assert d['summary']['functions_total']==82; assert [x['total'] for x in d['domains']]==[12,18,10,14,10,10,8]; print('CATALOG_OK', d['summary']['functions_total'])"
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff -M --name-status origin/main...HEAD
git diff -w --name-only origin/main...HEAD
git diff --name-only origin/main...HEAD
```

---

## 7. Binary Acceptance Criteria

**Rename and workspace**
- [ ] `git diff -M --name-status origin/main...HEAD` shows `crates/sentinel-bquant/{Cargo.toml,src/lib.rs}` as renames into `crates/sentinel-squant/`, and `R100 crates/sentinel-bquant/AGENTS.md crates/sentinel-squant/AGENTS.md` (byte-identical).
- [ ] `WORKSPACE_MEMBERS_OK 9`, `NO_BQUANT_OK` and `NO_BQ_ALIAS_OK` are printed.
- [ ] `sentinel_desktop_lib::health_snapshot()` reports `layers == ["sentinel-core", "sentinel-storage", "sentinel-squant"]` and `commands_total == 82` (existing test, renamed literal).

**82 commands and catalog parity**
- [ ] `cargo test -p sentinel-core` passes `registry_has_82_unique_codes_matching_the_catalog` and `registry_domain_counts_are_12_18_10_14_10_10_8`. `Domain::SQuantAiCockpit.name() == "SQuant & AI Cockpit"` and `.ident() == "SQuantAiCockpit"`. A `compile_fail` doctest proves `domain = "SQuantAiCockpit"` is rejected for `HELP`.
- [ ] `npm --prefix apps/desktop run test` passes `catalog-parity.test.ts` with the single `"SQ"` token change: 82 codes, 12/18/10/14/10/10/8, 13 aliases, and Rust/TS parity of codes, aliases, domains, scopes and asset classes.
- [ ] `CATALOG_OK 82` is printed (totals unchanged). The dashboard's 8 domain-label anomalies are expected and non-fatal (R9).
- [ ] Every `CommandStatus` equals `command_status::status_of(code)`, and `PROMOTIONS` is empty at merge.
- [ ] `parse_command_input("AAPL OWN")` yields `Security { command.code == "HDS", invoked_code == "OWN", .. }`, and `parse_command_input("most")` yields `Global { invoked_code == "MOST", .. }`.

**Skeletons and S1**
- [ ] `sentinel-llm`, `sentinel-extract` and `sentinel-mcp` each compile with exactly one dependency (`sentinel-core`), `[lints] workspace = true`, `#![forbid(unsafe_code)]`, and a passing smoke test. `tests/bin_smoke.rs` proves the `sentinel-mcp` binary exits `0` with empty stdout and stderr.
- [ ] `python3 tools/check_deps.py --self-test` prints exactly `CHECK_DEPS_SELF_TEST_OK 30 cases`, every §4.3 row passing as specified (including cases 13–23 requested for Wave 3 and case 28 for the tightened `sentinel-cmd-macro` edge rule).
- [ ] `python3 tools/check_deps.py` prints `CHECK_DEPS_OK 9 workspace members satisfy Rule S1 (direct + transitive)` on the real graph.
- [ ] `cargo deny check` exits `0` with `deny.toml` byte-identical, and `LOCK_EXTERNAL_SET_UNCHANGED_OK` is printed (zero external crates added, removed or re-versioned).

**Core contracts (all offline unit tests in `crates/sentinel-core`)**
- [ ] Topics: the 11 forms round-trip, including `prediction:book:kalshi:KXFED-25DEC`, `prediction:trade:polymarket:7132`, `perp:book:binance:BTCUSDT`, `perp:trade:binance:1000PEPEUSDT`, `perp:stats:hyperliquid:kPEPE` and `perp:book:hyperliquid:xyz:TSLA` (symbol `xyz:TSLA`). These are rejected: `prediction:book:KXFED-25DEC`, `perp:book:BTCUSDT`, `perp:book:Binance:BTCUSDT`, `perp:book:binance:BTC USDT`, `perp:book:binance:`, `market:quote:binance:BTCUSDT`, `perp:quote:binance:BTCUSDT`, and a 129-byte symbol. All pre-existing accept/reject strings still behave as before. `asset_class()` maps Perp* → `PERP`, Prediction* → `PM`, others → `None`.
- [ ] `VenueSymbol`, `VenueInstrumentKey` and `InstrumentKey` validate exactly as §4.4.2, and `Display`/`FromStr` round-trip.
- [ ] `MarketTickEnvelope::validate` is tested over the full 11-topic × 6-payload matrix: accepted exactly per §4.4.3, a key mismatch gives `InvalidTopic`, and NaN, negative size, unordered snapshot and PM price > 1 each give `InvalidPayload`.
- [ ] `FundingRate::normalize(0.0001, 28_800, None)` gives `rate_8h == 0.0001` and `apr ≈ 0.1095` (|Δ| < 1e-12). `normalize(0.0000125, 3_600, None)` gives the same `rate_8h` and `apr` within 1e-12. Interval `0`, `NaN` and `±inf` are rejected.
- [ ] Freshness: `STREAM_SILENCE_STALE_AFTER == 30 s`; `STREAMING.classify(1 s, Some(31 s)) == Stale` and `classify(1 s, Some(30 s)) == Live`; the §4.4.1 equivalence invariant holds for all three constants; severity order is `Live < DelayedShort < DelayedEod < Stale`; `worst` is commutative up to ties. The existing `from_age` tests are unchanged and pass.
- [ ] `TopicPolicy::for_topic` returns exactly the §4.4.4 table for all 11 topics, every entry passes `validate()`, and `TopicPolicy::default() == for_topic(MarketQuote)`.
- [ ] Every schema function has the exact columns, types and nullability of §4.4.5–§4.4.6. The stream ↔ DataHub derivation invariant holds. Each builder's output schema equals its schema function. `to_ohlcv_bars(from_ohlcv(bars)) == bars` bit-exactly. A wrong schema and a null column each give `CoreError::Arrow`.
- [ ] `stream_partition_path(Path::new("data"), StreamDataset::Trades, AssetClass::Perp, &ProviderId::new("binance")?, date(2026, 12, 7))` equals `data/stream_trades/asset_class=PERP/venue=binance/date=2026-12-07`. Every result has exactly 4 normal components below the root and no `ParentDir`. `StreamDataset::dir_name` returns the four frozen names.
- [ ] `DataHubSink` is object-safe (compile-time item). A test sink collecting into a `Mutex<Vec<_>>` receives an envelope through `SinkPublisher`, polled once with `std::task::Waker::noop()`.
- [ ] The §4.4.10 regression test passes, and every `corporate_actions` test passes unchanged.
- [ ] Every §4.4.11 name compiles as `sentinel_core::<Name>` (one `use` test listing them all). `MarketTickPayload` is `#[non_exhaustive]`.

**Desktop**
- [ ] `identity-hook.test.ts` proves each of the following:
  1. `pickIdentityResolver` is silent when the export is absent, warns once and returns `undefined` for a non-function, and returns a function export.
  2. The resolver is wired only when `usingMockDataHub === false`.
  3. On the live path, `executeInput("AAPL US EQ DES")` opens one unresolved panel with exactly one undo entry. After `whenIdentityResolved()`, the panel carries the FIGI, exchange and asset class, and one `undo()` removes the panel.
  4. A panel closed, or re-symboled, before settlement is left untouched (`applyResolvedIdentity` returns `false`).
  5. A rejecting or `undefined` resolver changes nothing and logs no symbol.
  6. Group members adopt the resolved identity without an undo entry.
  7. `setSymbol` navigation clears a stale exchange and asset class (`layout.ts:515` fix).
  8. A widget whose `unmount()` throws does not abort the remount, and the throw is logged once without the error text.
  9. The mock path never calls `resolveIdentity`.
  10. Widget-pack discovery: two fake pack modules (`../widgets/b/index.ts`, `../widgets/a/index.ts`) are merged in path order. A duplicate code keeps the first registration and warns once. A pack exporting a non-array is skipped with the existing warning.
- [ ] Every pre-existing vitest file passes **unchanged** (only `catalog-parity.test.ts` differs, by the single `"SQ"` token). `npm --prefix apps/desktop run typecheck` and `npm --prefix apps/desktop run build` exit `0`.

**Benchmarks, hygiene and process**
- [ ] The literal Criterion output shows every §5 ceiling met, and the four existing core benches stay within `+10%`.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `eprintln!` or `dbg!` in non-test Rust code, and zero `console.*` in changed TS files.
- [ ] All commands in Section 6 exit with code `0`, and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only origin/main...HEAD` lists only Section 2 paths (plus `Cargo.lock`). `git log --format=%H origin/main..HEAD -- Cargo.lock` lists exactly one commit (the Architect lockfile sync), `docs/progress.*` never appears, and `tools/sentinel_progress.py`, `tools/dashboard/**`, `tools/tests/**`, `apps/desktop/src/ipc/**` and `crates/sentinel-providers/src/stream/**` are untouched.
- [ ] `git diff -w --name-only origin/main...HEAD` lists exactly the same files as `git diff --name-only origin/main...HEAD`, so no file is changed by whitespace or formatting only.

**Stage-gate process checks** (verified online by the Architect and the human owner; not implementer acceptance criteria): the branch was pushed with a draft PR from the start, CI (guards, rust `--locked` after the lockfile sync, desktop) is green on the PR, and the review was done on the PR diff by a clean-context reviewer.
