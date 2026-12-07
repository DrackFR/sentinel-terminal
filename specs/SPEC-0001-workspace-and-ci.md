# SPEC-0001: Cargo Workspace Foundation, Guardrails, Progress Dashboard & CI

- **Spec ID:** `SPEC-0001`
- **Status:** `Draft (Pending Human Pre-Flight Decisions)`
- **Target Subsystem(s):** Workspace Root, `sentinel-core`, `sentinel-storage`, `sentinel-providers`, `sentinel-bquant`, `apps/desktop`, `tools/`, `.github/workflows/`
- **Branch / Worktree Convention:** `feat/spec-0001-workspace-and-ci`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`

---

## 1. Goal

Bootstrap the Sentinel monorepo foundation with zero production business logic: initialize the Cargo Workspace (`sentinel-core`, `sentinel-storage`, `sentinel-providers`, `sentinel-bquant`) and minimal Tauri 2 shell (`apps/desktop`) with compile-time unidirectional dependencies (Rule S1), strict workspace Clippy and `cargo-deny` policies (Rules S2, S5, S6), the deterministic static dashboard generator `tools/sentinel_progress.py` covering all **82 canonical commands across 7 domains** (initially `Planned`), and the GitHub Actions CI + GitHub Pages deployment pipeline (`.github/workflows/ci.yml`).

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the following paths inside an isolated Git Worktree:

### Authorized Paths (Closed List)
- `.gitignore`
- `Cargo.toml`
- `Cargo.lock`
- `rust-toolchain.toml`
- `deny.toml`
- `crates/sentinel-core/Cargo.toml`
- `crates/sentinel-core/src/lib.rs`
- `crates/sentinel-core/src/commands.rs`
- `crates/sentinel-storage/Cargo.toml`
- `crates/sentinel-storage/src/lib.rs`
- `crates/sentinel-providers/Cargo.toml`
- `crates/sentinel-providers/src/lib.rs`
- `crates/sentinel-bquant/Cargo.toml`
- `crates/sentinel-bquant/src/lib.rs`
- `apps/desktop/package.json`
- `apps/desktop/tsconfig.json`
- `apps/desktop/index.html`
- `apps/desktop/src/main.ts` (or `.tsx` / `.svelte` per human frontend choice)
- `apps/desktop/src/styles/tokens.css`
- `apps/desktop/src-tauri/Cargo.toml`
- `apps/desktop/src-tauri/build.rs`
- `apps/desktop/src-tauri/tauri.conf.json`
- `apps/desktop/src-tauri/src/main.rs`
- `apps/desktop/src-tauri/src/lib.rs`
- `apps/desktop/src-tauri/icons/icon.png` *(Amendment A1, 2026-12-07: `tauri-codegen` requires a PNG window icon at compile time on non-Windows targets; the Linux CI runner cannot build without it)*
- `tools/sentinel_progress.py`
- `tools/check_deps.py`
- `docs/progress.json`
- `docs/history.jsonl`
- `docs/progress.html`
- `.github/workflows/ci.yml`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `docs/architecture/**`
- `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Implementing any data provider connector, HTTP client, WebSocket client, or GCRA rate limiter.
- Implementing DuckDB queries, Parquet storage, SQLite schemas, or AES-256-GCM vault encryption.
- Implementing `uv` Python worker pools, Arrow IPC shared-memory bridges, or Marimo notebooks.
- Implementing any of the 82 terminal command widgets, FINOS Perspective grids, or Lightweight Charts views.
- Implementing `tauri-specta` production IPC commands beyond a minimal health/version boot stub.

---

## 4. Contracts & Types

### 4.1 Cargo Workspace & Unidirectional Dependency Graph (Rule S1)

Root `Cargo.toml` defines `[workspace]` with `resolver = "2"` and members:
- `crates/sentinel-core`
- `crates/sentinel-storage`
- `crates/sentinel-providers`
- `crates/sentinel-bquant`
- `apps/desktop/src-tauri`

Compile-time dependency graph rules enforced by `Cargo.toml` and verified by `tools/check_deps.py` (parsing `cargo metadata --no-deps --format-version 1`):

| Crate | Allowed Internal Workspace Deps | Forbidden Dependencies |
| --- | --- | --- |
| `sentinel-core` | None (`[]`) | All other workspace crates, `tauri`, `reqwest`, `hyper`, `ureq`, `duckdb`, `rusqlite` |
| `sentinel-storage` | `sentinel-core` | `sentinel-providers`, `sentinel-bquant`, `tauri`, HTTP clients |
| `sentinel-providers` | `sentinel-core` | `sentinel-storage`, `sentinel-bquant`, `tauri` |
| `sentinel-bquant` | `sentinel-core` | `sentinel-providers`, `tauri`, HTTP clients |
| `apps/desktop/src-tauri` | `sentinel-core`, `sentinel-storage`, `sentinel-bquant` | `sentinel-providers`, direct HTTP clients (`reqwest`, `hyper`, `ureq`) |

### 4.2 Strict Workspace Clippy Lints (Rules S2, S5)

Root `Cargo.toml` MUST configure `[workspace.lints.clippy]` and every member crate MUST declare `[lints] workspace = true`:

```toml
[workspace.lints.clippy]
unwrap_used = "deny"
expect_used = "deny"
print_stdout = "deny"
print_stderr = "deny"
dbg_macro = "deny"
await_holding_lock = "deny"
```

Production modules MUST compile cleanly under `cargo clippy --workspace --all-targets -- -D warnings`.

### 4.3 License & Vulnerability Policy (`deny.toml` — Rule S6)

`deny.toml` MUST enforce:
- `[advisories]`: `vulnerability = "deny"`, `unmaintained = "warn"`.
- `[licenses]`: `copyleft = "deny"`, allowlist strictly permissive licenses (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Unicode-3.0`, `Zlib`, `BSL-1.0`, `CC0-1.0`), blocking all `GPL-*`, `AGPL-*`, and `LGPL-*` crates.
- `[bans]`: `wildcards = "deny"`, `multiple-versions = "warn"`.
- `[sources]`: `unknown-registry = "deny"`, `unknown-git = "deny"`.

### 4.4 Complete 82-Command Canonical Catalog (7 Domains)

Both `crates/sentinel-core/src/commands.rs` (static descriptor catalog) and `tools/sentinel_progress.py` MUST encode the exact 82 canonical commands across 7 domains (`12 + 18 + 10 + 14 + 10 + 10 + 8 = 82`), all initially in state `Planned`:

| # | Domain | Count | Canonical Commands (with Documented Aliases) |
| --- | --- | ---: | --- |
| 1 | `Core & Navigation` | 12 | `CMD`, `WS`, `HELP`, `SET`, `KEYS`, `CONNECT`, `ENT`, `SECF`, `AL`, `NOTE`, `CALC`, `CHANGE` |
| 2 | `Equities & Fundamentals` | 18 | `DES`, `FA`, `EQS`, `ERN`, `EM`, `EE`, `EEG`, `CF`, `HDS` (`OWN`), `ANR`, `DVD` (`DIV`), `SI`, `SPLC`, `EVT`, `GICS`, `RA`, `STAT`, `KPI` |
| 3 | `Charting & Quant Stats` | 10 | `G`, `GIP` (`GIP5`), `GN`, `HMS`, `HP`, `BETA`, `HRH`, `GV`, `GR`, `GG` |
| 4 | `Market Surveillance & Macro` | 14 | `QM`, `WL`, `FOCUS`, `MOST` (`MOV`), `IMAP` (`HMAP`), `WEI`, `WEIF`, `MKT`, `GC`, `WIRP`, `GTM`, `MECO` (`ECO`), `COT`, `MAP` |
| 5 | `Derivatives, FX & Crypto/Perps` | 10 | `OMON` (`VOMON`), `OVD`, `OVME`, `DOM`, `TAS`, `FX` (`FXIP`/`FXG`), `GLCO` (`CO`), `FG`, `HYPE` (`PERP`), `ALLQ` |
| 6 | `News, Events & Predictions` | 10 | `N`, `TOP`, `TREND`, `ECAL`, `TRAN` (`CALL`), `IPO`, `HALT`, `POLY`, `KALSHI`, `GEO` |
| 7 | `BQuant & AI Cockpit` | 8 | `QNT`, `WIDGETS`, `NASK`, `MATRIX`, `KPI_EXT`, `MCP`, `PORT` (`PRTU`), `JRNL` |
| | **Total** | **82** | **`12 + 18 + 10 + 14 + 10 + 10 + 8 = 82`** |

Allowed command statuses (5 strict states):
1. `Implemented` (backend + UI + passing integration test + zero `todo!()`)
2. `BackendOnly` (Rust crate implemented, UI widget missing)
3. `Stub` (registered in code, contains `todo!()` / `unimplemented!()`)
4. `BlockedByKey` (awaiting BYOK credential verification)
5. `Planned` (cataloged in Spec/registry only — initial state for all 82 in `SPEC-0001`)

### 4.5 Static Progress Generator (`tools/sentinel_progress.py`)

Implemented using **Python 3 standard library only** (zero external `pip` dependencies):

- **CLI Modes:**
  - `python3 tools/sentinel_progress.py --local`: Offline scan of repo + optional benchmark JSON files; writes `docs/progress.json`, appends a JSON line to `docs/history.jsonl` (deduplicated per `git_sha` or UTC day), and writes `docs/progress.html`.
  - `python3 tools/sentinel_progress.py --include-github-prs`: Same as `--local`, plus reads open PRs via GitHub API/CLI (`GITHUB_TOKEN` / `gh`) to populate `open_prs` (`included`, `excluded_conflict`, `excluded_perf_regression`, `excluded_ci_fail`, `excluded_missing_spec`, and `by_agent` for `agent:claude`, `agent:codex`, `agent:antigravity`).
- **Deterministic Source Scanners:**
  1. Command status scanner: scans `#[sentinel_cmd(code = "...", domain = "...", status = "...")]` annotations and integration tests across `crates/` and `apps/`, reconciling against the canonical 82-command catalog.
  2. Provider scanner: scans `crates/sentinel-providers/**/provider.toml` for region, protocols, PIT support, and contract test coverage.
  3. Technical-debt scanner: counts `todo!()`, `unimplemented!()`, `// FIXME(perf)`, and `#[ignore]` tests per crate (`sentinel-core`, `sentinel-storage`, `sentinel-providers`, `sentinel-bquant`, `apps/desktop`).
  4. Benchmark ingestor: reads latest CI benchmark JSON artifacts when present (defaults to `0.0` when absent).
