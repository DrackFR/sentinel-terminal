# Architecture Decision Records

`/AGENTS.md` §1 and §2 require a human-approved ADR for any new runtime, framework, database or top-level path outside the closed workspace map. This folder holds those records.

## Convention

- **File name:** `ADR-NNNN-<kebab-title>.md`, numbered from `0001` in order of creation. A number is never reused, even for a rejected ADR.
- **Status:** one of `PROPOSED`, `ACCEPTED`, `REJECTED` or `SUPERSEDED by ADR-NNNN`. Only the human owner moves an ADR out of `PROPOSED`. The Architect drafts it, and records the decision with its date in the ADR and in `docs/ledger.json` (`decisions`).
- **Proposed text, not edits.** An ADR quotes the exact governance text it proposes, such as an `/AGENTS.md` line or a new subsystem `AGENTS.md`. It never edits those files itself. After approval, the human applies the quoted text (or asks the Architect to, in a separate governance PR) byte for byte.
- **Scope.** An ADR records one decision. Implementation details stay in the Spec that implements it, and the ADR links to that Spec.

## Index

| ADR | Title | Status |
| --- | --- | --- |
| [ADR-0001](ADR-0001-sentinel-host-crate.md) | `crates/sentinel-host`: out-of-process composition host | `ACCEPTED` (owner, 2026-12-09) |
| [ADR-0002](ADR-0002-squant-jupyter-notebook-engine.md) | SQuant notebook engine: embedded JupyterLab with Rust-brokered kernels | `ACCEPTED` (§8 `PROPOSED`) |
| [ADR-0003](ADR-0003-squant-process-split.md) | SQuant Studio as a separate, untrusted process (`apps/squant`, `sentinel-squant-runtime`) | `ACCEPTED` (decision, owner, 2026-12-09, issue #104); design and §12 `PROPOSED` |
