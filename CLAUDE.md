# Sentinel — Claude Code Adapter

`/AGENTS.md` is the **single source of truth** for all architecture, engineering rules (S1–S6, D1–D5), workflow constraints, and verification commands. Do not duplicate or override its rules here.

## On-Demand Context Loading Protocol

Load only the minimum context required for your assigned task:

1. **Always read first:** `/AGENTS.md`.
2. **Read target subsystem rules:** Load `<subsystem>/AGENTS.md` ONLY for the crate or app listed in your task scope:
   - `crates/sentinel-core/AGENTS.md`
   - `crates/sentinel-storage/AGENTS.md`
   - `crates/sentinel-providers/AGENTS.md`
   - `crates/sentinel-bquant/AGENTS.md`
   - `apps/desktop/AGENTS.md`
3. **Read active specification:** Load `specs/SPEC-XXXX.md` before any edit and obey its closed `Scope & Ownership Boundary`.
4. **Read reference architecture on demand only:** Consult `docs/architecture/01-data-architecture-and-sources.md` and `docs/architecture/02-engineering-governance-and-ui.md` only when a domain, provider, or UI detail is not already settled by `AGENTS.md` and the active Spec.

## Handoff Discipline

- Work in an isolated Git Worktree (`feat/`, `fix/`, `perf/`).
- Produce structured handoffs using `.sentinel/handoff-template.json` with literal verification outputs.
- Never check off tests or benchmarks without running them and pasting real output.