- **`docs/progress.json` Contract:**

```json
{
  "generated_at_utc": "2026-12-06T22:00:00Z",
  "git_sha": "a1b2c3d",
  "summary": {
    "functions_implemented": 0,
    "functions_backend_only": 0,
    "functions_total": 82,
    "providers_verified": 0,
    "providers_total": 0,
    "todo_sites_total": 0
  },
  "domains": [
    { "name": "Core & Navigation", "implemented": 0, "total": 12, "commands": [] }
  ],
  "todo_sites_by_crate": [
    { "crate": "sentinel-core", "count": 0 }
  ],
  "performance_latest": {
    "duckdb_p95_ms": 0.0,
    "arrow_ipc_100k_ms": 0.0,
    "ram_12_panels_mb": 0.0,
    "webview_frame_p95_ms": 0.0,
    "binary_size_mb": 0.0
  },
  "open_prs": {
    "total": 0,
    "included": 0,
    "excluded_conflict": 0,
    "excluded_perf_regression": 0,
    "excluded_ci_fail": 0,
    "excluded_missing_spec": 0,
    "by_agent": {}
  }
}
```

- **`docs/progress.html` Self-Contained Requirements:**
  - Single HTML file with inline CSS, inline JS, embedded JSON data payload, and inline SVG charts—**ZERO external CDNs, fonts, or `fetch()` calls** so opening `file:///.../docs/progress.html` works offline without CORS errors.
  - Strictly themed with **Obsidian & Brushed Silver** CSS tokens (`#000000`, `#07080A`, `#0E1116`, `#161B22`, `#1F242D`, `#384152`, `#C0C8D2`, `#E6EAF0`, `#9AA4B2`, `#5C6675`, `#18C97E`, `#F2484B`, `#F5A524`, `#4CC9F0`, `font-variant-numeric: tabular-nums`).
  - Renders all 6 sections: (1) Global Header & SVG Historical Curve, (2) 0/82 Command Parity Matrix across 7 domains, (3) Data Providers Coverage & Health, (4) `todo!()` / `unimplemented!()` Inventory by Crate, (5) Anti-Regression Performance Telemetry with SLA thresholds (`< 8.33 ms` Arrow IPC, `< 1,500 MB` RAM, `< 16.67 ms` WebView frame p95, `< 50 MB` binary), and (6) Open PR Queue & Multi-Agent Telemetry.

