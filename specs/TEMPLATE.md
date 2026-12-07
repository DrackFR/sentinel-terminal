# SPEC-XXXX: <Short Imperative Title>

- **Spec ID:** `SPEC-XXXX`
- **Status:** `Draft` | `Approved` | `In Progress` | `Completed`
- **Target Subsystem(s):** `<crate or app name(s)>`
- **Branch / Worktree Convention:** `feat/spec-xxxx-<slug>` | `fix/spec-xxxx-<slug>` | `perf/spec-xxxx-<slug>`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`

---

## 1. Goal

One concise paragraph stating the exact engineering problem solved, why it exists, and what measurable state exists when complete.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below. Touching any unlisted file (including `/AGENTS.md`, `/CLAUDE.md`, subsystem `AGENTS.md`, `docs/architecture/*`, or reference benchmarks) is a blocking violation.

### Authorized Paths (Closed List)
- `<path/to/file_or_glob>`
- `<path/to/file_or_glob>`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `docs/architecture/**`
- `specs/**` (except status updates by Architect/Human)

---

## 3. Out of Scope

Explicit list of features, refactors, or neighboring subsystems that MUST NOT be implemented in this Spec:
- `<excluded item 1>`
- `<excluded item 2>`

---

## 4. Contracts & Types

Exact public traits, structs, enums, DataHub topics, IPC signatures (`tauri-specta` or Arrow schema), file formats, or CLI flags introduced or modified. Include invariants enforced by the compiler or CI (Rules S1–S6, D1–D5).

---

## 5. Performance & RAM Budget

Explicit numeric ceilings (e.g., latency p95, allocations, Arrow IPC ms, DuckDB `memory_limit`, WebView frame time ms, binary size MB) and benchmark fixtures that MUST NOT regress by more than `+10%`. Write `N/A — infrastructure only` with justification if no runtime hot path is touched.

---

## 6. Deterministic Verification Commands

Exact commands the implementer MUST run and paste literal output from into `.sentinel/handoff.json` / PR description:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
python3 tools/sentinel_progress.py --local
```

---

## 7. Binary Acceptance Criteria

Every criterion MUST evaluate unambiguously to PASS or FAIL:

- [ ] `<verifiable criterion 1>`
- [ ] `<verifiable criterion 2>`
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in the handoff artifact.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