### 4.6 Minimal Tauri 2 Skeleton (`apps/desktop`)

- Minimal valid `tauri.conf.json`, `src-tauri` entrypoint, and WebView shell displaying a static Obsidian & Brushed Silver boot screen using CSS tokens from `apps/desktop/src/styles/tokens.css` (zero hardcoded colors in markup/scripts, zero `console.log`).

### 4.7 GitHub Actions Workflow (`.github/workflows/ci.yml`)

- Triggers: `push` to `main`, `pull_request`, daily cron `0 0 * * *` (00:00 UTC), `workflow_dispatch`.
- Jobs:
  1. `ci`: checkout, install pinned MSRV Rust toolchain + `cargo-deny`, run `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `python3 tools/check_deps.py`, and `python3 tools/sentinel_progress.py --local` validation.
  2. `pages` *(Amendment A2, 2026-12-07, human-owner decision: moved out of `ci.yml` into the standalone `.github/workflows/pages.yml`, with no `needs: ci`, so publishing the dashboard never waits for the Rust build)*: runs on `push` to `main`, `schedule`, and `workflow_dispatch`; executes `python3 tools/sentinel_progress.py --include-github-prs`, uploads `docs/` via `actions/upload-pages-artifact`, and deploys via `actions/deploy-pages`.

---

## 5. Performance & RAM Budget

- `python3 tools/sentinel_progress.py --local` MUST complete in **< 2.0 s** using Python 3 stdlib only.
- `docs/progress.html` MUST be **< 250 KB** self-contained with zero external network calls.
- Runtime UI/DuckDB/Arrow benchmarks are not yet executed in `SPEC-0001`; their SLA threshold lines (`< 8.33 ms` Arrow IPC 100k bars, `< 1,500 MB` RAM for 12 panels, `< 16.67 ms` WebView frame p95, `< 50 MB` bundle) are wired into `docs/progress.html` for subsequent Specs.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
python3 -c "import json; d=json.load(open('docs/progress.json')); assert d['summary']['functions_total']==82; assert sum(x['total'] for x in d['domains'])==82; assert [x['total'] for x in d['domains']]==[12,18,10,14,10,10,8]; print('CATALOG_OK', d['summary']['functions_total'])"
python3 -c "html=open('docs/progress.html',encoding='utf-8').read(); assert 'cdn.' not in html.lower() and '<script src=' not in html.lower() and '<link rel=\"stylesheet\" href=\"http' not in html.lower(); print('HTML_SELF_CONTAINED_OK', len(html))"
```

---

## 7. Binary Acceptance Criteria

- [ ] Cargo workspace compiles cleanly with all 4 crates (`sentinel-core`, `sentinel-storage`, `sentinel-providers`, `sentinel-bquant`) and `apps/desktop/src-tauri`.
- [ ] `python3 tools/check_deps.py` passes and proves Rule S1 unidirectional dependencies (including `apps/desktop/src-tauri` having zero dependency on `sentinel-providers` or HTTP clients).
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes with `unwrap_used`, `expect_used`, `print_stdout`, `print_stderr`, `dbg_macro`, and `await_holding_lock` set to `deny`.
- [ ] `cargo deny check` passes with `deny.toml` explicitly blocking `GPL`/`AGPL`/`LGPL` and known security advisories.
- [ ] `crates/sentinel-core/src/commands.rs` unit test verifies exactly `82` unique canonical commands across 7 domains (`12 + 18 + 10 + 14 + 10 + 10 + 8 = 82`).
- [ ] `python3 tools/sentinel_progress.py --local` generates valid `docs/progress.json`, appends to `docs/history.jsonl`, and produces self-contained `docs/progress.html` (zero external CDN links, Obsidian & Brushed Silver theme, renders cleanly via `file://`).
- [ ] `.github/workflows/ci.yml` passes YAML syntax validation and defines `check`, `clippy`, `test`, `deny`, `check_deps`, and GitHub Pages dashboard publication.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in the handoff artifact.
